//! The real socket. A thin, synchronous wrapper over `quinn-udp` so the
//! existing threads can pump a [`Driver`](crate::Driver) without a
//! runtime: receive everything that is ready, hand it to the driver,
//! send whatever the driver produced, then wait until a datagram
//! arrives or the driver's next deadline ([`UdpIo::wait_readable`],
//! [`ReadWaiter`]).
//!
//! GSO/GRO, ECN and socket buffer sizing come from `quinn-udp`; failures
//! to send (`WouldBlock`, `ENOBUFS`) are treated as a dropped datagram —
//! QUIC recovers, and blocking the media thread would be worse.

use std::io::{self, IoSliceMut};
use std::net::{SocketAddr, UdpSocket};
use std::time::Duration;

use bytes::BytesMut;
use quinn_udp::{RecvMeta, UdpSockRef, UdpSocketState};

use crate::driver::{InboundDatagram, Transmit};

/// Buffers offered per `recv` call: as many as the platform fills.
/// Linux `recvmmsg` takes up to sixteen; macOS and Windows return
/// **one** datagram per call regardless, and sixteen 64 KiB buffers
/// there were a megabyte nothing ever wrote to (review P3-2).
const RECV_BATCH: usize = if quinn_udp::BATCH_SIZE < 16 {
    quinn_udp::BATCH_SIZE
} else {
    16
};
/// One receive buffer: large enough for a full GRO batch.
const RECV_BUF_BYTES: usize = 64 * 1024;
/// Datagrams one [`UdpIo::recv_batch`] call will deliver before handing
/// control back. A flood past this is reported as `drained: false` so
/// the loop comes straight back instead of sleeping.
const RECV_CALL_BUDGET: usize = 4096;

/// What one [`UdpIo::recv_batch`] call did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecvOutcome {
    /// Datagrams handed to the callback.
    pub delivered: usize,
    /// The socket queue was empty when we stopped. When false, more is
    /// waiting and the caller should not sleep before the next call.
    pub drained: bool,
}

/// DSCP "Expedited Forwarding" (46): the class routers and `QoS` engines
/// file interactive voice under. As a `TOS` byte it is `46 << 2`.
#[cfg(not(windows))]
const DSCP_EF: u32 = 46;

/// A bound, nonblocking UDP socket with the `quinn-udp` extras.
pub struct UdpIo {
    socket: UdpSocket,
    state: UdpSocketState,
    bufs: Vec<Vec<u8>>,
    metas: Vec<RecvMeta>,
    /// Datagrams dropped because the kernel would not take them.
    send_drops: u64,
    #[cfg(windows)]
    qos: Option<windows_qos::VoiceFlow>,
}

impl UdpIo {
    /// Bind and configure. `buffer_bytes` is the requested kernel
    /// send/receive buffer size (best effort).
    ///
    /// # Errors
    /// Bind failure or unsupported socket configuration.
    pub fn bind(addr: SocketAddr, buffer_bytes: usize) -> io::Result<Self> {
        let socket = UdpSocket::bind(addr)?;
        socket.set_nonblocking(true)?;
        let state = UdpSocketState::new(UdpSockRef::from(&socket))?;
        if let Err(e) = state.set_send_buffer_size(UdpSockRef::from(&socket), buffer_bytes) {
            log::debug!("could not set UDP send buffer to {buffer_bytes}: {e}");
        }
        if let Err(e) = state.set_recv_buffer_size(UdpSockRef::from(&socket), buffer_bytes) {
            log::debug!("could not set UDP recv buffer to {buffer_bytes}: {e}");
        }
        log::info!(
            "UDP socket on {} (gso segments {}, gro segments {})",
            socket.local_addr()?,
            state.max_gso_segments(),
            state.gro_segments()
        );
        Ok(Self {
            socket,
            state,
            bufs: (0..RECV_BATCH).map(|_| vec![0u8; RECV_BUF_BYTES]).collect(),
            metas: vec![RecvMeta::default(); RECV_BATCH],
            send_drops: 0,
            #[cfg(windows)]
            qos: None,
        })
    }

