//! The test world: a real `ChatServer` and real client `Driver`s, every
//! message crossing the simulated wire through the full QUIC stack, on
//! a fake clock. The gateway's `tests/sim.rs` includes this file too.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use protocol::permissions::{RoleId, ROLE_GUEST, ROLE_MEMBER};
use protocol::{
    features, AdminCommand, AdminError, AdminOutcome, Auth, ClientId, ClientKeyProof,
    ClientMessage, ConvRef, DmFailReason, Lane, RefusedReason, ServerMessage, UserId,
};
use server::clock::Clock;
use server::config::{ChannelSettings, Config};
use server::server::ChatServer;
use transport::identity::{CLIENT_AUTH_EXPORTER_BYTES, CLIENT_AUTH_EXPORTER_LABEL};
use transport::sim::{LinkSpec, NodeId, SimNet};
use transport::{
    Budget, ClientKey, DisconnectReason, Driver, DriverHost, Event, Fingerprint, PeerId,
    ServerIdentity,
};

/// One step of simulated time.
const TICK: Duration = Duration::from_millis(2);
const SERVER_ADDR: &str = "10.0.0.1:5000";
/// How long a wait may take, in simulated time.
pub const WAIT: Duration = Duration::from_secs(5);
/// How long a wait on the server's other threads (the store, the
/// recorder) may take, in real time. The store looks for a change of
/// the CLI's every 2 s.
const REAL_WAIT: Duration = Duration::from_secs(10);

pub fn test_config(channels: Vec<ChannelSettings>) -> Config {
    let mut config = Config {
        channels,
        ..Config::default()
    };
    config.logging.link_stats_interval_secs = 0;
    // Memory mode unless a test turns the store on at a temp path.
    config.persistence.enabled = false;
    // Scenarios send a dozen lines in a few simulated milliseconds;
    // only `chat_is_rate_limited_per_session` wants the default bite.
    config.limits.chat.burst = 1000;
    config
}

/// A scratch directory of one test's own, for a real database. Gone
/// with the test, a failed one too. Declared before the `World` that
/// writes to it, so that it is dropped after it.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "baucord-e2e-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        // Best effort: a folder left behind is no reason to fail.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `test_config` with the `SQLite` store on at `dir/baucord.db`.
pub fn persistent_config(channels: Vec<ChannelSettings>, dir: &Path) -> Config {
    let mut config = test_config(channels);
    config.persistence.enabled = true;
    config.persistence.path = dir.join("baucord.db").to_string_lossy().into_owned();
    config
}

pub fn open_channel(name: &str, default: bool) -> ChannelSettings {
    ChannelSettings {
        name: name.to_string(),
        default,
        password: None,
        user_limit: None,
    }
}

pub struct World {
    pub net: SimNet,
    pub server: NodeId,
    pub fingerprint: Fingerprint,
    pub next_client: u8,
    /// Standing codes, minted at start, so tests that are not about
    /// admission just `connect` (a guest) or `connect_member`.
    pub guest_code: String,
    pub member_code: String,
}

pub struct TestClient {
    pub node: NodeId,
    /// The server, as this client's driver names it.
    pub peer: PeerId,
    /// The id the server assigned to this client.
    pub id: ClientId,
    /// This device's key: the identity the server knows it by.
    pub key: Arc<ClientKey>,
    pub inbox: Vec<ServerMessage>,
    pub events: Vec<Event>,
    /// What `hello` announces; an older client is this minus a bit.
    pub features: u64,
    /// The last request id `admin_ask` used: far from the small ones a
    /// test numbers by hand.
    next_request: u32,
}

/// Enough for `unwrap_err` on an admission verdict.
impl std::fmt::Debug for TestClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TestClient")
            .field("id", &self.id)
            .field("key", &self.key)
            .field("inbox", &self.inbox.len())
            .finish_non_exhaustive()
    }
}

