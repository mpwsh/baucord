//! Per-side transport budgets (spec §4.5).
//!
//! quinn-proto's own defaults are tuned for bulk transfer; left alone
//! they would grow the relay from a few MB idle to tens of MB and add
//! latency-shaped buffers. Everything here is a **[default]** to confirm
//! against measured footprint at M5; the shape is what matters: every
//! real-time queue has a byte bound *and* (in the driver) a time bound.

use std::sync::Arc;
use std::time::Duration;

use quinn_proto::{AckFrequencyConfig, IdleTimeout, MtuDiscoveryConfig, TransportConfig, VarInt};

/// One side's transport budget.
#[derive(Debug, Clone)]
pub struct Budget {
    /// No traffic for this long ⇒ the connection is dead. Path changes
    /// do not count as idle.
    pub max_idle_timeout: Duration,
    /// Send a PING when idle for this long (`None`: the peer keeps the
    /// connection alive).
    pub keep_alive_interval: Option<Duration>,
    /// PING too when nothing was heard for this long ([`Driver`]'s own
    /// timer, which [`Driver::set_waiting`] stops): the client's livelier
    /// keep-alive, while somebody is there to notice a dead link.
    ///
    /// [`Driver`]: crate::Driver
    /// [`Driver::set_waiting`]: crate::Driver::set_waiting
    pub ping_when_quiet: Option<Duration>,
    /// Peer-advertised ack delay bound.
    pub max_ack_delay: Duration,
    /// Buffered inbound DATAGRAM frames not yet read by the app.
    pub datagram_receive_buffer: usize,
    /// Outbound DATAGRAM frames waiting for a packet.
    pub datagram_send_buffer: usize,
    /// Flow-control credit we grant the peer per stream.
    pub stream_receive_window: u64,
    /// Flow-control credit we grant the peer for the whole connection.
    pub receive_window: u64,
    /// Unacknowledged stream data we hold, all streams together. This
    /// is the transport-level **depth bound** for video (§6.2): once it
    /// is full, writes block, bytes wait in the driver's own queues with
    /// timestamps, and the 500 ms deadline can act on them. 512 KiB is
    /// 0.5 s at the top video rung and still 40 Mbit/s at 100 ms RTT.
    pub send_window: u64,
    /// Unidirectional streams the peer may have open at once.
    pub max_concurrent_uni_streams: u32,
    /// Bidirectional streams the peer may have open at once.
    pub max_concurrent_bidi_streams: u32,
    /// What the congestion controller assumes the round trip is before it
    /// has measured one.
    pub initial_rtt: Duration,
    /// Bytes per second at which Media-lane uploads drain onto the
    /// wire, so bulk never fills the bottleneck queue voice shares.
    pub media_pace_bytes_per_sec: usize,
    /// Kernel UDP socket buffer target, send and receive.
    pub socket_buffer_bytes: usize,
    /// Mark outgoing packets as voice-class (DSCP EF / qWAVE voice
    /// flow) so home routers and gaming `QoS` engines prioritize them
    /// instead of dropping unknown UDP under contention. Client side;
    /// the relay's packets are marked by whoever runs its network.
    pub mark_voice: bool,
}

/// Datagram MTU everything assumes until discovery raises it: voice fits
/// with room to spare, video chunks were sized for it.
pub const INITIAL_MTU: u16 = 1200;

/// How long a client lets its connection sit silent before it pings.
/// It was 2 s, which on a phone in the lobby — nothing to say, nothing
/// to hear — was a packet every two seconds for hours, and a cellular
/// radio that never idled. Five seconds is well inside
/// any NAT's UDP timeout (30 s at the tightest), and inside the 30 s
/// idle timeout it is still five pings and their retransmissions: the
/// simulator holds an idle connection through twenty minutes of 40 %
/// loss (`an_idle_connection_survives_heavy_loss_on_the_slow_keep_alive`).
/// In a voice room the connection is never silent and this never fires.
/// The cost: QUIC restarts the idle timer at the first packet sent after
/// the last one received, so a client with nothing to say notices a
/// dead link up to this much after the idle timeout — 35 s, where it
/// was 32 (`a_dead_peer_is_detected_by_the_idle_timeout`). Ten seconds
/// was tried first and made that 40 s: too slow to notice.
pub const CLIENT_KEEP_ALIVE: Duration = Duration::from_secs(5);

/// The same for a client nobody is looking at, out of every room
/// ([`crate::Driver::set_waiting`]): a phone in a pocket. A cellular
/// radio stays up some ten seconds after each packet, so at five it
/// never rested. The server's ping ([`SERVER_KEEP_ALIVE`]) comes first
/// and this never fires; it is for a server from before 1.3.0, which
/// sends none, and for a phone that changed networks, whose new address
/// the server only learns from a packet. Inside the 30 s idle timeout,
/// with room for a retransmission or two.
pub const WAITING_KEEP_ALIVE: Duration = Duration::from_secs(22);

/// How long the server lets a connection go quiet before it sends a
/// PING ([`Budget::server`]).
pub const SERVER_KEEP_ALIVE: Duration = Duration::from_secs(20);