    /// Mark everything this socket sends to `peer` as voice-class
    /// traffic (DSCP EF), so routers with `QoS` and "gaming" traffic
    /// engines file it with the interactive flows instead of dropping
    /// it as unknown UDP when the link is contended. Best effort: a
    /// stack that refuses it logs and carries on unmarked.
    ///
    /// On Unix this is the socket's TOS/traffic-class byte; Windows
    /// ignores those and needs a qWAVE flow (the API behind Discord's
    /// "High Packet Priority"), which is per destination — hence the
    /// `peer` argument, which the Unix path does not need.
    pub fn mark_voice(&mut self, peer: SocketAddr) {
        #[cfg(not(windows))]
        {
            // `set_tclass_v6` needs socket2's `all` feature (enabled in
            // Cargo.toml); `set_tos_v4` is always there.
            let sock = socket2::SockRef::from(&self.socket);
            let result = if peer.is_ipv6() {
                set_tclass_v6(&sock, DSCP_EF << 2)
            } else {
                sock.set_tos_v4(DSCP_EF << 2)
            };
            // On Linux and Android quinn-udp sends every packet with an
            // `IP_TOS` / `IPV6_TCLASS` control message carrying its ECN
            // bits, which replaces the socket's whole byte: the mark is
            // set and never reaches the wire (P2-15). Said, not hidden.
            // Marking for real means sending `(dscp << 2) | ecn` from
            // quinn-udp's `prepare_msg`.
            let inert = cfg!(any(target_os = "linux", target_os = "android"));
            match result {
                Ok(()) if inert => log::info!(
                    "UDP socket set to DSCP EF toward {peer}, but the per-packet ECN \
                     control message replaces it here: packets go unmarked"
                ),
                Ok(()) => log::info!("UDP socket marked DSCP EF (voice) toward {peer}"),
                Err(e) => log::info!("could not mark the UDP socket DSCP EF: {e}"),
            }
        }
        #[cfg(windows)]
        {
            match windows_qos::VoiceFlow::add(&self.socket, peer) {
                Ok(flow) => {
                    log::info!("UDP socket added to a qWAVE voice flow toward {peer}");
                    self.qos = Some(flow);
                }
                Err(e) => log::info!("qWAVE voice flow unavailable ({e}); sending unmarked"),
            }
        }
    }

    /// # Errors
    /// The socket has no local address (cannot happen once bound).
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    /// Segments one transmit may carry with GSO (1 without). It can
    /// drop to 1 at any send: `quinn-udp` gives up on GSO when the
    /// device refuses it, so a loop hands it to the driver every pass
    /// (review P1-14).
    #[must_use]
    pub fn max_gso_segments(&self) -> usize {
        self.state.max_gso_segments()
    }

    /// Datagrams the kernel refused to send so far.
    #[cfg(test)]
    fn send_drops(&self) -> u64 {
        self.send_drops
    }