impl World {
    pub fn new(config: Config) -> Self {
        let _ = env_logger::builder().is_test(true).try_init();
        let identity = ServerIdentity::generate();
        let fingerprint = identity.fingerprint();
        let mut server = ChatServer::new(config, &identity).expect("server start");
        let (guest_code, _) = server
            .mint_invite(None, ROLE_GUEST, None, None)
            .expect("guest invite");
        let (member_code, _) = server
            .mint_invite(None, ROLE_MEMBER, None, None)
            .expect("member invite");
        let mut net = SimNet::new(0xBA0C);
        let server = net.add_node(server, SERVER_ADDR.parse().expect("addr"));
        World {
            net,
            server,
            fingerprint,
            next_client: 2,
            guest_code,
            member_code,
        }
    }

    /// A server and its administrator, "mpw", in through the code of
    /// the first start.
    pub fn with_owner(config: Config) -> (Self, TestClient) {
        let mut world = Self::new(config);
        let owner = world.connect_owner();
        (world, owner)
    }

    /// Connect "mpw" with the bootstrap code: the administrator.
    pub fn connect_owner(&mut self) -> TestClient {
        let code = self.bootstrap_code();
        self.connect_as("mpw", Auth::Invite { code })
    }

    /// Mint a code granting `role` (as the operator would from the
    /// CLI, or an admin from the client).
    pub fn invite(&mut self, role: RoleId) -> String {
        self.server()
            .mint_invite(None, role, None, None)
            .expect("invite")
            .0
    }

    /// Jump the server's wall clock forward without ticking through
    /// the interval (invite expiry, restriction `until`).
    pub fn advance_wall(&mut self, by: Duration) {
        let now = self.net.now();
        let wall =
            self.server().clock().wall_ms(now) + u64::try_from(by.as_millis()).expect("fits");
        self.server().set_clock(Clock::fixed(wall, now));
    }

    /// The bootstrap admin code from the startup log.
    pub fn bootstrap_code(&mut self) -> String {
        self.server()
            .bootstrap_invite()
            .expect("bootstrap invite")
            .to_string()
    }

    pub fn server(&mut self) -> &mut ChatServer {
        self.net
            .host_mut::<ChatServer>(self.server)
            .expect("server node")
    }

    /// One tick: move datagrams, run the server, collect what the
    /// clients received.
    pub fn pump(&mut self, clients: &mut [&mut TestClient]) {
        // A store read out: let the real clock move too, or a loaded
        // machine runs the read's deadline out in simulated time
        // before the database thread is even scheduled.
        if self.server().persistence().reads_in_flight() > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        self.net.step(TICK);
        self.run_server_and_collect(clients);
    }

    /// One pass the way the real main loop runs: asleep until the
    /// server's `next_wake` or the next datagram, whichever is first.
    /// The fixed tick of [`Self::pump`] hid a periodic job `next_wake`
    /// forgets: the server here would sleep past it.
    pub fn pump_on_wake(&mut self, clients: &mut [&mut TestClient]) {
        let now = self.net.now();
        let wake = self.server().next_wake();
        self.net
            .step_to_next_event(wake.saturating_duration_since(now));
        self.run_server_and_collect(clients);
    }

    pub fn run_server_and_collect(&mut self, clients: &mut [&mut TestClient]) {
        let now = self.net.now();
        self.server().update(now);
        for c in clients.iter_mut() {
            let driver = self.net.driver(c.node);
            c.events.extend(driver.drain_events());
            for lane in [Lane::Control, Lane::Signal, Lane::Media] {
                while let Some(raw) = driver.recv(c.peer, lane) {
                    if let Some(msg) = protocol::decode_server_message(&raw) {
                        c.inbox.push(msg);
                    }
                }
            }
        }
    }

    pub fn settle(&mut self, clients: &mut [&mut TestClient], d: Duration) {
        let until = self.net.now() + d;
        while self.net.now() < until {
            self.pump(clients);
        }
    }