impl Budget {
    /// The desktop / mobile client: small buffers, keeps the connection
    /// alive itself.
    #[must_use]
    pub fn client() -> Self {
        Self {
            // 30 s (spec: 15 s): a Wi-Fi roam or ISP hiccup of 15–25 s
            // now survives instead of ending the session; the roster
            // shows a dead peer for up to 30 s in exchange. A keep-alive
            // every [`CLIENT_KEEP_ALIVE`], so a lossy link still lands
            // some in the window.
            max_idle_timeout: Duration::from_secs(30),
            keep_alive_interval: Some(WAITING_KEEP_ALIVE),
            ping_when_quiet: Some(CLIENT_KEEP_ALIVE),
            max_ack_delay: Duration::from_millis(25),
            datagram_receive_buffer: 64 * 1024,
            datagram_send_buffer: 32 * 1024,
            stream_receive_window: 512 * 1024,
            receive_window: 2 * 1024 * 1024,
            send_window: 512 * 1024,
            // What the server may have open to us at once: every file it
            // sends is a stream, and so is each camera's and share's
            // video group. At 32, a new device fetching every avatar left
            // none for a camera's next group. A stream costs
            // nothing until used; `receive_window` still bounds the bytes.
            max_concurrent_uni_streams: 256,
            max_concurrent_bidi_streams: 4,
            initial_rtt: Duration::from_millis(100),
            media_pace_bytes_per_sec: protocol::MEDIA_UPLOAD_PACE,
            socket_buffer_bytes: 8 * 1024 * 1024,
            mark_voice: true,
        }
    }

    /// The relay: RAM buys headroom, never depth — video and datagram
    /// queues are additionally time-bounded in the driver.
    #[must_use]
    pub fn server() -> Self {
        Self {
            // Matches the client; QUIC uses the smaller of the two.
            max_idle_timeout: Duration::from_secs(30),
            // A PING after 20 s of quiet. A phone in the lobby with its
            // screen off sleeps through its own 5 s keep-alive, and a
            // 1.2.1 server sends a quiet session nothing (ANDROID-SPEC.md
            // D68): both sides timed out at 30 s and the phone lost its
            // session. This wakes it, refreshes its NAT mapping and
            // resets both timers — one small packet every 20 s, where
            // the server's reports every 2 s did it before 1.2.1
            // (review 2026-10, P1-6; D74).
            keep_alive_interval: Some(SERVER_KEEP_ALIVE),
            ping_when_quiet: None,
            max_ack_delay: Duration::from_millis(25),
            datagram_receive_buffer: 256 * 1024,
            datagram_send_buffer: 256 * 1024,
            stream_receive_window: 2 * 1024 * 1024,
            receive_window: 16 * 1024 * 1024,
            // Per viewer connection; see the field doc. The spec's 32 MiB
            // would be 30 s of depth toward a behind viewer.
            send_window: 512 * 1024,
            max_concurrent_uni_streams: 64,
            max_concurrent_bidi_streams: 4,
            initial_rtt: Duration::from_millis(100),
            media_pace_bytes_per_sec: 1024 * 1024,
            socket_buffer_bytes: 64 * 1024 * 1024,
            mark_voice: false,
        }
    }

    /// The quinn-proto configuration for this budget.
    ///
    /// # Panics
    /// If a window exceeds the QUIC varint range (2^62), which no budget
    /// here approaches.
    #[must_use]
    pub fn transport_config(&self) -> Arc<TransportConfig> {
        let mut cfg = TransportConfig::default();
        cfg.max_idle_timeout(Some(
            IdleTimeout::try_from(self.max_idle_timeout).expect("idle timeout fits a varint"),
        ));
        cfg.keep_alive_interval(self.keep_alive_interval);
        let mut ack = AckFrequencyConfig::default();
        ack.max_ack_delay(Some(self.max_ack_delay));
        cfg.ack_frequency_config(Some(ack));
        cfg.datagram_receive_buffer_size(Some(self.datagram_receive_buffer));
        cfg.datagram_send_buffer_size(self.datagram_send_buffer);
        cfg.stream_receive_window(varint(self.stream_receive_window));
        cfg.receive_window(varint(self.receive_window));
        cfg.send_window(self.send_window);
        cfg.max_concurrent_uni_streams(VarInt::from_u32(self.max_concurrent_uni_streams));
        cfg.max_concurrent_bidi_streams(VarInt::from_u32(self.max_concurrent_bidi_streams));
        cfg.initial_rtt(self.initial_rtt);
        cfg.initial_mtu(INITIAL_MTU);
        cfg.min_mtu(INITIAL_MTU);
        cfg.mtu_discovery_config(Some(MtuDiscoveryConfig::default()));
        // Decision 7: default controller (Cubic) with pacing; ladders
        // stay in charge. Fairness off: priorities decide who sends.
        cfg.send_fairness(false);
        Arc::new(cfg)
    }
}

fn varint(v: u64) -> VarInt {
    VarInt::from_u64(v).expect("window fits a varint")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_budgets_build_a_transport_config() {
        let _ = Budget::client().transport_config();
        let _ = Budget::server().transport_config();
    }

    #[test]
    fn both_sides_keep_alive_inside_the_idle_timeout() {
        for budget in [Budget::client(), Budget::server()] {
            let every = budget.keep_alive_interval.expect("a keep-alive");
            assert!(every < budget.max_idle_timeout, "{every:?}");
        }
        // The server's is the rarer one: a phone pays for each. Left
        // waiting, the phone leaves it to the server.
        let (client, server) = (Budget::client(), Budget::server());
        assert!(server.keep_alive_interval > client.ping_when_quiet);
        assert!(server.keep_alive_interval < client.keep_alive_interval);
    }
}