    /// Receive everything that is ready, calling `f` per datagram
    /// (GRO batches are split into their segments).
    ///
    /// Keeps calling `recv` until the socket reports `WouldBlock` — the
    /// count a single `recv` returns says nothing about what is still
    /// queued (macOS and Windows hand back one datagram per call), and
    /// leaving packets in the kernel queue between ticks is exactly the
    /// bufferbloat a relay must not add: at 5 Mbit/s of video that is
    /// ~430 packets/s, and a loop that took one per tick built up a
    /// second of queue on a LAN.
    ///
    /// # Errors
    /// A socket error other than `WouldBlock` / `Interrupted`.
    pub fn recv_batch(&mut self, mut f: impl FnMut(InboundDatagram)) -> io::Result<RecvOutcome> {
        let mut delivered = 0;
        loop {
            if delivered >= RECV_CALL_BUDGET {
                return Ok(RecvOutcome {
                    delivered,
                    drained: false,
                });
            }
            // On the stack: this runs for every wake of the loop.
            let mut bufs = self.bufs.iter_mut();
            let mut slices: [IoSliceMut<'_>; RECV_BATCH] = std::array::from_fn(|_| {
                IoSliceMut::new(bufs.next().map_or(&mut [][..], |b| b.as_mut_slice()))
            });
            let n =
                match self
                    .state
                    .recv(UdpSockRef::from(&self.socket), &mut slices, &mut self.metas)
                {
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        return Ok(RecvOutcome {
                            delivered,
                            drained: true,
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    // Windows hands an ICMP "port unreachable" for an
                    // earlier send back as a failed receive: one per
                    // packet a peer that left was still sent. It is not
                    // this socket's failure, and the batch goes on
                    // (P2-55).
                    Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::ConnectionReset => {
                        continue;
                    }
                    Err(e) => return Err(e),
                };
            for (buf, meta) in self.bufs.iter().zip(&self.metas).take(n) {
                if meta.len == 0 {
                    continue;
                }
                // A GRO batch arrives as one buffer with `stride`-sized
                // segments; quinn-proto wants one datagram per call.
                // Copied out once and split: every segment used to be
                // an allocation of its own.
                let mut data = BytesMut::from(&buf[..meta.len]);
                let stride = meta.stride.max(1);
                while !data.is_empty() {
                    let segment = data.split_to(stride.min(data.len()));
                    f(InboundDatagram {
                        remote: meta.addr,
                        local_ip: meta.dst_ip,
                        ecn: meta.ecn.map(|e| match e {
                            quinn_udp::EcnCodepoint::Ect0 => quinn_proto::EcnCodepoint::Ect0,
                            quinn_udp::EcnCodepoint::Ect1 => quinn_proto::EcnCodepoint::Ect1,
                            quinn_udp::EcnCodepoint::Ce => quinn_proto::EcnCodepoint::Ce,
                        }),
                        data: segment,
                    });
                    delivered += 1;
                }
            }
            if n == 0 {
                // Defensive: a zero-length read must not spin.
                return Ok(RecvOutcome {
                    delivered,
                    drained: true,
                });
            }
        }
    }

    /// A second handle on this socket that can block until a datagram
    /// is waiting, for a thread that should sleep instead of polling
    /// the socket on a timer ([`ReadWaiter`]). The handle shares the
    /// socket (a `dup`, `WSADuplicateSocket` on Windows): reading still
    /// happens here, through [`Self::recv_batch`].
    ///
    /// # Errors
    /// The handle could not be duplicated, or the platform has no way
    /// to wait on a socket.
    pub fn read_waiter(&self) -> io::Result<ReadWaiter> {
        if cfg!(not(any(unix, windows))) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no socket wait on this platform",
            ));
        }
        Ok(ReadWaiter {
            socket: self.socket.try_clone()?,
        })
    }

    /// Block until a datagram is waiting or `timeout` passes, for the
    /// socket's only reader (the server's loop): `Ok(true)` when one is
    /// there, `Ok(false)` on timeout or a signal. A wait that times out
    /// lasts at least `timeout`, so a loop that sleeps until its
    /// driver's deadline wakes at or after it, never just before.
    ///
    /// # Errors
    /// The wait itself failed (the socket is gone).
    pub fn wait_readable(&self, timeout: Duration) -> io::Result<bool> {
        wait_readable(&self.socket, timeout)
    }

    /// Send one transmit (a GSO batch if `segment_size` is set). A
    /// kernel refusal is counted and swallowed.
    ///
    /// A device that refuses segmentation offload makes `quinn-udp`
    /// halt GSO and report the failed batch as sent (review P1-14).
    /// That batch, and any batch built before the driver learned the
    /// new segment count, goes out one datagram at a time instead.
    pub fn send(&mut self, t: &Transmit) {
        let batch = t
            .segment_size
            .filter(|&size| size > 0 && t.contents.len() > size);
        if let Some(size) = batch
            && self.state.max_gso_segments() <= 1
        {
            self.send_segments(t, size);
            return;
        }
        let gso_before = self.state.max_gso_segments();
        self.send_one(t, &t.contents, t.segment_size);
        if let Some(size) = batch
            && gso_before > 1
            && self.state.max_gso_segments() <= 1
        {
            self.send_segments(t, size);
        }
    }

    /// `t`'s contents one datagram per `size` bytes.
    fn send_segments(&mut self, t: &Transmit, size: usize) {
        for segment in t.contents.chunks(size) {
            self.send_one(t, segment, None);
        }
    }

    fn send_one(&mut self, t: &Transmit, contents: &[u8], segment_size: Option<usize>) {
        let transmit = quinn_udp::Transmit {
            destination: t.destination,
            ecn: t.ecn.map(|e| match e {
                quinn_proto::EcnCodepoint::Ect0 => quinn_udp::EcnCodepoint::Ect0,
                quinn_proto::EcnCodepoint::Ect1 => quinn_udp::EcnCodepoint::Ect1,
                quinn_proto::EcnCodepoint::Ce => quinn_udp::EcnCodepoint::Ce,
            }),
            contents,
            segment_size,
            src_ip: t.src_ip,
        };
        if let Err(e) = self.state.send(UdpSockRef::from(&self.socket), &transmit) {
            self.send_drops += 1;
            if self.send_drops.is_power_of_two() {
                log::warn!(
                    "UDP send to {} failed ({e}); {} drops so far",
                    t.destination,
                    self.send_drops
                );
            }
        }
    }
}