    /// Pump the world and give the server's other threads (the
    /// recorder, the store) real time to answer, until `done` does.
    /// Fails with `what` after [`REAL_WAIT`]. For a message in one
    /// inbox there is [`TestClient::wait_real`].
    #[track_caller]
    pub fn wait_real<T>(
        &mut self,
        clients: &mut [&mut TestClient],
        what: &str,
        mut done: impl FnMut(&mut World, &mut [&mut TestClient]) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + REAL_WAIT;
        loop {
            if let Some(found) = done(self, clients) {
                return found;
            }
            assert!(
                Instant::now() < deadline,
                "{what}; inboxes: {:?}",
                clients.iter().map(|c| &c.inbox).collect::<Vec<_>>()
            );
            self.settle(clients, Duration::from_millis(20));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Open a transport connection (no Hello yet) and wait for the
    /// handshake.
    pub fn open(&mut self) -> TestClient {
        let mut client = self.open_attempt();
        let deadline = self.net.now() + WAIT;
        while !self.net.driver(client.node).is_connected(client.peer) {
            assert!(self.net.now() < deadline, "handshake timed out");
            self.pump(&mut [&mut client]);
        }
        client
    }

    /// An address of its own for the next client.
    pub fn next_addr(&mut self) -> SocketAddr {
        let addr = format!("10.0.0.{}:6000", self.next_client)
            .parse()
            .expect("addr");
        self.next_client += 1;
        addr
    }

    /// A client's driver, on its way to the server.
    pub fn dial(&self) -> (Driver, PeerId) {
        let mut driver =
            Driver::new_client(Some(self.fingerprint), Budget::client()).expect("client");
        let peer = driver
            .connect(self.net.now(), SERVER_ADDR.parse().expect("addr"))
            .expect("connect");
        (driver, peer)
    }

    /// Put a client on the network, 10 ms from the server.
    pub fn add_client(&mut self, host: impl DriverHost, addr: SocketAddr) -> NodeId {
        let node = self.net.add_node(host, addr);
        self.net.set_link(
            self.server,
            node,
            LinkSpec::clean(Duration::from_millis(10)),
        );
        node
    }

    /// Start a transport connection without waiting for the outcome.
    pub fn open_attempt(&mut self) -> TestClient {
        let addr = self.next_addr();
        self.open_attempt_from(addr)
    }

    pub fn open_attempt_from(&mut self, addr: SocketAddr) -> TestClient {
        let (driver, peer) = self.dial();
        let node = self.add_client(driver, addr);
        TestClient {
            node,
            peer,
            id: 0,
            key: Arc::new(ClientKey::generate()),
            inbox: Vec::new(),
            events: Vec::new(),
            features: features::CLIENT_1_1,
            next_request: 1_000,
        }
    }

    /// Connect a fresh device as a guest through the standing guest
    /// code and wait for `Init` (panics on refusal).
    pub fn connect(&mut self, name: &str) -> TestClient {
        let code = self.guest_code.clone();
        self.connect_as(name, Auth::Invite { code })
    }

    /// Connect a fresh device as a member: what the tests about media
    /// use, since sharing and uploading need `SHARE` / `UPLOAD`
    /// (spec §4).
    pub fn connect_member(&mut self, name: &str) -> TestClient {
        let code = self.member_code.clone();
        self.connect_as(name, Auth::Invite { code })
    }

    /// Connect a fresh device with `auth` and wait for `Init`.
    pub fn connect_as(&mut self, name: &str, auth: Auth) -> TestClient {
        let key = Arc::new(ClientKey::generate());
        self.connect_with_key(name, auth, key)
    }

    /// Connect a device whose key the server may already know, and
    /// step out of the lobby into the first room (DECISIONS.md S15):
    /// every test here was written for a world where connecting made
    /// you visible in channel 0, which a join now does. Tests about
    /// the lobby itself use `connect_lobby`.
    pub fn connect_with_key(&mut self, name: &str, auth: Auth, key: Arc<ClientKey>) -> TestClient {
        let mut client = self.connect_lobby_with_key(name, auth, key);
        client.join(self, 0, None);
        let id = client.id;
        client.wait_for(self, &mut [], |m| match m {
            ServerMessage::UserMovedChannel {
                client_id,
                channel_id: 0,
            } if *client_id == id => Some(()),
            _ => None,
        });
        // The join's own echo would satisfy a later "wait for my move"
        // in a test; the inbox is left as a pre-lobby connect left it.
        client.inbox.retain(|m| {
            !matches!(m, ServerMessage::UserMovedChannel { client_id, channel_id: 0 }
                if *client_id == id)
        });
        client
    }

    /// Connect and stay in the lobby: announced to nobody until a
    /// `join`.
    pub fn connect_lobby(&mut self, name: &str) -> TestClient {
        let code = self.guest_code.clone();
        let key = Arc::new(ClientKey::generate());
        self.connect_lobby_with_key(name, Auth::Invite { code }, key)
    }

    pub fn connect_lobby_with_key(
        &mut self,
        name: &str,
        auth: Auth,
        key: Arc<ClientKey>,
    ) -> TestClient {
        let mut client = self.open();
        client.key = key;
        client.hello(self, name, auth);
        let id = client.wait_for(self, &mut [], |m| match m {
            ServerMessage::Init { client_id, .. } => Some(*client_id),
            _ => None,
        });
        client.id = id;
        client
    }

    /// Connect from a chosen source address and say Hello, returning the
    /// server's verdict.
    pub fn try_connect_from(
        &mut self,
        addr: SocketAddr,
        name: &str,
        auth: Auth,
        key: Option<Arc<ClientKey>>,
    ) -> Result<TestClient, RefusedReason> {
        let mut client = self.open_attempt_from(addr);
        if let Some(key) = key {
            client.key = key;
        }
        let deadline = self.net.now() + WAIT;
        while !self.net.driver(client.node).is_connected(client.peer) {
            assert!(self.net.now() < deadline, "handshake timed out");
            self.pump(&mut [&mut client]);
        }
        self.admission(&mut client, name, auth).map(|()| client)
    }

    /// Say Hello with a fresh device and return the verdict.
    pub fn try_connect(&mut self, name: &str, auth: Auth) -> Result<TestClient, RefusedReason> {
        let mut client = self.open();
        self.admission(&mut client, name, auth).map(|()| client)
    }

    /// Say Hello with a known device and return the verdict.
    pub fn try_connect_with_key(
        &mut self,
        name: &str,
        auth: Auth,
        key: Arc<ClientKey>,
    ) -> Result<TestClient, RefusedReason> {
        let mut client = self.open();
        client.key = key;
        self.admission(&mut client, name, auth).map(|()| client)
    }

    pub fn admission(
        &mut self,
        client: &mut TestClient,
        name: &str,
        auth: Auth,
    ) -> Result<(), RefusedReason> {
        client.hello(self, name, auth);
        let deadline = self.net.now() + WAIT;
        loop {
            self.pump(&mut [client]);
            for m in &client.inbox {
                match m {
                    ServerMessage::Welcome { client_id, .. } => {
                        client.id = *client_id;
                        return Ok(());
                    }
                    ServerMessage::Refused { reason } => return Err(reason.clone()),
                    _ => {}
                }
            }
            assert!(self.net.now() < deadline, "no admission verdict");
        }
    }
}

impl TestClient {
    /// `Hello` the way the 1.1 client sends it: the device key signs
    /// this connection's TLS exporter.
    pub fn hello(&mut self, world: &mut World, name: &str, auth: Auth) {
        let mut exported = [0u8; CLIENT_AUTH_EXPORTER_BYTES];
        world
            .net
            .driver(self.node)
            .export_keying_material(self.peer, CLIENT_AUTH_EXPORTER_LABEL, b"", &mut exported)
            .expect("exporter after handshake");
        let proof = ClientKeyProof {
            public_key: self.key.public_key(),
            signature: self.key.sign(&exported),
        };
        self.send(
            world,
            &ClientMessage::Hello {
                username: name.to_string(),
                auth,
                client_key: Some(proof),
                features: self.features,
                client_version: protocol::CLIENT_VERSION.to_string(),
            },
        );
    }

    /// `Hello` the way a 1.0 client sends it: the shared password, no key.
    pub fn hello_legacy(&mut self, world: &mut World, name: &str, password: Option<&str>) {
        self.send(
            world,
            &ClientMessage::Hello {
                username: name.to_string(),
                auth: Auth::Shared {
                    password: password.map(str::to_string),
                },
                client_key: None,
                features: features::TELEMETRY | features::IDENTITY,
                client_version: "1.0.3".to_string(),
            },
        );
    }

    /// Close the connection the way the client's Disconnect button
    /// does, and let the server notice.
    pub fn leave(mut self, world: &mut World) {
        let now = world.net.now();
        world.net.driver(self.node).close(now, self.peer, "bye");
        world.settle(&mut [&mut self], Duration::from_secs(1));
    }

    /// Send an admin command tagged `request_id`.
    pub fn admin(&mut self, world: &mut World, request_id: u32, command: AdminCommand) {
        self.send(
            world,
            &ClientMessage::Admin {
                request_id,
                command,
            },
        );
    }

    /// Wait for the answer to `request_id`.
    #[track_caller]
    pub fn admin_result(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        request_id: u32,
    ) -> Result<AdminOutcome, AdminError> {
        self.wait_for(world, others, |m| match m {
            ServerMessage::AdminResult {
                request_id: id,
                result,
            } if *id == request_id => Some(result.clone()),
            _ => None,
        })
    }

    /// Run an admin command and wait for its answer.
    #[track_caller]
    pub fn admin_ask(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        command: AdminCommand,
    ) -> Result<AdminOutcome, AdminError> {
        self.next_request += 1;
        let request_id = self.next_request;
        self.admin(world, request_id, command);
        self.admin_result(world, others, request_id)
    }

    /// An admin command that must be done.
    #[track_caller]
    pub fn admin_ok(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        command: AdminCommand,
    ) {
        assert_eq!(
            self.admin_ask(world, others, command),
            Ok(AdminOutcome::Done)
        );
    }

    /// An admin command that must be refused with `why`.
    #[track_caller]
    pub fn admin_err(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        command: AdminCommand,
        why: AdminError,
    ) {
        assert_eq!(self.admin_ask(world, others, command), Err(why));
    }

    /// The `Session` the server sent after `Welcome`.
    pub fn session(&self) -> Option<(UserId, u64, bool)> {
        self.inbox.iter().find_map(|m| match m {
            ServerMessage::Session {
                user_id,
                permissions,
                persistent,
            } => Some((*user_id, *permissions, *persistent)),
            _ => None,
        })
    }

    pub fn send(&mut self, world: &mut World, msg: &ClientMessage) {
        let bytes = protocol::encode_client_message(msg).expect("encode");
        let now = world.net.now();
        world
            .net
            .driver(self.node)
            .send(now, self.peer, msg.lane(), &bytes)
            .expect("send");
    }

    /// Send an image the way the real client does — chunked on one
    /// Media stream.
    pub fn send_image(&mut self, world: &mut World, upload_id: u32, blob: &[u8]) {
        let count = u32::try_from(blob.len().div_ceil(protocol::IMAGE_CHUNK_BYTES)).unwrap();
        let frames: Vec<protocol::Bytes> = blob
            .chunks(protocol::IMAGE_CHUNK_BYTES)
            .enumerate()
            .map(|(i, chunk)| {
                let msg = ClientMessage::ChatImageChunk {
                    upload_id,
                    index: u32::try_from(i).unwrap(),
                    count,
                    data: chunk.to_vec(),
                };
                protocol::Bytes::from(protocol::encode_client_message(&msg).expect("encode"))
            })
            .collect();
        let now = world.net.now();
        world
            .net
            .driver(self.node)
            .send_media(now, self.peer, frames)
            .expect("send_media");
    }

    /// Completed relayed images seen so far: fold the chunk stream in
    /// the inbox into per-(sender, upload) tallies.
    pub fn images_completed(&self) -> usize {
        let mut got: HashMap<(u64, u32), (u32, u32)> = HashMap::new();
        for msg in &self.inbox {
            if let ServerMessage::ChatImageChunk {
                client_id,
                upload_id,
                count,
                ..
            } = msg
            {
                let e = got.entry((*client_id, *upload_id)).or_insert((0, *count));
                e.0 += 1;
            }
        }
        got.values()
            .filter(|(received, count)| received >= count)
            .count()
    }

    /// Announce and send a blob the way the client does (spec §7):
    /// `UploadBegin` on the signal lane, then the chunks on one Media
    /// stream when the server wants them. Returns the hash.
    pub fn upload_blob(
        &mut self,
        world: &mut World,
        upload_id: u32,
        mime: &str,
        bytes: &[u8],
    ) -> [u8; 32] {
        let sha256 = transport::sha256::digest(bytes);
        self.send(
            world,
            &ClientMessage::UploadBegin {
                upload_id,
                name: "avatar.png".into(),
                mime: mime.into(),
                size: u32::try_from(bytes.len()).unwrap(),
                sha256,
            },
        );
        let needed = self.wait_for(world, &mut [], |m| match m {
            ServerMessage::UploadAccept {
                upload_id: id,
                needed,
            } if *id == upload_id => Some(*needed),
            ServerMessage::UploadRejected {
                upload_id: id,
                reason,
            } if *id == upload_id => {
                panic!("upload rejected: {reason:?}")
            }
            _ => None,
        });
        if needed {
            self.send_blob_chunks(world, upload_id, bytes);
        }
        sha256
    }

    /// The chunks of an announced upload, on one paced Media stream.
    pub fn send_blob_chunks(&mut self, world: &mut World, upload_id: u32, bytes: &[u8]) {
        let count = u32::try_from(bytes.len().div_ceil(protocol::IMAGE_CHUNK_BYTES)).unwrap();
        let frames: Vec<protocol::Bytes> = bytes
            .chunks(protocol::IMAGE_CHUNK_BYTES)
            .enumerate()
            .map(|(i, chunk)| {
                let msg = ClientMessage::UploadChunk {
                    upload_id,
                    index: u32::try_from(i).unwrap(),
                    count,
                    data: chunk.to_vec(),
                };
                protocol::Bytes::from(protocol::encode_client_message(&msg).expect("encode"))
            })
            .collect();
        let now = world.net.now();
        world
            .net
            .driver(self.node)
            .send_media(now, self.peer, frames)
            .expect("send_media");
    }

    /// A fetched blob reassembled from the inbox, once every chunk is in.
    pub fn blob_received(&self, blob_id: &[u8; 32]) -> Option<Vec<u8>> {
        let mut parts: Vec<Option<Vec<u8>>> = Vec::new();
        for msg in &self.inbox {
            if let ServerMessage::BlobChunk {
                blob_id: id,
                index,
                count,
                data,
            } = msg
                && id == blob_id
            {
                parts.resize(*count as usize, None);
                parts[*index as usize] = Some(data.clone());
            }
        }
        if parts.is_empty() || parts.iter().any(Option::is_none) {
            return None;
        }
        Some(parts.into_iter().flatten().flatten().collect())
    }

    /// Pump until `pred` finds a match in this client's inbox
    /// (returned), or panic after 5 s of simulated time.
    #[track_caller]
    pub fn wait_for<T>(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        mut pred: impl FnMut(&ServerMessage) -> Option<T>,
    ) -> T {
        let deadline = world.net.now() + WAIT;
        loop {
            if let Some(found) = self.inbox.iter().find_map(&mut pred) {
                return found;
            }
            assert!(
                world.net.now() < deadline,
                "timed out waiting for message; inbox: {:?}",
                self.inbox
            );
            let mut all: Vec<&mut TestClient> = vec![self];
            all.extend(others.iter_mut().map(|c| &mut **c));
            world.pump(&mut all);
        }
    }

    /// [`Self::wait_for`], for what comes from the server's other
    /// threads: real time passes too ([`World::wait_real`]).
    #[track_caller]
    pub fn wait_real<T>(
        &mut self,
        world: &mut World,
        others: &mut [&mut TestClient],
        mut pred: impl FnMut(&ServerMessage) -> Option<T>,
    ) -> T {
        let mut all: Vec<&mut TestClient> = vec![self];
        all.extend(others.iter_mut().map(|c| &mut **c));
        world.wait_real(&mut all, "timed out waiting for message", |_, all| {
            all[0].inbox.iter().find_map(&mut pred)
        })
    }

    /// Pump until this client's connection is closed.
    #[track_caller]
    pub fn wait_closed(&mut self, world: &mut World, others: &mut [&mut TestClient]) {
        let deadline = world.net.now() + WAIT;
        while self.disconnected().is_none() {
            assert!(world.net.now() < deadline, "the connection never closed");
            let mut all: Vec<&mut TestClient> = vec![self];
            all.extend(others.iter_mut().map(|c| &mut **c));
            world.pump(&mut all);
        }
    }

    pub fn join(&mut self, world: &mut World, channel_id: u16, password: Option<&str>) {
        self.send(
            world,
            &ClientMessage::JoinChannel {
                channel_id,
                password: password.map(str::to_string),
            },
        );
    }

    pub fn disconnected(&self) -> Option<&DisconnectReason> {
        self.events.iter().find_map(|e| match e {
            Event::Disconnected { reason, .. } => Some(reason),
            _ => None,
        })
    }
}

/// A PNG as the relay reads one: the magic and an IHDR saying 16×16
/// (the relay checks a picture's size from its header), then `seed`
/// to `len` bytes.
pub fn png_blob(seed: u8, len: usize) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(b"IHDR");
    v.extend_from_slice(&16u32.to_be_bytes());
    v.extend_from_slice(&16u32.to_be_bytes());
    v.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend(std::iter::repeat_n(seed, len.saturating_sub(v.len())));
    v
}

/// Upload `bytes` as a file named `name` and post it into `conv`;
/// returns the message id the server acked.
// A test helper that plays one whole upload; a struct for its eight
// knobs would be read in exactly one place.
#[expect(clippy::too_many_arguments)]
pub fn post_file(
    who: &mut TestClient,
    w: &mut World,
    peers: &mut [&mut TestClient],
    upload_id: u32,
    name: &str,
    mime: &str,
    bytes: &[u8],
    conv: ConvRef,
) -> Result<(u64, [u8; 32]), DmFailReason> {
    let sha256 = transport::sha256::digest(bytes);
    who.send(
        w,
        &ClientMessage::UploadBegin {
            upload_id,
            name: name.into(),
            mime: mime.into(),
            size: u32::try_from(bytes.len()).unwrap(),
            sha256,
        },
    );
    let needed = who.wait_for(w, peers, |m| match m {
        ServerMessage::UploadAccept {
            upload_id: id,
            needed,
        } if *id == upload_id => Some(*needed),
        ServerMessage::UploadRejected {
            upload_id: id,
            reason,
        } if *id == upload_id => panic!("upload rejected: {reason:?}"),
        _ => None,
    });
    if needed {
        who.send_blob_chunks(w, upload_id, bytes);
        who.wait_for(w, peers, |m| match m {
            ServerMessage::UploadDone { upload_id: id, .. } if *id == upload_id => Some(()),
            ServerMessage::UploadRejected {
                upload_id: id,
                reason,
            } if *id == upload_id => panic!("upload rejected: {reason:?}"),
            _ => None,
        });
    }
    let client_ref = upload_id + 1_000;
    who.send(
        w,
        &ClientMessage::SendFile {
            conv,
            blob_id: sha256,
            client_ref,
        },
    );
    who.wait_for(w, peers, |m| match m {
        ServerMessage::MessageAck {
            client_ref: r,
            msg_id,
        } if *r == client_ref => Some(Ok((*msg_id, sha256))),
        ServerMessage::MessageFailed {
            client_ref: r,
            reason,
        } if *r == client_ref => Some(Err(*reason)),
        _ => None,
    })
}

/// Wait until the persistence thread has written everything queued, so
/// the CLI finds the rows.
#[track_caller]
pub fn wait_for_rows(w: &mut World) {
    poll_real("the rows never landed", || {
        w.server().persistence().stats().settled.then_some(())
    });
}

/// Ask `done` in real time until it answers: for what a thread of the
/// server's does with nobody ticking the world. Fails with `what`
/// after [`REAL_WAIT`].
#[track_caller]
pub fn poll_real<T>(what: &str, mut done: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + REAL_WAIT;
    loop {
        if let Some(found) = done() {
            return found;
        }
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