/// Blocks until the socket it came from has a datagram to read
/// ([`UdpIo::read_waiter`]). It never reads: whoever owns the
/// [`UdpIo`] does, and must drain the socket before waiting again —
/// readiness is level-triggered, so a datagram left queued makes the
/// next [`Self::wait`] return at once.
pub struct ReadWaiter {
    socket: UdpSocket,
}

impl ReadWaiter {
    /// Wait up to `timeout` for a readable datagram: `Ok(true)` when
    /// one is there, `Ok(false)` on timeout or a signal.
    ///
    /// # Errors
    /// The wait failed (the handle is gone).
    pub fn wait(&self, timeout: Duration) -> io::Result<bool> {
        wait_readable(&self.socket, timeout)
    }
}

/// `poll(2)` for `POLLIN`. Linux and Android use `ppoll` for its
/// nanosecond timeout: the server's loop sleeps until the transport's
/// next timer (pacing among them) and must not round it to a whole
/// millisecond. Elsewhere the timeout is rounded *up*, so a wait never
/// ends just short of its deadline and spins on a zero wait after it.
#[cfg(unix)]
fn wait_readable(socket: &UdpSocket, timeout: Duration) -> io::Result<bool> {
    use std::os::fd::AsRawFd;
    let mut fd = libc::pollfd {
        fd: socket.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let n = {
        // SAFETY: an all-zero `timespec` is valid; zeroing also covers
        // the padding some 32-bit targets add.
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        ts.tv_sec = libc::time_t::try_from(timeout.as_secs()).unwrap_or(libc::time_t::MAX);
        // `tv_nsec`'s type differs by target; below 10^9 it fits all.
        #[allow(clippy::cast_lossless)] // `From` does not exist on every target
        {
            ts.tv_nsec = timeout.subsec_nanos() as _;
        }
        // SAFETY: one valid `pollfd` and `timespec` for the call's
        // duration; no signal mask. The descriptor is open while
        // `socket` is borrowed.
        unsafe { libc::ppoll(&raw mut fd, 1, &raw const ts, std::ptr::null()) }
    };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let n = {
        let ms = libc::c_int::try_from(round_up_ms(timeout)).unwrap_or(libc::c_int::MAX);
        // SAFETY: one valid `pollfd` for the call's duration; the
        // descriptor is open while `socket` is borrowed.
        unsafe { libc::poll(&raw mut fd, 1, ms) }
    };
    if n < 0 {
        let err = io::Error::last_os_error();
        return if err.kind() == io::ErrorKind::Interrupted {
            Ok(false)
        } else {
            Err(err)
        };
    }
    if n > 0 && fd.revents & libc::POLLNVAL != 0 {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    // An error or hang-up condition counts as readable: the owner's
    // next receive reports it.
    Ok(n > 0)
}

/// `WSAPoll` for `POLLRDNORM` (a datagram queued), the Winsock twin of
/// `poll(2)` (review P1-1). Its timeout is whole milliseconds, rounded
/// up for the same reason as above; the voice engine's 1 ms timer
/// resolution keeps it that precise while connected.
#[cfg(windows)]
fn wait_readable(socket: &UdpSocket, timeout: Duration) -> io::Result<bool> {
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Networking::WinSock::{
        WSAGetLastError, WSAPoll, POLLNVAL, POLLRDNORM, SOCKET, SOCKET_ERROR, WSAEINTR,
        WSAENOTSOCK, WSAPOLLFD,
    };

    let mut fd = WSAPOLLFD {
        fd: socket.as_raw_socket() as SOCKET,
        events: POLLRDNORM,
        revents: 0,
    };
    let ms = i32::try_from(round_up_ms(timeout)).unwrap_or(i32::MAX);
    // SAFETY: one valid `WSAPOLLFD` for the call's duration; the socket
    // is open while `socket` is borrowed, and Winsock was started when
    // std created it.
    let n = unsafe { WSAPoll(&raw mut fd, 1, ms) };
    if n == SOCKET_ERROR {
        // SAFETY: plain FFI, reads this thread's last Winsock error.
        let code = unsafe { WSAGetLastError() };
        return if code == WSAEINTR {
            Ok(false)
        } else {
            Err(io::Error::from_raw_os_error(code))
        };
    }
    if n > 0 && fd.revents & POLLNVAL != 0 {
        return Err(io::Error::from_raw_os_error(WSAENOTSOCK));
    }
    // POLLERR / POLLHUP count as readable: the owner's next receive
    // reports them.
    Ok(n > 0)
}

/// No way to wait on a socket here: report "maybe readable" after at
/// most a millisecond, which makes the caller poll as it always did.
#[cfg(not(any(unix, windows)))]
fn wait_readable(socket: &UdpSocket, timeout: Duration) -> io::Result<bool> {
    let _ = socket;
    std::thread::sleep(timeout.min(Duration::from_millis(1)));
    Ok(true)
}

/// `timeout` in whole milliseconds, never less than it.
#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn round_up_ms(timeout: Duration) -> u128 {
    timeout.as_nanos().div_ceil(1_000_000)
}

#[cfg(windows)]
mod windows_qos {
    //! qWAVE: `QOSCreateHandle` once, `QOSAddSocketToFlow` with
    //! `QOSTrafficTypeVoice` for the (socket, destination) pair. Without
    //! administrator rights Windows picks the DSCP itself (voice ⇒ 56,
    //! CS7); that is still a top-priority class for every `QoS` engine.

    use std::net::{SocketAddr, UdpSocket};
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::NetworkManagement::QoS::{
        QOSAddSocketToFlow, QOSCreateHandle, QOSRemoveSocketFromFlow, QOSTrafficTypeVoice,
        QOS_NON_ADAPTIVE_FLOW, QOS_VERSION,
    };
    use windows_sys::Win32::Networking::WinSock::{
        AF_INET, AF_INET6, IN6_ADDR, IN_ADDR, SOCKADDR, SOCKADDR_IN, SOCKADDR_IN6,
    };

    pub struct VoiceFlow {
        handle: HANDLE,
        flow_id: u32,
    }

    impl VoiceFlow {
        pub fn add(socket: &UdpSocket, peer: SocketAddr) -> Result<Self, String> {
            let version = QOS_VERSION {
                MajorVersion: 1,
                MinorVersion: 0,
            };
            let mut handle: HANDLE = 0;
            // SAFETY: plain FFI with valid out-pointers; qwave.dll is part
            // of Windows Vista and later.
            let ok = unsafe { QOSCreateHandle(&raw const version, &raw mut handle) };
            if ok == 0 {
                return Err(format!(
                    "QOSCreateHandle: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let mut flow_id: u32 = 0;
            let ok = match peer {
                SocketAddr::V4(a) => {
                    let sa = SOCKADDR_IN {
                        sin_family: AF_INET,
                        sin_port: a.port().to_be(),
                        sin_addr: IN_ADDR {
                            S_un: windows_sys::Win32::Networking::WinSock::IN_ADDR_0 {
                                S_addr: u32::from_ne_bytes(a.ip().octets()),
                            },
                        },
                        sin_zero: [0; 8],
                    };
                    // SAFETY: `sa` outlives the call; the cast is the
                    // documented sockaddr punning.
                    unsafe {
                        QOSAddSocketToFlow(
                            handle,
                            socket.as_raw_socket() as usize,
                            std::ptr::addr_of!(sa).cast::<SOCKADDR>(),
                            QOSTrafficTypeVoice,
                            QOS_NON_ADAPTIVE_FLOW,
                            &raw mut flow_id,
                        )
                    }
                }
                SocketAddr::V6(a) => {
                    let sa = SOCKADDR_IN6 {
                        sin6_family: AF_INET6,
                        sin6_port: a.port().to_be(),
                        sin6_flowinfo: a.flowinfo(),
                        sin6_addr: IN6_ADDR {
                            u: windows_sys::Win32::Networking::WinSock::IN6_ADDR_0 {
                                Byte: a.ip().octets(),
                            },
                        },
                        Anonymous: windows_sys::Win32::Networking::WinSock::SOCKADDR_IN6_0 {
                            sin6_scope_id: a.scope_id(),
                        },
                    };
                    // SAFETY: as above.
                    unsafe {
                        QOSAddSocketToFlow(
                            handle,
                            socket.as_raw_socket() as usize,
                            std::ptr::addr_of!(sa).cast::<SOCKADDR>(),
                            QOSTrafficTypeVoice,
                            QOS_NON_ADAPTIVE_FLOW,
                            &raw mut flow_id,
                        )
                    }
                }
            };
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                // SAFETY: handle came from QOSCreateHandle.
                unsafe { CloseHandle(handle) };
                return Err(format!("QOSAddSocketToFlow: {err}"));
            }
            Ok(Self { handle, flow_id })
        }
    }

    impl Drop for VoiceFlow {
        fn drop(&mut self) {
            // SAFETY: both values came from the qWAVE calls above; a
            // socket already closed just makes the removal a no-op.
            unsafe {
                QOSRemoveSocketFromFlow(self.handle, 0, self.flow_id, 0);
                CloseHandle(self.handle);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Everything queued on the socket comes out of one `recv_batch`
    /// call, however the platform's `recv` batches — the bug this
    /// guards against left all but the first datagram in the kernel
    /// queue on macOS and Windows.
    const N: usize = 300;

    #[test]
    fn recv_batch_drains_the_whole_socket_queue() {
        let mut rx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind rx");
        let tx = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind tx");
        let to = rx.local_addr().expect("addr");
        for i in 0..N {
            tx.send_to(&[u8::try_from(i % 256).unwrap(); 100], to)
                .expect("send");
        }
        // Let the loopback deliver.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = Vec::new();
        while got.len() < N && Instant::now() < deadline {
            let outcome = rx.recv_batch(|d| got.push(d.data.len())).expect("recv");
            if outcome.delivered == 0 {
                std::thread::sleep(Duration::from_millis(5));
            } else {
                // A single call must not stop while packets remain.
                assert!(outcome.drained || outcome.delivered >= RECV_CALL_BUDGET);
            }
        }
        assert_eq!(got.len(), N);
        assert!(got.iter().all(|len| *len == 100));
    }

    /// A batch reaches the peer as its datagrams, whether the socket
    /// segments it (GSO) or `send` splits it (no GSO, or GSO halted).
    #[test]
    fn a_segmented_transmit_arrives_as_its_datagrams() {
        let mut rx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind rx");
        let mut tx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind tx");
        let mut contents = vec![1u8; 300];
        contents.extend_from_slice(&[2u8; 120]);
        tx.send(&Transmit {
            destination: rx.local_addr().expect("addr"),
            ecn: None,
            contents: bytes::Bytes::from(contents),
            segment_size: Some(300),
            src_ip: None,
        });
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got = Vec::new();
        while got.len() < 2 && Instant::now() < deadline {
            rx.recv_batch(|d| got.push(d.data.to_vec())).expect("recv");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, vec![vec![1u8; 300], vec![2u8; 120]]);
        assert_eq!(tx.send_drops(), 0);
    }
}

#[cfg(test)]
mod read_waiter_tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// Nothing queued: the wait times out (and does not return early).
    /// A datagram arrives: the wait returns true until it is read, and
    /// times out again once it has been.
    #[test]
    fn wait_follows_what_is_queued() {
        let mut rx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind rx");
        let waiter = rx.read_waiter().expect("waiter");
        let start = Instant::now();
        assert!(!waiter.wait(Duration::from_millis(50)).expect("wait"));
        assert!(start.elapsed() >= Duration::from_millis(40));

        let tx = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind tx");
        tx.send_to(&[7u8; 32], rx.local_addr().expect("addr"))
            .expect("send");
        assert!(waiter.wait(Duration::from_secs(2)).expect("wait"));
        // Level-triggered: still readable until someone reads.
        assert!(waiter.wait(Duration::ZERO).expect("wait"));

        let mut got = 0;
        rx.recv_batch(|_| got += 1).expect("recv");
        assert_eq!(got, 1);
        assert!(!waiter.wait(Duration::from_millis(20)).expect("wait"));
    }

    /// A waiter blocked on another thread wakes as soon as the datagram
    /// lands, not at its timeout.
    #[test]
    fn a_blocked_wait_wakes_on_arrival() {
        let rx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind rx");
        let to = rx.local_addr().expect("addr");
        let waiter = rx.read_waiter().expect("waiter");
        let t = std::thread::spawn(move || {
            let start = Instant::now();
            let ready = waiter.wait(Duration::from_secs(5)).expect("wait");
            (ready, start.elapsed())
        });
        std::thread::sleep(Duration::from_millis(50));
        let tx = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind tx");
        tx.send_to(&[1u8; 8], to).expect("send");
        let (ready, took) = t.join().expect("join");
        assert!(ready);
        assert!(took < Duration::from_secs(2), "woke after {took:?}");
        drop(rx);
    }

    /// The owner's own wait: a timeout is slept in full (never cut a
    /// little short, which would make a deadline loop spin), an arrival
    /// ends it at once.
    #[test]
    fn wait_readable_sleeps_its_timeout_or_wakes_on_arrival() {
        let mut rx = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind rx");
        for timeout in [Duration::from_micros(300), Duration::from_millis(30)] {
            let start = Instant::now();
            assert!(!rx.wait_readable(timeout).expect("wait"));
            assert!(start.elapsed() >= timeout, "{timeout:?} ended early");
        }

        let tx = std::net::UdpSocket::bind("127.0.0.1:0").expect("bind tx");
        tx.send_to(&[3u8; 8], rx.local_addr().expect("addr"))
            .expect("send");
        let start = Instant::now();
        assert!(rx.wait_readable(Duration::from_secs(5)).expect("wait"));
        assert!(start.elapsed() < Duration::from_secs(2));
        let mut got = 0;
        rx.recv_batch(|_| got += 1).expect("recv");
        assert_eq!(got, 1);
        assert!(!rx.wait_readable(Duration::ZERO).expect("wait"));
    }
}

#[cfg(all(test, not(windows)))]
mod dscp_tests {
    use super::*;

    /// The voice mark is a real socket option: after `mark_voice` the
    /// kernel reports DSCP EF on the socket.
    #[test]
    fn mark_voice_sets_dscp_ef_on_the_socket() {
        let mut io = UdpIo::bind("127.0.0.1:0".parse().unwrap(), 1 << 20).expect("bind");
        io.mark_voice("127.0.0.1:5000".parse().unwrap());
        let tos = socket2::SockRef::from(&io.socket)
            .tos_v4()
            .expect("read tos");
        assert_eq!(tos, DSCP_EF << 2, "expected EF (46 << 2 = 184), got {tos}");
    }
}

/// The IPv6 traffic-class byte (the v6 twin of `set_tos_v4`). socket2
/// declares `set_tclass_v6` for macOS but not for iOS, although the
/// option exists there; iOS's own route to voice priority is
/// `SO_NET_SERVICE_TYPE` = `NET_SERVICE_TYPE_VO` (IOS-SPEC.md §7), so
/// until that lands an iPhone sends IPv6 unmarked — which carriers do to
/// marked traffic anyway.
#[cfg(not(any(windows, target_os = "ios")))]
fn set_tclass_v6(sock: &socket2::SockRef<'_>, tclass: u32) -> io::Result<()> {
    sock.set_tclass_v6(tclass)
}

#[cfg(target_os = "ios")]
fn set_tclass_v6(_sock: &socket2::SockRef<'_>, _tclass: u32) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "no IPv6 traffic-class binding on iOS",
    ))
}
