// network.rs — QUIC client + network thread.
//
// NetworkClient handles the session (transport driver, admission,
// protocol, serialization); NetworkThreadHandle owns the thread that
// pumps it and routes voice packets to the voice thread and video
// groups to the screen thread.
//
// All wire protocol types come from the shared `protocol` crate; the
// transport (quinn-proto driven from this thread, no runtime) from
// `transport`.
//
// Authentication (spec §3): the server's identity is an Ed25519 key we
// pin by fingerprint — from the invite string, or on first use — and
// the room password rides inside `Hello` over the encrypted connection.
// Our own key signs the TLS exporter so the server can derive a stable
// user id. A server whose key changed is refused before any application
// data flows; the UI decides whether to accept the new one.
//
// Media attribution: relayed media arrives wrapped in the server's
// sender envelope ([sender_id: u64][packet]) — the sender id is stamped
// by the server from the authenticated transport, so it cannot be
// spoofed by other clients. See `protocol::relayed`.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use audio::{AudioPacket, IncomingSender, PayloadType};
use crossbeam_channel::{Receiver, RecvError, Sender, TryRecvError};
use log::{debug, info, warn};
use protocol::{
    features, pack_system_audio, pack_video_frame, pack_voice_into, parse_system_audio,
    parse_voice, split_sender, AdminError, AdminOutcome, AudioSample, Auth, ChannelDenyReason,
    ChannelInfo, ChannelUiDenyReason, ClientId, ClientInfo, ClientKeyProof, ClientMessage, ConvRef,
    DenyReason, HistoryMessage, InviteDenyReason, InviteInvalidReason, Lane, NeedInviteReason,
    PathSample, RefusedReason, RemovedKind, RestrictionKind, RoleId, ServerMessage, ShareScope,
    SharingSample, TelemetryEvent, TelemetrySample, UserId, VideoReassembler, ViewingSample,
    VOICE_FLAG_RED,
};
use transport::identity::{CLIENT_AUTH_EXPORTER_BYTES, CLIENT_AUTH_EXPORTER_LABEL};
use transport::{
    Budget, ClientKey, DisconnectReason, Driver, Event, Fingerprint, LinkStats, Observation,
    PeerId, Trust, UdpIo, UploadId, VideoItem, OWN_TRACK,
};

use crate::inbound_wake::InboundWake;
use crate::screen::{ScreenControl, ScreenTx};
use crate::upload_turns::{QueuedBlob, UploadTurns};
use crate::voice::VoiceControl;
use crate::WakeFn;

// The voice encoder keeps its packets within what the relay accepts:
// the two crates must agree on the size (review 2026-10, P2-7).
const _: () = assert!(audio::MAX_VOICE_PAYLOAD == protocol::VOICE_MAX_FRAME_SIZE);

/// The loop's tick where nothing announces a datagram (the inbound
/// wake could not start) and the socket must be polled.
const BUSY_TICK: Duration = Duration::from_millis(1);

/// Passes of the network loop since the process started: each is one
/// wake of the thread. For the battery tests and diagnostics.
static LOOP_PASSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times the network thread has woken so far.
#[must_use]
pub fn loop_passes() -> u64 {
    LOOP_PASSES.load(std::sync::atomic::Ordering::Relaxed)
}

/// How many times the inbound watcher threads (`inbound_wake`) have
/// woken so far: the rest of a quiet session's wakes.
#[must_use]
pub fn watcher_wakes() -> u64 {
    crate::inbound_wake::wakes()
}

/// How often to sample link statistics for the UI and the screen
/// thread's bitrate ladder. The ladder's dwell time is sized against
/// this cadence (see `RATE_DWELL` in screen.rs).
const NETWORK_STATS_INTERVAL: Duration = Duration::from_secs(2);

/// How often a telemetry sample goes to the server (spec §9.1).
const TELEMETRY_INTERVAL: Duration = Duration::from_secs(10);

/// …and how often at least when nothing is going on: no share, nothing
/// watched, next to no traffic. Every 10 s from a hidden app in the
/// lobby said the same thing six times a minute (review 2026-10, P3-40).
const QUIET_TELEMETRY_INTERVAL: Duration = Duration::from_mins(1);

/// Traffic either way under this, in kbit/s, is a link at rest: QUIC's
/// keep-alives and acks, the link stats.
const QUIET_KBPS: f32 = 2.0;

/// Log link samples at or above this transport-level loss so a bad
/// stretch is visible in the log file, not just the overlay. Sampled
/// every [`NETWORK_STATS_INTERVAL`], so a sustained bad link costs one
/// line per 2 s.
const LINK_LOG_LOSS_PCT: f64 = 5.0;
/// While the link carries video-scale traffic, log from this much lower
/// loss. A 1080p60 frame is ~16 chunks and one lost chunk loses the
/// frame, so 1–5% packet loss is a broken stream — and the 2026-08-29
/// incident sat exactly there, invisible under the 5% threshold. The
/// throughput gate keeps a quiet voice link's idle-loss artifacts from
/// filling the log.
const LINK_LOG_LOSS_PCT_STREAMING: f64 = 1.0;
const LINK_LOG_STREAMING_KBPS: f64 = 500.0;

/// A voice receiver report covers a window in which the sender was
/// actually talking only if the relay expected at least this many
/// packets (spec §6.1: "exercised"). Below that the loss figure is a
/// handful of DTX refreshes and says nothing.
const VOICE_REPORT_MIN_PACKETS: u32 = 15;

/// Ceiling applied to voice loss readings before they are fed to the
/// encoder. Its rate controller only needs to know "the link is bad";
/// the exact figure above 50 adds nothing.
const UPLINK_LOSS_CLAMP_PCT: f64 = 50.0;

/// The relay sends a receiver report every 2 s unconditionally. None
/// for this long means the control stream is stalled — the link is
/// bad, not quiet — and the audio ladder must not read the silence as
/// "all clear" (the 2026-09-03 05:07 log: ladder stepped *up* to 24 kbps
/// during a 90 % loss blackout because the reports had gone stale).
const REPORT_STALL: Duration = Duration::from_secs(6);
/// A streamed download with no part for this long has stalled.
const DOWNLOAD_STALL: Duration = Duration::from_mins(1);
/// A gap this long between voice packets ends a run of them: the
/// server's report interval, so every interval of a run held voice.
const VOICE_RUN_GAP: Duration = Duration::from_secs(2);

/// Longest a relayed image may sit half-assembled before it is
/// forgotten (its sender vanished or gave up mid-pace).
const IMAGE_PARTIAL_TTL: Duration = Duration::from_mins(2);

/// Relayed images from one sender reassembled at once
/// (`accept_image_chunk`).
const IMAGES_PER_SENDER: usize = 4;

/// Rows of admin listings held while their answers are still arriving
/// (`AdminRows`). A server sends at most a megabyte for one answer;
/// this is far past what that holds.
const MAX_HELD_ADMIN_ROWS: usize = 50_000;
/// Answers held open at once. The panel asks one thing at a time; pages
/// for answers whose result never comes (a request id this client did
/// not send) would otherwise stay for the whole session.
const MAX_OPEN_ADMIN_ANSWERS: usize = 8;

/// The pages of admin listings that arrived ahead of their
/// `AdminResult`, by request id (feature bit `ADMIN_PAGES`). The
/// result closes an answer: the app is handed one list, in the order
/// the server sent it, and never half of one.
#[derive(Default)]
struct AdminPages {
    held: HashMap<u32, protocol::AdminOutcome>,
}

impl AdminPages {
    /// One more page of the answer to `request_id`.
    fn hold(&mut self, request_id: u32, rows: protocol::AdminOutcome) {
        let held: usize = self.held.values().map(protocol::AdminOutcome::rows).sum();
        if held.saturating_add(rows.rows()) > MAX_HELD_ADMIN_ROWS {
            warn!("admin rows for request {request_id} dropped: {held} already held");
            return;
        }
        if !self.held.contains_key(&request_id)
            && self.held.len() >= MAX_OPEN_ADMIN_ANSWERS
            && let Some(oldest) = self.held.keys().min().copied()
        {
            warn!("admin rows for request {oldest} dropped: its result never came");
            self.held.remove(&oldest);
        }
        // `prepend` puts its argument in front: the new page takes
        // what is held and replaces it.
        let mut joined = rows;
        if let Some(earlier) = self.held.remove(&request_id)
            && !joined.prepend(earlier)
        {
            warn!("admin rows for request {request_id} changed kind; kept the newer");
        }
        self.held.insert(request_id, joined);
    }

    /// The result for `request_id` landed: put the held pages in front
    /// of its rows. A refusal drops them.
    fn close(
        &mut self,
        request_id: u32,
        result: &mut Result<protocol::AdminOutcome, protocol::AdminError>,
    ) {
        let Some(earlier) = self.held.remove(&request_id) else {
            return;
        };
        if let Ok(outcome) = result
            && !outcome.prepend(earlier)
        {
            warn!("admin rows for request {request_id} do not match its result");
        }
    }
}

/// One "send my log" upload per this interval, mirroring the server's
/// acceptance window.
pub const LOG_UPLOAD_MIN_INTERVAL: Duration = Duration::from_mins(10);

// ── Messages sent to the UI / App layer ─────────────────────────────────

/// Why a session ended for good. The UI maps each to a sentence a
/// person can act on; nothing here is meant to be displayed raw.
/// Not `Copy`: a 1.1 refusal (`Banned`) carries its reason text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DisconnectKind {
    /// The user clicked Disconnect.
    UserRequested,
    /// The server refused admission. The verdicts with their own
    /// prompt (`NeedInvite`, `InviteInvalid`, `NameInUse`) are reported
    /// as their own messages instead.
    Refused(RefusedReason),
    /// The server ended an admitted session on purpose (spec §4.1).
    Removed {
        kind: RemovedKind,
        reason: String,
        by: String,
    },
    /// This client is too old (or too new) for the server.
    Outdated,
    /// Could not even start: socket, TLS setup, bad address.
    LocalError,
    /// Anything else the transport reported and we did not classify.
    Other,
}

/// Why a session dropped in a way worth retrying automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossKind {
    /// Nothing from the server for the idle timeout.
    Timeout,
    /// The server no longer knew our session (it timed us out first,
    /// or restarted).
    Reset,
    /// The connection attempt itself did not get through: the
    /// handshake never completed, or the server closed it because our
    /// Hello never arrived — a link losing most of its packets.
    Unreachable,
    /// The server closed us on purpose because it is restarting (a
    /// deploy). It will be back in seconds.
    ServerRestart,
    /// The server, or its waiting room, was full: tried again later,
    /// with a longer wait (review 2026-10, P2-16).
    Full,
}

/// The close reason the server sends when it is shutting down for a
/// restart.
const SERVER_RESTART_REASON: &str = protocol::SERVER_RESTART_REASON;

/// The first bytes of an id, for log lines.
fn hex_short(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().take(8).fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// What the session produces for the other worker threads, not for the
/// app: media to play and the link feedback the encoders steer by. They
/// were variants of [`NetworkMessage`], which the app then had to name
/// in an arm that never ran (review P2-53).
enum Hot {
    VoiceData {
        client_id: ClientId,
        seq: u32,
        timestamp: u32,
        data: Vec<u8>,
        /// `data` is a redundant audio bundle (`VOICE_FLAG_RED`), not a
        /// bare Opus packet.
        red: bool,
    },
    /// The relay's account of our voice over the last two seconds
    /// (routed to the voice thread, not app): the only loss figure the
    /// audio ladder acts on (spec §6.1).
    VoiceReceiverReport {
        /// Percent of expected packets that never arrived, clamped.
        loss_pct: u32,
        rtt_ms: u32,
        /// The window held enough packets to mean something.
        exercised: bool,
    },
    /// Our own video uplink as the transport measures it (routed to the
    /// screen thread, not app): the share of groups we had to abandon,
    /// which is what the bitrate ladder steps on.
    UplinkVideo {
        /// Groups reset over groups started in the window, percent.
        behind_pct: f32,
        rtt_ms: f32,
        kbps_up: f32,
        /// The counts behind `behind_pct`, and the transport's packet
        /// loss over the same window (the sharer's summary line).
        groups_started: u32,
        groups_reset: u32,
        path_loss_pct: f32,
    },
    /// An inbound video frame (routed to screen thread, not app).
    VideoFrame {
        client_id: u64,
        seq: u32,
        is_keyframe: bool,
        width: u32,
        height: u32,
        /// Sender capture time, ms on the sender's clock (wraps).
        timestamp_ms: u32,
        data: Vec<u8>,
    },
    /// An inbound system audio packet (to its stream decoder, or the
    /// screen thread to start one; not the app).
    SystemAudioData {
        client_id: u64,
        seq: u32,
        data: Vec<u8>,
    },
    /// A viewer of our screen share requested a fresh keyframe
    /// (routed to screen thread, not app).
    KeyframeRequested { viewer_id: ClientId },
    /// Aggregated viewer health for the stream we are sharing
    /// (routed to screen thread, not app — shown in the sharer's stats).
    StreamHealth {
        worst_loss: f32,
        worst_rtt_ms: f32,
        viewers: u16,
    },
}

/// One thing a pass of the session produced, in the order it happened.
enum Routed {
    App(NetworkMessage),
    Hot(Hot),
}

impl From<NetworkMessage> for Routed {
    fn from(msg: NetworkMessage) -> Self {
        Routed::App(msg)
    }
}

impl From<Hot> for Routed {
    fn from(hot: Hot) -> Self {
        Routed::Hot(hot)
    }
}

/// What the session has produced since the last poll.
#[derive(Default)]
struct Outbox(Vec<Routed>);

impl Outbox {
    fn push(&mut self, item: impl Into<Routed>) {
        self.0.push(item.into());
    }

    /// The messages for the app among them.
    fn for_app(&self) -> impl Iterator<Item = &NetworkMessage> {
        self.0.iter().filter_map(|item| match item {
            Routed::App(msg) => Some(msg),
            Routed::Hot(_) => None,
        })
    }
}

#[derive(Debug, Clone)]
pub enum NetworkMessage {
    /// Progress of one of our uploads, 0–100, named so the UI moves the
    /// ring on that upload's own card (review P1-17). 100 means the
    /// transport has taken every byte.
    UploadProgress {
        upload: UploadKey,
        pct: u8,
    },
    /// Admitted by the server (`Welcome` received).
    /// Admitted. `lobby`: the server runs the default channel as a
    /// lobby (spec §12, 1.1.5) — hide it and render "joined <room>".
    Connected {
        lobby: bool,
        /// The server takes blocks, reports and account deletion
        /// (1.2, `features::SAFETY`): the UI offers them only then.
        safety: bool,
        /// The server relays cameras (1.5, `features::CAMERA`).
        cameras: bool,
        /// The general chat's last messages follow `Init` as one
        /// `History` page (1.1, `features::HISTORY`): the UI waits for
        /// them before it shows the chat.
        history: bool,
    },
    /// The server presented `fingerprint`. `first_use` when we had no
    /// pin for this server (trust on first use): the app stores it on
    /// the server entry. Also sent after a signed key rotation, with
    /// the new fingerprint, so the pin follows.
    ServerIdentity {
        fingerprint: String,
        first_use: bool,
    },
    /// The server's key differs from the one we pinned, and no signed
    /// successor proof vouched for it. Nothing was sent to it. The app
    /// asks the user; connecting again with `fingerprint = observed`
    /// accepts the new key.
    IdentityChanged {
        expected: String,
        observed: String,
    },
    /// The session ended and will not come back on its own. `kind` is
    /// what the UI shows (a short localized sentence per kind);
    /// `detail` is the transport's own wording, for the log and the
    /// system chat line only — never the toast.
    Disconnected {
        kind: DisconnectKind,
        detail: String,
    },
    /// An established session (or an attempt) died for network
    /// reasons. Nothing about the credentials changed: the app should
    /// reconnect with the same parameters after a short backoff rather
    /// than send the user back to the connect screen. Same split:
    /// `kind` for the UI, `detail` for the log.
    ConnectionLost {
        kind: LossKind,
        detail: String,
    },
    /// This device's key is unknown to the server (or was unlinked):
    /// the UI shows the invite-code field. `KeyRetired` needs an admin
    /// to re-link the key; a code will not help.
    NeedInvite {
        why: NeedInviteReason,
    },
    /// The code we sent did not admit: the UI says which and keeps the
    /// field.
    InviteInvalid {
        why: InviteInvalidReason,
    },
    /// Someone online already has that nickname (or a member holds it
    /// and we are a guest): pick another.
    NameInUse,
    /// Who we are on this server, right after `Welcome` (spec §10).
    Session {
        user_id: UserId,
        /// Bitset from `protocol::permissions`.
        permissions: u64,
        /// `false`: the server forgets roles, bans and invites when it
        /// restarts; the UI shows a standing notice.
        persistent: bool,
    },
    /// Answer to `ClientMessage::CreateInvite`.
    InviteCreated {
        code: String,
        grants_role: RoleId,
        /// Milliseconds since the Unix epoch; `None` = never.
        expires_at: Option<u64>,
        max_uses: Option<u32>,
    },
    InviteDenied {
        reason: InviteDenyReason,
    },
    /// Who a session is, for the roster (spec §8): after each
    /// `UserJoined` and once per user after `Init`.
    UserDetails {
        client_id: ClientId,
        user_id: UserId,
        roles: Vec<RoleId>,
        level: u16,
    },
    /// A restriction now applies to us (spec §4.2).
    Restricted {
        kind: RestrictionKind,
        until: Option<u64>,
        reason: String,
    },
    /// A restriction on us ended.
    RestrictionLifted {
        kind: RestrictionKind,
    },
    /// The answer to `NetworkControl::Admin`.
    AdminResult {
        request_id: u32,
        result: Result<AdminOutcome, AdminError>,
    },
    /// A page of stored messages, oldest first (spec §6).
    History {
        conv: ConvRef,
        messages: Vec<HistoryMessage>,
        more: bool,
    },
    HistoryUnavailable {
        conv: ConvRef,
        retry_secs: u16,
    },
    MessageEdited {
        msg_id: u64,
        text: String,
    },
    MessageDeleted {
        msg_id: u64,
    },
    ChatRateLimited {
        retry_ms: u32,
    },
    /// Our xp crossed a level (spec §9.1).
    ProgressUpdate {
        xp: u64,
        level: u16,
    },
    /// Where a session's user stands (spec §9.1), for the card's bar.
    UserProgress {
        client_id: u64,
        xp: u64,
        level: u16,
    },
    /// The server's role table (spec §4), custom roles included.
    RoleList {
        roles: Vec<protocol::RoleInfo>,
    },
    /// An audit line as it happens (spec §8), for the admin channel.
    AuditLine {
        entry: protocol::AuditEntry,
    },
    /// A file in a conversation (spec §7): a card, from `username`.
    FileMessage {
        conv: protocol::ConvRef,
        from: UserId,
        username: String,
        id: u64,
        ts: u64,
        client_id: u64,
        attachment: protocol::Attachment,
    },
    /// A blob fetch is `pct` of the way in (a Save's download).
    BlobProgress {
        blob_id: protocol::BlobId,
        pct: u8,
    },
    /// A blob fetch cannot complete: too large for the reassembler,
    /// or the bytes did not match their hash.
    BlobFailed {
        blob_id: protocol::BlobId,
    },
    /// The cards of a history page, by message id.
    HistoryAttachments {
        conv: protocol::ConvRef,
        items: Vec<(u64, protocol::Attachment)>,
    },
    /// Per-channel facts `ChannelInfo` cannot carry (spec §5).
    ChannelDetails {
        channel_id: u16,
        stable_id: u64,
        owner: Option<UserId>,
        min_role: Option<RoleId>,
        permanent: bool,
        afk_after_min: Option<u16>,
        is_afk: bool,
    },
    ChannelDenied {
        reason: ChannelUiDenyReason,
    },
    /// The server moved us to the AFK channel.
    MovedIdle {
        after_min: u16,
    },
    InitClient {
        users: HashMap<ClientId, String>,
        client_id: u64,
        server_name: String,
        greeting: String,
        /// Voice channels this server defines, in id order.
        channels: Vec<ChannelInfo>,
        /// Which channel every connected user (including us) is in.
        memberships: HashMap<ClientId, u16>,
    },
    UserJoined {
        client_id: ClientId,
        username: String,
        channel_id: u16,
    },
    /// A user (possibly us — the echo is authoritative) moved channel.
    UserMovedChannel {
        client_id: ClientId,
        channel_id: u16,
    },
    /// The server refused our channel join.
    ChannelJoinDenied {
        channel_id: u16,
        reason: ChannelDenyReason,
    },
    /// The server hot-reloaded its channel list. Ids are renumbered, so
    /// this carries the full new list plus authoritative memberships.
    ChannelListUpdated {
        channels: Vec<ChannelInfo>,
        memberships: HashMap<ClientId, u16>,
    },
    UserLeft {
        client_id: ClientId,
        username: String,
    },
    /// A general-chat message. `id` is the server's message id — the
    /// handle for edit/delete and for matching `MessageEdited` /
    /// `MessageDeleted` to a row; `ts` is the server wall clock in
    /// milliseconds since the Unix epoch.
    TextMessage {
        client_id: ClientId,
        id: u64,
        ts: u64,
        username: String,
        text: String,
        /// The author's account, when the server says (1.2's
        /// `ChatFrom`): someone in the lobby has no `UserDetails`.
        author: Option<UserId>,
    },
    /// A chat image from a user (encoded PNG/JPEG/GIF bytes, ≤
    /// `protocol::MAX_CHAT_IMAGE_BYTES`, content hash verified). Same
    /// `id` / `ts` stamping as a text message.
    ImageMessage {
        client_id: ClientId,
        id: u64,
        ts: u64,
        username: String,
        data: Vec<u8>,
    },
    UserSpeaking {
        client_id: ClientId,
        is_speaking: bool,
    },
    /// Another user changed their mute/deafen state.
    UserAudioState {
        client_id: ClientId,
        muted: bool,
        deafened: bool,
    },
    /// Periodic link statistics for the UI. `loss_pct` is the
    /// transport's own accounting and informational only — the media
    /// paths get their loss from receiver reports and group resets.
    NetworkStats {
        rtt_ms: f64,
        /// Transport-level packet loss, 0.0–100.0 (percent).
        loss_pct: f64,
        /// Outbound throughput in kbit/s.
        kbps_up: f64,
        /// Inbound throughput in kbit/s.
        kbps_down: f64,
    },

    // ── Screen share events ─────────────────────────────────────────
    /// A remote user started sharing their screen.
    ScreenShareStarted {
        client_id: ClientId,
        width: u32,
        height: u32,
        scope: ShareScope,
    },
    /// A remote user stopped sharing their screen.
    ScreenShareStopped {
        client_id: ClientId,
    },
    /// The server refused our screen share request (limits/validation).
    ShareDenied {
        reason: DenyReason,
    },
    /// The server refused our subscribe request (limits/not sharing).
    SubscribeDenied {
        target_id: ClientId,
        reason: DenyReason,
    },

    // ── 1.1.2: profiles and blobs (spec §7, §7.1) ────────────────────
    /// A session's look, with the roster (after its `UserDetails`).
    UserProfile {
        client_id: ClientId,
        profile: protocol::Profile,
    },
    /// A profile changed (ours included, as the server's echo).
    ProfileUpdated {
        user_id: UserId,
        profile: protocol::Profile,
    },
    ProfileDenied {
        reason: protocol::ProfileDenyReason,
    },
    UserRenamed {
        client_id: ClientId,
        name: String,
    },
    RenameDenied {
        reason: protocol::RenameDenyReason,
    },
    /// The server has the announced bytes already, or took them:
    /// either way the hash is usable now.
    UploadDone {
        upload_id: u32,
        blob_id: protocol::BlobId,
    },
    UploadRejected {
        upload_id: u32,
        reason: protocol::UploadRejectReason,
    },
    /// A fetched blob, whole and hash-verified.
    Blob {
        blob_id: protocol::BlobId,
        data: Vec<u8>,
    },

    // ── 1.5: the channel timer, recordings, large files, cameras ─────
    /// A channel's timer: running for `running_ms` as of now, or empty.
    ChannelClock {
        channel_id: u16,
        running_ms: Option<u64>,
    },
    RecordingStarted {
        channel_id: u16,
        rec_id: u64,
        elapsed_ms: u64,
        by_name: String,
    },
    RecordingStopped {
        channel_id: u16,
        rec_id: u64,
        duration_ms: u64,
        reason: protocol::recording::RecordingStopReason,
        by_name: Option<String>,
    },
    RecordingDenied {
        channel_id: u16,
        reason: protocol::recording::RecordingDenyReason,
    },
    /// A recording we were in, from Server.
    RecordingReady {
        item: protocol::recording::RecordingItem,
    },
    /// Our recordings, newest first.
    Recordings {
        items: Vec<protocol::recording::RecordingItem>,
        more: bool,
    },
    /// A recording's transcript files (1.7.0).
    RecordingTranscript {
        rec_id: u64,
        files: Vec<protocol::recording::TranscriptFile>,
    },
    /// A streamed download moved (`DownloadBlob`), 0–100.
    DownloadProgress {
        blob_id: protocol::BlobId,
        pct: u8,
    },
    /// Every byte is on disk at `path` and it is the file asked for.
    DownloadDone {
        blob_id: protocol::BlobId,
        path: std::path::PathBuf,
    },
    /// The download failed: missing on the server, a write error, or
    /// bytes that do not hash to the file.
    DownloadFailed {
        blob_id: protocol::BlobId,
    },
    CameraStarted {
        client_id: ClientId,
        width: u16,
        height: u16,
    },
    CameraStopped {
        client_id: ClientId,
    },
    CameraDenied {
        target_id: Option<ClientId>,
        reason: protocol::DenyReason,
    },
    /// A viewer of our camera asked for a keyframe.
    CameraKeyframeRequested,
    /// How our camera's viewers are doing, once a second while it is on.
    CameraHealth {
        worst_loss: f32,
        viewers: u16,
    },
    BlobMissing {
        blob_id: protocol::BlobId,
    },

    // ── 1.1.1: direct messages (spec §6) ─────────────────────────────
    /// A live DM; `username` is the sender's session name.
    Direct {
        from: UserId,
        username: String,
        id: u64,
        ts: u64,
        text: String,
    },
    /// Our DM `client_ref` has its id.
    MessageAck {
        client_ref: u32,
        msg_id: u64,
    },
    MessageFailed {
        client_ref: u32,
        reason: protocol::DmFailReason,
    },
    /// Our DM conversations with unread counts (after the general
    /// replay on join).
    Conversations {
        dms: Vec<protocol::DmSummary>,
    },
    /// The newest line of each, for the Messages inbox (1.5).
    ConversationPreviews {
        previews: Vec<protocol::DmPreview>,
    },

    // ── 1.2: blocks, reports, deleting one's account ─────────────────
    /// Everyone we block, whole (on join and after every change, from
    /// any of our devices).
    Blocks {
        users: Vec<protocol::BlockedUser>,
    },
    /// The answer to `NetworkControl::Report`.
    ReportAck {
        result: Result<(), protocol::ReportRefusal>,
    },
    /// Our account is gone; the session ends right after.
    AccountDeleted,
    AccountDeleteRefused {
        reason: protocol::DeleteRefusal,
    },
    /// Who wrote what is about to arrive, for authors with no roster
    /// row: someone in the lobby (their session's name is learned here
    /// too, so the post that follows carries it), or the people behind
    /// a history page or the DM list.
    Authors {
        authors: Vec<protocol::AuthorInfo>,
    },
}

/// The name a post gets when its session was never named to us: what
/// a late introduction (`Authors`) replaces.
#[must_use]
pub fn fallback_username(client_id: ClientId) -> String {
    format!("User{client_id:x}")
}

// ════════════════════════════════════════════════════════════════════════
//  NetworkClient — session state
// ════════════════════════════════════════════════════════════════════════

/// A relayed chat image or a fetched file, coming in as paced chunks on
/// one stream — in order, so they are appended to one buffer and hashed
/// as they come. Each chunk used to be kept apart and the whole joined
/// and hashed at the end: a 50 MB file was held twice at that moment.
/// One type for both; images and files each had a copy of this (review
/// P3-14).
struct Reassembly {
    count: u32,
    /// The chunk that comes next.
    next: u32,
    bytes: Vec<u8>,
    hasher: transport::sha256::Hasher,
    /// What the whole must hash to.
    hash: [u8; 32],
    /// The percent last reported (blob fetches only).
    last_pct: u8,
    /// When the last chunk came, for the idle window.
    last_chunk: Instant,
}

/// Relayed images being put back together, by sender and content hash.
/// Every sender numbers its images 0 (`send_image`): keyed by that, a
/// second image's first chunk landed on the first one's entry, the
/// hash differed, and both were lost (review 2026-10, P2-51). At most
/// [`IMAGES_PER_SENDER`] at once from one sender: a new one pushes out
/// the one that has gone longest without a chunk.
#[derive(Default)]
struct RelayedImages(HashMap<(u64, [u8; 32]), Reassembly>);

impl RelayedImages {
    /// Fold one chunk in: `Ok(Some(bytes))` when its image is whole and
    /// its hash checks out, `Err` when the image is dead.
    fn accept(
        &mut self,
        now: Instant,
        client_id: u64,
        index: u32,
        count: u32,
        hash: [u8; 32],
        data: &[u8],
    ) -> Result<Option<Vec<u8>>, &'static str> {
        if count == 0 || count > protocol::MAX_IMAGE_CHUNKS || index >= count {
            return Ok(None);
        }
        let key = (client_id, hash);
        // Only a first chunk starts one: the rest of a transfer that
        // was dropped must not begin it again from the middle.
        if index == 0 && !self.0.contains_key(&key) {
            let mut theirs: Vec<((u64, [u8; 32]), Instant)> = self
                .0
                .iter()
                .filter(|((sender, _), _)| *sender == client_id)
                .map(|(k, image)| (*k, image.last_chunk))
                .collect();
            if theirs.len() >= IMAGES_PER_SENDER {
                theirs.sort_by_key(|(_, last)| *last);
                for (old, _) in &theirs[..=theirs.len() - IMAGES_PER_SENDER] {
                    self.0.remove(old);
                }
            }
            let expect = protocol::IMAGE_CHUNK_BYTES * count as usize;
            self.0.insert(
                key,
                Reassembly::new(count, hash, now, expect.min(protocol::MAX_CHAT_IMAGE_BYTES)),
            );
        }
        let Some(entry) = self.0.get_mut(&key) else {
            return Ok(None);
        };
        match entry.push(index, count, data, protocol::MAX_CHAT_IMAGE_BYTES, now) {
            Folded::More => Ok(None),
            Folded::Whole(image) => {
                self.0.remove(&key);
                Ok(Some(image))
            }
            Folded::Broken(why) => {
                self.0.remove(&key);
                Err(why)
            }
        }
    }

    /// Forget images whose chunks stopped coming, counted from the last
    /// chunk: a big one on a slow link was cut off mid-way at two
    /// minutes from its first (review 2026-10, P2-51).
    fn prune(&mut self, now: Instant) {
        self.0
            .retain(|_, image| now.duration_since(image.last_chunk) < IMAGE_PARTIAL_TTL);
    }
}

/// What a chunk did to its [`Reassembly`].
enum Folded {
    /// Taken; more to come.
    More,
    /// The last one, and the hash checks out: the bytes.
    Whole(Vec<u8>),
    /// Out of turn, over the size cap, or the whole fails its hash:
    /// the transfer is dead.
    Broken(&'static str),
}

impl Reassembly {
    /// `expect`: about how many bytes the whole will be (chunks times
    /// their size, capped): allocated once, so the whole is not grown by
    /// doubling to up to twice its size (review 2026-10, P2-42).
    fn new(count: u32, hash: [u8; 32], now: Instant, expect: usize) -> Self {
        Self {
            count,
            next: 0,
            bytes: Vec::with_capacity(expect),
            hasher: transport::sha256::Hasher::new(),
            hash,
            last_pct: 0,
            last_chunk: now,
        }
    }

    /// Take chunk `index` of `count`; the whole may be `cap` bytes.
    fn push(&mut self, index: u32, count: u32, data: &[u8], cap: usize, now: Instant) -> Folded {
        if count != self.count || index > self.next {
            return Folded::Broken("a chunk out of turn");
        }
        if index < self.next {
            // Had already: the same file asked for twice comes down two
            // streams, and both are the same bytes.
            return Folded::More;
        }
        if self.bytes.len() + data.len() > cap {
            return Folded::Broken("larger than allowed");
        }
        self.hasher.update(data);
        self.bytes.extend_from_slice(data);
        self.next += 1;
        self.last_chunk = now;
        if self.next < self.count {
            return Folded::More;
        }
        let digest = std::mem::take(&mut self.hasher).finish();
        if digest == self.hash {
            Folded::Whole(std::mem::take(&mut self.bytes))
        } else {
            Folded::Broken("its content does not match its hash")
        }
    }

    /// How far along, in percent.
    fn pct(&self) -> u8 {
        (u64::from(self.next) * 100 / u64::from(self.count.max(1))) as u8
    }
}

/// An announced blob upload waiting for the server's `UploadAccept`.
struct PendingBlob {
    blob_id: [u8; 32],
    data: Vec<u8>,
}

/// What an upload worker hands back to the network thread (`announce_blob`,
/// `continue_blob_upload`): the file hashed, then its frames built — the
/// two passes over a whole file that held this thread before (review
/// 2026-10, P2-39). Internal to the network thread.
#[derive(Debug)]
pub enum BlobPrep {
    #[doc(hidden)]
    Hashed {
        upload_id: u32,
        name: String,
        mime: String,
        blob_id: [u8; 32],
        data: Vec<u8>,
    },
    #[doc(hidden)]
    Framed {
        upload_id: u32,
        /// `None`: nothing to send (empty, or too many chunks).
        frames: Option<Vec<protocol::Bytes>>,
    },
}

impl BlobPrep {
    fn hash(blob: QueuedBlob) -> Self {
        let QueuedBlob {
            upload_id,
            name,
            mime,
            data,
        } = blob;
        Self::Hashed {
            upload_id,
            name,
            mime,
            blob_id: transport::sha256::digest(&data),
            data,
        }
    }

    fn frame(upload_id: u32, data: &[u8]) -> Self {
        let frames = chunk_upload(data, upload_id, |upload_id, index, count, chunk| {
            ClientMessage::UploadChunk {
                upload_id,
                index,
                count,
                data: chunk,
            }
        });
        Self::Framed { upload_id, frames }
    }

    fn upload_id(&self) -> u32 {
        match self {
            Self::Hashed { upload_id, .. } | Self::Framed { upload_id, .. } => *upload_id,
        }
    }
}

/// An upload as the UI asked for it: the chat image (one at a time, as
/// the wire carries it), or a blob by the upload id the UI gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UploadKey {
    /// A chat image, by the UI's token for it (`SendImage`).
    Image(u64),
    Blob(u32),
}

/// What we say once the transport is up.
struct PendingHello {
    username: String,
    /// Presented on a first visit (spec §3.1); a known key ignores it.
    invite_code: Option<String>,
    /// The device key: the login (spec §3).
    client_key: Arc<ClientKey>,
}

/// Where the session is.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Phase {
    /// QUIC handshake in progress.
    Connecting,
    /// Transport up, `Hello` sent, waiting for the verdict.
    AwaitingWelcome,
    /// Admitted; the application protocol is live.
    Admitted,
    /// Over — the reason has been reported to the app.
    Closed,
}

/// Latest numbers the other threads handed us for the telemetry
/// sample; `None`/empty until they do.
#[derive(Default)]
struct TelemetryInputs {
    audio: Option<AudioSample>,
    sharing: Option<SharingSample>,
    viewing: Vec<ViewingSample>,
}

#[allow(clippy::struct_excessive_bools)] // independent session flags
pub(crate) struct NetworkClient {
    driver: Driver,
    udp: UdpIo,
    /// The server, as the driver names it.
    server: PeerId,
    phase: Phase,
    hello: Option<PendingHello>,
    /// The identity the server presented (once the handshake verified
    /// it).
    identity: Option<Observation>,
    client_info: ClientInfo,
    usernames: HashMap<ClientId, String>,
    message_queue: Outbox,
    reassembler: VideoReassembler,
    // Speaking status dedupe (only send on change)
    last_speaking_sent: bool,
    /// The chat image on the Media lane — the UI's token for it, and
    /// the stream as the transport tracks it — until the transport
    /// retires it: what `CancelImage` resets. Its own slot, so a blob
    /// upload never hides it (review P1-17).
    image_upload: Option<(u64, UploadId)>,
    /// Our images waiting for the one before them: they go one at a
    /// time, so a receiver never reassembles two of ours interleaved,
    /// and a second send no longer takes the first one's slot and card
    /// (review 2026-10, P3-2 and P2-51).
    image_queue: std::collections::VecDeque<(u64, Vec<u8>)>,
    /// Blob uploads on the Media lane, by our upload id, until the
    /// transport retires them: `CancelUpload` resets that stream and
    /// no other.
    blob_uploads: HashMap<u32, UploadId>,
    /// The percent last reported to the UI for each upload in flight:
    /// every one reports its own, under its key.
    upload_pct: HashMap<UploadKey, u8>,
    /// Reassembly of relayed images.
    incoming_images: RelayedImages,
    /// Blobs being fetched, keyed by hash (spec §7).
    incoming_blobs: HashMap<[u8; 32], Reassembly>,
    /// Streamed downloads being written (1.5).
    downloads: crate::downloads::Downloads,
    /// The stream each of those arrives on, to stop it if the user
    /// cancels (`Driver::stop_media`, review 2026-10 P3-44).
    blob_streams: HashMap<[u8; 32], transport::MediaStream>,
    /// The blob announced and waiting for the server's `UploadAccept`,
    /// by upload id.
    pending_blobs: HashMap<u32, PendingBlob>,
    /// Uploads with a worker out hashing or framing them
    /// ([`BlobPrep`]); a result for one no longer here is dropped.
    preparing: HashSet<u32>,
    /// Where those workers post their results: this thread's own
    /// control channel. `None` before the loop hands it over.
    self_tx: Option<Sender<NetworkControl>>,
    /// Which blob is with the server, and those waiting for it to be
    /// over: the server holds one announcement a session, so two files
    /// dropped together go one after the other (`upload_turns`).
    blob_turns: UploadTurns,
    /// Blobs whose fetch was cancelled: chunks still arriving are
    /// dropped until the blob is asked for again.
    ignored_blobs: HashSet<[u8; 32]>,
    /// Rows of an admin listing that arrived ahead of its
    /// `AdminResult` (`AdminRows`), by request id.
    admin_rows: AdminPages,
    last_stats_check: Instant,
    /// Transport counters at the last stats sample.
    stats_baseline: Option<LinkStats>,
    /// Transport counters at the last telemetry sample (its own
    /// baseline: the 2 s sampler advances `stats_baseline`, so sharing
    /// it under-reported the 10 s throughput ~5×).
    telemetry_baseline: Option<LinkStats>,
    /// Telemetry negotiated with the server.
    telemetry_enabled: bool,
    /// The server takes the 1.5 telemetry events (`features::CAMERA`).
    camera_events: bool,
    last_telemetry: Instant,
    /// When a telemetry sample last went out (`QUIET_TELEMETRY_INTERVAL`).
    last_telemetry_sent: Option<Instant>,
    telemetry: TelemetryInputs,
    last_log_upload: Option<Instant>,
    /// Frames dropped because no video group was open (delta frames
    /// before the first keyframe, or after a reset). Logged once per
    /// episode.
    video_no_group: bool,
    /// The same for our camera's track (1.5).
    camera_no_group: bool,
    /// Keyframe requests we sent per sharer (viewing telemetry).
    keyframe_requests_sent: HashMap<ClientId, u64>,
    /// `DatagramsBlocked` reports (telemetry).
    datagrams_blocked: u64,
    /// The last receive pass stopped with datagrams still queued; the
    /// loop must come straight back rather than sleep.
    backlog: bool,
    /// When the last voice receiver report arrived (admission counts as
    /// the first), for the stall detector.
    last_report: Instant,
    /// The server sends no report for an interval without our voice
    /// (`features::QUIET_REPORTS`): silence from it then means nothing.
    quiet_reports: bool,
    /// When voice last left, and when the run of it began: reports are
    /// only missed while we have been sending for a while.
    voice_sent: Option<Instant>,
    /// When our share or camera last sent a frame: the 2 s sample
    /// measures the uplink for it.
    video_sent: Option<Instant>,
    /// Receive errors in a row, logged once (P3-13).
    recv_errors: u64,
    /// Where each voice packet is packed (`send_voice_frame`).
    voice_buf: Vec<u8>,
    voice_since: Option<Instant>,
    /// A stall has been reported; cleared when reports resume.
    reports_stalled: bool,
    /// Rings the loop when a datagram arrives, so it can sleep between
    /// them (`inbound_wake`); `None` = poll the socket every tick.
    inbound: Option<InboundWake>,
}

impl NetworkClient {
    /// Bind a socket and start the QUIC handshake. Nothing blocks; the
    /// outcome arrives through [`Self::poll_messages`].
    ///
    /// # Errors
    /// Socket or TLS setup failure, preformatted for the error toast.
    pub fn connect(
        server_addr: SocketAddr,
        username: &str,
        invite_code: Option<&str>,
        fingerprint: Option<Fingerprint>,
        client_key: Arc<ClientKey>,
        portable: bool,
    ) -> Result<Self, String> {
        forget_hidden_streams();
        let budget = Budget::client();
        let bind: SocketAddr = if server_addr.is_ipv4() {
            "0.0.0.0:0".parse().expect("literal")
        } else {
            "[::]:0".parse().expect("literal")
        };
        let mut udp = UdpIo::bind(bind, budget.socket_buffer_bytes)
            .map_err(|e| format!("Failed to bind socket: {e}"))?;
        if budget.mark_voice {
            udp.mark_voice(server_addr);
        }
        let mut driver = Driver::new_client(fingerprint, budget)
            .map_err(|e| format!("Failed to set up the transport: {e}"))?;
        driver.set_max_gso_segments(udp.max_gso_segments());
        let inbound = InboundWake::start(&udp);
        let now = Instant::now();
        let server = driver
            .connect(now, server_addr)
            .map_err(|e| format!("Failed to connect: {e}"))?;
        info!(
            "Connecting to {server_addr} ({})",
            fingerprint.map_or_else(
                || "no pin — trust on first use".to_string(),
                |fp| format!("pinned {fp}")
            )
        );

        Ok(NetworkClient {
            driver,
            udp,
            server,
            phase: Phase::Connecting,
            hello: Some(PendingHello {
                username: username.to_string(),
                invite_code: invite_code.map(str::to_string),
                client_key,
            }),
            identity: None,
            client_info: ClientInfo {
                version: protocol::CLIENT_VERSION.to_string(),
                os: std::env::consts::OS.to_string(),
                arch: std::env::consts::ARCH.to_string(),
                portable,
            },
            usernames: HashMap::new(),
            message_queue: Outbox::default(),
            reassembler: VideoReassembler::new(),
            last_speaking_sent: false,
            image_upload: None,
            image_queue: std::collections::VecDeque::new(),
            blob_uploads: HashMap::new(),
            upload_pct: HashMap::new(),
            incoming_images: RelayedImages::default(),
            incoming_blobs: HashMap::new(),
            downloads: crate::downloads::Downloads::default(),
            blob_streams: HashMap::new(),
            pending_blobs: HashMap::new(),
            preparing: HashSet::new(),
            self_tx: None,
            blob_turns: UploadTurns::default(),
            ignored_blobs: HashSet::new(),
            admin_rows: AdminPages::default(),
            last_stats_check: now,
            stats_baseline: None,
            telemetry_baseline: None,
            telemetry_enabled: false,
            camera_events: false,
            last_telemetry: now,
            last_telemetry_sent: None,
            telemetry: TelemetryInputs::default(),
            last_log_upload: None,
            video_no_group: false,
            camera_no_group: false,
            keyframe_requests_sent: HashMap::new(),
            datagrams_blocked: 0,
            backlog: false,
            last_report: now,
            quiet_reports: false,
            voice_sent: None,
            video_sent: None,
            recv_errors: 0,
            voice_buf: Vec::with_capacity(protocol::VOICE_MTU_BUDGET),
            voice_since: None,
            reports_stalled: false,
            inbound,
        })
    }

    // ── Tick ────────────────────────────────────────────────────────

    /// Receive, process, send. Cheap when nothing happened.
    pub fn update(&mut self) {
        if self.phase == Phase::Closed {
            return;
        }
        let now = Instant::now();
        // The socket can give up on GSO at any send (review P1-14).
        self.driver
            .set_max_gso_segments(self.udp.max_gso_segments());
        match self.udp.recv_batch(|d| self.driver.handle_datagram(now, d)) {
            Ok(outcome) => {
                self.backlog = !outcome.drained;
                if self.recv_errors > 1 {
                    warn!("UDP receive works again after {} errors", self.recv_errors);
                }
                self.recv_errors = 0;
                if outcome.drained
                    && let Some(w) = self.inbound.as_mut()
                {
                    w.drained();
                }
            }
            Err(e) => {
                // The first of a run is said; the rest are counted and
                // said when receiving works again (P3-13): a warning per
                // loop pass filled the log.
                if self.recv_errors == 0 {
                    warn!("UDP receive error: {e}");
                }
                self.recv_errors += 1;
                self.backlog = false;
                if let Some(w) = self.inbound.as_mut() {
                    w.drained();
                }
            }
        }
        self.driver.handle_timeouts(now);

        self.process_events(now);
        if self.phase != Phase::Closed {
            self.process_control_messages(now);
            self.process_voice_messages();
            self.process_video_messages(now);
            self.process_system_audio_messages();
            self.report_upload_progress();
            self.sample_link_stats(now);
            self.maybe_send_telemetry(now);
        }

        self.flush();
    }

    /// Whether the 2 s sample has a reader, so the thread wakes for it:
    /// the UI on screen, our voice (a stalled report holds its ladder
    /// down), our video (its uplink line), or a transfer to watch for a
    /// stall. Hidden and idle, the thread woke every 2 s for a sample
    /// nobody took (P2-50).
    fn stats_wanted(&self, now: Instant) -> bool {
        let recent =
            |at: Option<Instant>| at.is_some_and(|at| now.duration_since(at) < VOICE_RUN_GAP);
        UI_VISIBLE.load(Ordering::Relaxed)
            || recent(self.voice_sent)
            || recent(self.video_sent)
            || !self.incoming_blobs.is_empty()
            || !self.incoming_images.0.is_empty()
            || !self.downloads.running.is_empty()
    }

    /// Push everything the driver produced onto the wire.
    fn flush(&mut self) {
        while let Some(t) = self.driver.poll_transmit() {
            self.udp.send(&t);
        }
    }

    /// Datagrams were still queued on the socket after the last tick.
    pub fn has_backlog(&self) -> bool {
        self.backlog
    }

    /// How long the loop may sleep before the next tick, unless a
    /// command or (with the inbound wake) a datagram comes first: until
    /// the transport's next deadline (its timers, the video deadlines,
    /// the upload pacer) or our own 2 s link stats and 10 s telemetry,
    /// whichever is first (review P1-2). A quiet connection wakes a few
    /// times a second, a share or an upload only when something is due.
    /// Without the inbound wake nothing announces a datagram, and the
    /// socket is polled every [`BUSY_TICK`].
    pub fn loop_wait(&mut self, now: Instant) -> Duration {
        let mut due = if self.stats_wanted(now) {
            self.last_stats_check + NETWORK_STATS_INTERVAL
        } else {
            now + Duration::from_hours(1)
        };
        if self.telemetry_enabled && telemetry_allowed() && self.phase == Phase::Admitted {
            due = due.min(self.last_telemetry + TELEMETRY_INTERVAL);
        }
        if let Some(deadline) = self.driver.next_deadline() {
            due = due.min(deadline);
        }
        let wait = due.saturating_duration_since(now);
        if self.inbound.is_some() {
            wait
        } else {
            wait.min(BUSY_TICK)
        }
    }

    /// The inbound wake's ring, for the loop's select.
    fn inbound_ready(&self) -> Option<Receiver<()>> {
        self.inbound.as_ref().map(|w| w.ready().clone())
    }

    /// The loop took a ring; the next drained receive re-arms it.
    fn took_inbound(&mut self) {
        if let Some(w) = self.inbound.as_mut() {
            w.took();
        }
    }

    /// The watcher is gone (its `poll` failed): back to polling.
    fn lost_inbound(&mut self) {
        if self.inbound.take().is_some() {
            warn!("inbound wake lost; polling the socket every {BUSY_TICK:?}");
        }
    }

    fn process_events(&mut self, now: Instant) {
        let events: Vec<Event> = self.driver.drain_events().collect();
        for event in events {
            match event {
                Event::Connected { identity, .. } => {
                    self.identity = identity;
                    if let Some(Observation::Accepted { fingerprint, trust }) = &self.identity {
                        info!("Transport up; server identity {fingerprint} ({trust:?})");
                    }
                    self.send_hello(now);
                }
                Event::Disconnected { reason, .. } => {
                    self.on_disconnected(&reason);
                }
                Event::DatagramsBlocked { .. } => {
                    self.datagrams_blocked += 1;
                    if self.datagrams_blocked == 1 {
                        warn!("Voice datagram send buffer full; oldest packets are being dropped");
                        self.send_event(now, TelemetryEvent::SendBufferPressure);
                    }
                }
            }
        }
    }

    fn on_disconnected(&mut self, reason: &DisconnectReason) {
        if self.phase == Phase::Closed {
            return;
        }
        // Not closed, so connecting or admitted: one flag says which.
        let was_connecting = matches!(self.phase, Phase::Connecting | Phase::AwaitingWelcome);
        self.phase = Phase::Closed;
        // The server closes a connection whose Hello never arrived: on a
        // link losing most packets the handshake can squeak through
        // while the Hello stream data does not. A network condition,
        // not a refusal — retry like any other transient loss.
        let hello_lost = was_connecting
            && matches!(reason, DisconnectReason::ApplicationClosed { reason, .. } if reason == "no hello");
        let server_restart = matches!(
            reason,
            DisconnectReason::ApplicationClosed { reason, .. } if reason == SERVER_RESTART_REASON
        );
        match reason {
            _ if server_restart => {
                info!("The server is restarting; reconnecting shortly");
                self.message_queue.push(NetworkMessage::ConnectionLost {
                    kind: LossKind::ServerRestart,
                    detail: SERVER_RESTART_REASON.to_string(),
                });
            }
            _ if hello_lost => {
                warn!("Connection attempt failed: the server did not receive our Hello in time");
                self.message_queue.push(NetworkMessage::ConnectionLost {
                    kind: LossKind::Unreachable,
                    detail: "hello not received".to_string(),
                });
            }
            transient if transient.is_transient() => {
                let kind = match transient {
                    DisconnectReason::Reset => LossKind::Reset,
                    _ if was_connecting => LossKind::Unreachable,
                    _ => LossKind::Timeout,
                };
                warn!("Connection lost ({kind:?}): {transient}");
                self.message_queue.push(NetworkMessage::ConnectionLost {
                    kind,
                    detail: transient.to_string(),
                });
            }
            DisconnectReason::IdentityChanged { expected, observed } => {
                warn!("Server identity changed: pinned {expected}, presented {observed}");
                self.message_queue.push(NetworkMessage::IdentityChanged {
                    expected: expected.to_string(),
                    observed: observed.to_string(),
                });
            }
            DisconnectReason::ApplicationClosed { .. } => {
                // The server closed under a `Refused` (or, once
                // admitted, a `Removed`, which closes the session before
                // this arrives); that verdict was already reported — or
                // never arrived, in which case say so.
                if !self.message_queue.for_app().any(|m| {
                    matches!(
                        m,
                        NetworkMessage::NeedInvite { .. }
                            | NetworkMessage::InviteInvalid { .. }
                            | NetworkMessage::NameInUse
                            | NetworkMessage::Disconnected { .. }
                    )
                }) {
                    self.message_queue.push(NetworkMessage::Disconnected {
                        kind: DisconnectKind::Other,
                        detail: reason.to_string(),
                    });
                }
            }
            DisconnectReason::Refused => {
                warn!("Connection refused: the server is full");
                self.message_queue.push(NetworkMessage::ConnectionLost {
                    kind: LossKind::Full,
                    detail: reason.to_string(),
                });
            }
            DisconnectReason::AlpnMismatch => {
                log::error!("Disconnected: {reason}");
                self.message_queue.push(NetworkMessage::Disconnected {
                    kind: DisconnectKind::Outdated,
                    detail: reason.to_string(),
                });
            }
            other => {
                log::error!("Disconnected: {other}");
                self.message_queue.push(NetworkMessage::Disconnected {
                    kind: DisconnectKind::Other,
                    detail: other.to_string(),
                });
            }
        }
    }

    /// Say who we are, once the transport is up.
    fn send_hello(&mut self, now: Instant) {
        let Some(hello) = self.hello.take() else {
            return;
        };
        let mut exported = [0u8; CLIENT_AUTH_EXPORTER_BYTES];
        let client_key = self
            .driver
            .export_keying_material(self.server, CLIENT_AUTH_EXPORTER_LABEL, b"", &mut exported)
            .map(|()| ClientKeyProof {
                public_key: hello.client_key.public_key(),
                signature: hello.client_key.sign(&exported),
            });
        if client_key.is_none() {
            warn!("No TLS exporter after the handshake; the server will refuse the Hello");
        }
        let auth = match hello.invite_code {
            Some(code) => Auth::Invite { code },
            None => Auth::Key,
        };
        let msg = ClientMessage::Hello {
            username: hello.username,
            auth,
            client_key,
            features: features::CLIENT_1_1,
            client_version: protocol::CLIENT_VERSION.to_string(),
        };
        self.send_control(now, &msg);
        self.phase = Phase::AwaitingWelcome;
    }

    // ── Link statistics & telemetry ─────────────────────────────────

    /// Sample transport statistics every ~2 seconds: the UI overlay
    /// (path RTT/loss/throughput) and the screen thread's bitrate ladder
    /// (the share of video groups the transport abandoned).
    ///
    /// Samples at or above [`LINK_LOG_LOSS_PCT`] are also written to the
    /// log. Loss here is the transport's own accounting (packets it
    /// declared lost); the media paths never act on it.
    fn sample_link_stats(&mut self, now: Instant) {
        if now.duration_since(self.last_stats_check) < NETWORK_STATS_INTERVAL {
            return;
        }
        if !self.stats_wanted(now) {
            // Nobody reads it: only the baseline moves, so the next
            // sample that is read covers its own two seconds.
            self.last_stats_check = now;
            self.stats_baseline = self.driver.stats(self.server).or(self.stats_baseline);
            return;
        }
        let interval = now.duration_since(self.last_stats_check).as_secs_f64();
        self.last_stats_check = now;
        self.prune_transfers(now);
        if self.phase != Phase::Admitted {
            return;
        }
        let Some(stats) = self.driver.stats(self.server) else {
            return;
        };
        let base = self.stats_baseline.unwrap_or_default();
        self.stats_baseline = Some(stats);
        let rtt_ms = stats.rtt.as_secs_f64() * 1000.0;
        let loss_pct = stats.path_loss_pct_since(&base);
        let kbps_up =
            (stats.bytes_tx.saturating_sub(base.bytes_tx)) as f64 * 8.0 / 1000.0 / interval;
        let kbps_down =
            (stats.bytes_rx.saturating_sub(base.bytes_rx)) as f64 * 8.0 / 1000.0 / interval;
        let streaming = kbps_up >= LINK_LOG_STREAMING_KBPS;
        // While our video flows, the sharer's summary line carries the
        // link (`client::viewlog::Sharing`); this line is for the rest.
        let started = stats.groups_started.saturating_sub(base.groups_started);
        let reset = stats.groups_reset.saturating_sub(base.groups_reset);
        let level = if started > 0 || reset > 0 {
            log::Level::Debug
        } else {
            log::Level::Info
        };
        if loss_pct >= LINK_LOG_LOSS_PCT || (streaming && loss_pct >= LINK_LOG_LOSS_PCT_STREAMING) {
            log::log!(
                level,
                "link: path loss {loss_pct:.1}%, rtt {rtt_ms:.0} ms, cwnd {} KB, up {kbps_up:.0} kbit/s, down {kbps_down:.0} kbit/s, dgram drops {}",
                stats.cwnd / 1024,
                stats.datagram_send_drops - base.datagram_send_drops,
            );
        }
        self.message_queue.push(NetworkMessage::NetworkStats {
            rtt_ms,
            loss_pct,
            kbps_up,
            kbps_down,
        });

        // No receiver report for a while: the control stream is stalled
        // under loss. Feed the ladder a "bad link" reading so it holds
        // its lowest rung instead of decaying to clean and climbing.
        // Unless none was due: a server with `QUIET_REPORTS` reports
        // only on voice it expected, so its silence counts once we have
        // been sending for as long as a stall takes to show.
        let since_report = now.duration_since(self.last_report);
        let due = !self.quiet_reports
            || (self
                .voice_sent
                .is_some_and(|at| now.duration_since(at) < VOICE_RUN_GAP)
                && self
                    .voice_since
                    .is_some_and(|at| now.duration_since(at) >= REPORT_STALL));
        if since_report >= REPORT_STALL && due {
            if !self.reports_stalled {
                warn!(
                    "No receiver report for {:.0} s (path loss {loss_pct:.0}%); holding the audio ladder down",
                    since_report.as_secs_f64()
                );
                self.reports_stalled = true;
            }
            self.message_queue.push(Hot::VoiceReceiverReport {
                loss_pct: UPLINK_LOSS_CLAMP_PCT as u32,
                rtt_ms: rtt_ms.max(0.0) as u32,
                exercised: true,
            });
        }

        // The sharer's leg, measured on the video itself: only groups
        // *we* abandoned because our uplink was behind.
        if reset > 0 {
            // The evidence for tuning the group deadlines: which rule
            // abandoned our groups, per 2 s window (the sharer's summary
            // line has the totals).
            debug!(
                "video uplink: abandoned {reset}/{started} groups (superseded {}, deadline {}, unacked {}), rtt {rtt_ms:.0} ms, path loss {loss_pct:.1}%, up {kbps_up:.0} kbit/s",
                stats.groups_reset_superseded - base.groups_reset_superseded,
                stats.groups_reset_deadline - base.groups_reset_deadline,
                stats.groups_reset_unacked - base.groups_reset_unacked,
            );
        }
        if started > 0 || reset > 0 {
            let behind_pct = if started == 0 {
                100.0
            } else {
                (reset as f32 * 100.0 / started as f32).min(100.0)
            };
            self.message_queue.push(Hot::UplinkVideo {
                behind_pct,
                rtt_ms: rtt_ms as f32,
                kbps_up: kbps_up as f32,
                groups_started: u32::try_from(started).unwrap_or(u32::MAX),
                groups_reset: u32::try_from(reset).unwrap_or(u32::MAX),
                path_loss_pct: loss_pct as f32,
            });
        }
    }

    fn maybe_send_telemetry(&mut self, now: Instant) {
        if !self.telemetry_enabled
            || !telemetry_allowed()
            || self.phase != Phase::Admitted
            || now.duration_since(self.last_telemetry) < TELEMETRY_INTERVAL
        {
            return;
        }
        let interval = now.duration_since(self.last_telemetry).as_secs_f64();
        self.last_telemetry = now;
        let Some(stats) = self.driver.stats(self.server) else {
            return;
        };
        let base = self.telemetry_baseline.unwrap_or_default();
        self.telemetry_baseline = Some(stats);
        let path = PathSample {
            rtt_ms: stats.rtt.as_millis().min(u128::from(u32::MAX)) as u32,
            loss_pct: stats.path_loss_pct_since(&base) as f32,
            cwnd: stats.cwnd,
            bytes_in_flight: 0,
            kbps_up: (stats.bytes_tx.saturating_sub(base.bytes_tx)) as f32 * 8.0
                / 1000.0
                / interval as f32,
            kbps_down: (stats.bytes_rx.saturating_sub(base.bytes_rx)) as f32 * 8.0
                / 1000.0
                / interval as f32,
            datagram_send_drops: stats.datagram_send_drops,
            datagrams_blocked: self.datagrams_blocked,
        };
        let mut sharing = self.telemetry.sharing.clone();
        if let Some(s) = sharing.as_mut() {
            s.groups_reset = stats.groups_reset;
        }
        // A quiet interval — keep-alives and the stats' own packets — is
        // skipped, but one a minute still goes.
        let quiet = sharing.is_none()
            && self.telemetry.viewing.is_empty()
            && path.kbps_up < QUIET_KBPS
            && path.kbps_down < QUIET_KBPS;
        if quiet
            && self
                .last_telemetry_sent
                .is_some_and(|at| now.duration_since(at) < QUIET_TELEMETRY_INTERVAL)
        {
            return;
        }
        self.last_telemetry_sent = Some(now);
        let sample = TelemetrySample {
            client: self.client_info.clone(),
            path,
            audio: self.telemetry.audio.clone(),
            sharing,
            viewing: self.telemetry.viewing.clone(),
        };
        self.send_control(now, &ClientMessage::Telemetry(Box::new(sample)));
    }

    /// Send a telemetry event now (a handful per session).
    pub fn send_event(&mut self, now: Instant, event: TelemetryEvent) {
        // An older server cannot read the 1.5 events: it would drop the
        // message as undecodable and log it.
        let camera = matches!(
            event,
            TelemetryEvent::CameraStarted { .. } | TelemetryEvent::CameraStopped
        );
        if camera && !self.camera_events {
            return;
        }
        if self.telemetry_enabled && telemetry_allowed() && self.phase == Phase::Admitted {
            self.send_control(now, &ClientMessage::TelemetryEvent(event));
        }
    }

    /// Latest audio counters for the next telemetry sample.
    pub fn set_audio_sample(&mut self, sample: AudioSample) {
        self.telemetry.audio = Some(sample);
    }

    /// Latest sharing counters (`None` once the share stops).
    pub fn set_sharing_sample(&mut self, sample: Option<SharingSample>) {
        self.telemetry.sharing = sample;
    }

    /// Latest per-stream viewing counters.
    pub fn set_viewing_samples(&mut self, mut samples: Vec<ViewingSample>) {
        for s in &mut samples {
            s.keyframe_requests_sent = self
                .keyframe_requests_sent
                .get(&s.sharer)
                .copied()
                .unwrap_or(0);
        }
        self.telemetry.viewing = samples;
    }

    // ── Control lanes (control + signal + media) ────────────────────

    fn process_control_messages(&mut self, now: Instant) {
        for lane in [Lane::Control, Lane::Signal, Lane::Media] {
            while let Some(message) = self.driver.recv(self.server, lane) {
                let Some(msg) = protocol::decode_server_message(&message) else {
                    // A newer server's variant, or one over the size bound:
                    // skipped, but never silently (review P0-1).
                    debug!(
                        "skipped an undecodable {lane} message ({} bytes)",
                        message.len()
                    );
                    continue;
                };
                self.handle_server_message(now, msg);
                if self.phase == Phase::Closed {
                    return;
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn handle_server_message(&mut self, now: Instant, msg: ServerMessage) {
        match msg {
            ServerMessage::Welcome {
                client_id,
                user_id: _,
                features: server_features,
            } => {
                if self.phase != Phase::AwaitingWelcome {
                    return;
                }
                self.phase = Phase::Admitted;
                self.telemetry_enabled = features::has(
                    features::negotiate(features::CLIENT_1_0, server_features),
                    features::TELEMETRY,
                );
                self.camera_events = features::has(
                    features::negotiate(features::CLIENT_1_1, server_features),
                    features::CAMERA,
                );
                self.last_telemetry = now;
                self.last_report = now;
                self.quiet_reports = features::has(
                    features::negotiate(features::CLIENT_1_1, server_features),
                    features::QUIET_REPORTS,
                );
                self.stats_baseline = self.driver.stats(self.server);
                self.telemetry_baseline = self.stats_baseline;
                info!(
                    "Admitted as {client_id:#x} (server features {server_features:#x}, telemetry {})",
                    if self.telemetry_enabled { "on" } else { "off" }
                );
                if let Some(Observation::Accepted { fingerprint, trust }) = &self.identity {
                    let first_use = matches!(trust, Trust::FirstUse | Trust::Successor { .. });
                    if let Trust::Successor { from } = trust {
                        info!("Server rotated its key: {from} → {fingerprint}; updating the pin");
                    }
                    self.message_queue.push(NetworkMessage::ServerIdentity {
                        fingerprint: fingerprint.to_string(),
                        first_use,
                    });
                }
                self.message_queue.push(NetworkMessage::Connected {
                    lobby: features::has(server_features, features::LOBBY),
                    safety: features::has(server_features, features::SAFETY),
                    cameras: features::has(server_features, features::CAMERA),
                    history: features::has(
                        features::negotiate(features::CLIENT_1_1, server_features),
                        features::HISTORY,
                    ),
                });
            }
            ServerMessage::Refused { reason } => {
                warn!("Server refused us: {}", reason.describe());
                self.phase = Phase::Closed;
                let verdict = match reason {
                    RefusedReason::NeedInvite { why } => NetworkMessage::NeedInvite { why },
                    RefusedReason::InviteInvalid { why } => NetworkMessage::InviteInvalid { why },
                    RefusedReason::NameInUse => NetworkMessage::NameInUse,
                    // A 1.0 server wanted its room password: this client
                    // no longer has that door — the server is the old one.
                    RefusedReason::WrongPassword => NetworkMessage::Disconnected {
                        kind: DisconnectKind::Outdated,
                        detail: "1.0 server (password admission)".to_string(),
                    },
                    other => {
                        let detail = other.describe().to_string();
                        NetworkMessage::Disconnected {
                            kind: DisconnectKind::Refused(other),
                            detail,
                        }
                    }
                };
                self.message_queue.push(verdict);
                self.driver.close(now, self.server, "refused");
            }
            ServerMessage::Init {
                usernames,
                client_id,
                server_name,
                greeting,
                channels,
                memberships,
            } => {
                self.usernames.clone_from(&usernames);
                self.message_queue.push(NetworkMessage::InitClient {
                    client_id,
                    users: usernames,
                    server_name,
                    greeting,
                    channels,
                    memberships,
                });
            }
            ServerMessage::UserJoined {
                client_id,
                username,
                channel_id,
            } => {
                self.usernames.insert(client_id, username.clone());
                self.message_queue.push(NetworkMessage::UserJoined {
                    client_id,
                    username,
                    channel_id,
                });
            }
            ServerMessage::UserMovedChannel {
                client_id,
                channel_id,
            } => {
                self.message_queue.push(NetworkMessage::UserMovedChannel {
                    client_id,
                    channel_id,
                });
            }
            ServerMessage::JoinChannelDenied { channel_id, reason } => {
                warn!(
                    "Server denied joining channel {channel_id}: {}",
                    reason.describe()
                );
                self.message_queue
                    .push(NetworkMessage::ChannelJoinDenied { channel_id, reason });
            }
            ServerMessage::ChannelListUpdated {
                channels,
                memberships,
            } => {
                self.message_queue.push(NetworkMessage::ChannelListUpdated {
                    channels,
                    memberships,
                });
            }
            ServerMessage::UserLeft { client_id } => {
                let username = self
                    .usernames
                    .remove(&client_id)
                    .unwrap_or_else(|| fallback_username(client_id));
                self.message_queue.push(NetworkMessage::UserLeft {
                    client_id,
                    username,
                });
            }
            ServerMessage::Chat(msg) => {
                let username = self.username_of(msg.client_id);
                self.message_queue.push(NetworkMessage::TextMessage {
                    client_id: msg.client_id,
                    id: msg.id,
                    ts: msg.ts,
                    username,
                    text: msg.text,
                    author: None,
                });
            }
            ServerMessage::ChatImageChunk {
                client_id,
                // Every sender numbers its images 0: the hash tells
                // them apart (`accept_image_chunk`).
                upload_id: _,
                index,
                count,
                id,
                ts,
                hash,
                data,
            } => {
                // `id` / `ts` repeat on every chunk of one upload; the
                // last one to land is as good as any.
                if let Some(image) =
                    self.accept_image_chunk(now, client_id, index, count, hash, &data)
                {
                    let username = self.username_of(client_id);
                    self.message_queue.push(NetworkMessage::ImageMessage {
                        client_id,
                        id,
                        ts,
                        username,
                        data: image,
                    });
                }
            }
            ServerMessage::Speaking {
                client_id,
                is_speaking,
            } => {
                self.message_queue.push(NetworkMessage::UserSpeaking {
                    client_id,
                    is_speaking,
                });
            }
            ServerMessage::AudioState {
                client_id,
                muted,
                deafened,
            } => {
                self.message_queue.push(NetworkMessage::UserAudioState {
                    client_id,
                    muted,
                    deafened,
                });
            }
            ServerMessage::ScreenShareStarted {
                client_id,
                width,
                height,
                scope,
            } => {
                self.message_queue.push(NetworkMessage::ScreenShareStarted {
                    client_id,
                    width: u32::from(width),
                    height: u32::from(height),
                    scope,
                });
            }
            ServerMessage::ScreenShareStopped { client_id } => {
                // Forget any partial frames from that stream, and that
                // its viewer was out of sight: the next share with this
                // id starts seen (P1-2).
                self.reassembler.forget_sender(client_id);
                self.keyframe_requests_sent.remove(&client_id);
                set_stream_hidden(client_id, false);
                self.message_queue
                    .push(NetworkMessage::ScreenShareStopped { client_id });
            }
            ServerMessage::ShareDenied { reason } => {
                warn!("Server denied our screen share: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::ShareDenied { reason });
            }
            ServerMessage::SubscribeDenied { target_id, reason } => {
                warn!(
                    "Server denied subscribe to {target_id:#x}: {}",
                    reason.describe()
                );
                self.message_queue
                    .push(NetworkMessage::SubscribeDenied { target_id, reason });
            }
            ServerMessage::KeyframeRequested { viewer_id } => {
                self.message_queue
                    .push(Hot::KeyframeRequested { viewer_id });
            }
            ServerMessage::StreamHealth {
                worst_loss,
                worst_rtt_ms,
                viewers,
            } => {
                self.message_queue.push(Hot::StreamHealth {
                    worst_loss,
                    worst_rtt_ms,
                    viewers,
                });
            }
            ServerMessage::VoiceReceiverReport {
                received: _,
                expected,
                lost,
                late: _,
                rtt_ms,
            } => {
                self.last_report = now;
                if self.reports_stalled {
                    info!("Receiver reports resumed");
                    self.reports_stalled = false;
                }
                let exercised = expected >= VOICE_REPORT_MIN_PACKETS;
                let loss_pct = if expected == 0 {
                    0
                } else {
                    (f64::from(lost) * 100.0 / f64::from(expected))
                        .round()
                        .min(UPLINK_LOSS_CLAMP_PCT) as u32
                };
                self.message_queue.push(Hot::VoiceReceiverReport {
                    loss_pct,
                    rtt_ms,
                    exercised,
                });
            }
            // ── 1.1: session, removal, invites ───────────────────────
            ServerMessage::Session {
                user_id,
                permissions,
                persistent,
            } => {
                info!(
                    "Session: user {}, permissions {permissions:#x}, persistent {persistent}",
                    hex_short(&user_id)
                );
                self.message_queue.push(NetworkMessage::Session {
                    user_id,
                    permissions,
                    persistent,
                });
            }
            ServerMessage::Removed { kind, reason, by } => {
                // The verdict is the message; the server closes 300 ms
                // later, but there is nothing to wait for.
                warn!("Removed from the server ({kind:?}) by {by}: {reason}");
                self.phase = Phase::Closed;
                let detail = format!("{kind:?} by {by}: {reason}");
                self.message_queue.push(NetworkMessage::Disconnected {
                    kind: DisconnectKind::Removed { kind, reason, by },
                    detail,
                });
                self.driver.close(now, self.server, "removed");
            }
            ServerMessage::InviteCreated {
                code,
                grants_role,
                expires_at,
                max_uses,
            } => {
                // A prefix only: the log is what users send for help, and
                // the code is a key to the server (review 2026-10, P3-45).
                let shown: String = code.chars().take(4).collect();
                info!("Invite created: {shown}… (role {grants_role})");
                self.message_queue.push(NetworkMessage::InviteCreated {
                    code,
                    grants_role,
                    expires_at,
                    max_uses,
                });
            }
            ServerMessage::InviteDenied { reason } => {
                warn!("Invite refused: {reason:?}");
                self.message_queue
                    .push(NetworkMessage::InviteDenied { reason });
            }
            ServerMessage::UserDetails {
                client_id,
                user_id,
                roles,
                level,
            } => {
                self.message_queue.push(NetworkMessage::UserDetails {
                    client_id,
                    user_id,
                    roles,
                    level,
                });
            }
            ServerMessage::Restricted {
                kind,
                until,
                reason,
            } => {
                warn!("Restricted ({}) until {until:?}: {reason}", kind.name());
                self.message_queue.push(NetworkMessage::Restricted {
                    kind,
                    until,
                    reason,
                });
            }
            ServerMessage::RestrictionLifted { kind } => {
                info!("Restriction lifted: {}", kind.name());
                self.message_queue
                    .push(NetworkMessage::RestrictionLifted { kind });
            }
            ServerMessage::AdminRows { request_id, rows } => {
                self.admin_rows.hold(request_id, rows);
            }
            ServerMessage::AdminResult {
                request_id,
                mut result,
            } => {
                self.admin_rows.close(request_id, &mut result);
                self.message_queue
                    .push(NetworkMessage::AdminResult { request_id, result });
            }
            ServerMessage::History {
                conv,
                messages,
                more,
            } => {
                self.message_queue.push(NetworkMessage::History {
                    conv,
                    messages,
                    more,
                });
            }
            ServerMessage::HistoryUnavailable { conv, retry_secs } => {
                warn!("History unavailable; retry in {retry_secs} s");
                self.message_queue
                    .push(NetworkMessage::HistoryUnavailable { conv, retry_secs });
            }
            ServerMessage::MessageEdited { msg_id, text } => {
                self.message_queue
                    .push(NetworkMessage::MessageEdited { msg_id, text });
            }
            ServerMessage::MessageDeleted { msg_id } => {
                self.message_queue
                    .push(NetworkMessage::MessageDeleted { msg_id });
            }
            ServerMessage::ChatRateLimited { retry_ms } => {
                warn!("Chat rate limited; retry in {retry_ms} ms");
                self.message_queue
                    .push(NetworkMessage::ChatRateLimited { retry_ms });
            }
            ServerMessage::ProgressUpdate { xp, level } => {
                info!("Progress: {xp} xp, level {level}");
                self.message_queue
                    .push(NetworkMessage::ProgressUpdate { xp, level });
            }
            ServerMessage::UserProgress {
                client_id,
                xp,
                level,
            } => {
                self.message_queue.push(NetworkMessage::UserProgress {
                    client_id,
                    xp,
                    level,
                });
            }
            ServerMessage::RoleList { roles } => {
                self.message_queue.push(NetworkMessage::RoleList { roles });
            }
            ServerMessage::AuditLine { entry } => {
                self.message_queue.push(NetworkMessage::AuditLine { entry });
            }
            ServerMessage::FileMessage {
                conv,
                from,
                msg,
                attachment,
            } => {
                let username = self.username_of(msg.client_id);
                self.message_queue.push(NetworkMessage::FileMessage {
                    conv,
                    from,
                    username,
                    id: msg.id,
                    ts: msg.ts,
                    client_id: msg.client_id,
                    attachment,
                });
            }
            ServerMessage::HistoryAttachments { conv, items } => {
                self.message_queue
                    .push(NetworkMessage::HistoryAttachments { conv, items });
            }
            ServerMessage::ChannelDetails {
                channel_id,
                stable_id,
                owner,
                min_role,
                permanent,
                afk_after_min,
                is_afk,
            } => {
                self.message_queue.push(NetworkMessage::ChannelDetails {
                    channel_id,
                    stable_id,
                    owner,
                    min_role,
                    permanent,
                    afk_after_min,
                    is_afk,
                });
            }
            ServerMessage::ChannelDenied { reason } => {
                warn!("Channel request refused: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::ChannelDenied { reason });
            }
            ServerMessage::MovedIdle { after_min } => {
                info!("Moved to the AFK channel after {after_min} idle minutes");
                self.message_queue
                    .push(NetworkMessage::MovedIdle { after_min });
            }
            ServerMessage::UserProfile { client_id, profile } => {
                self.message_queue
                    .push(NetworkMessage::UserProfile { client_id, profile });
            }
            ServerMessage::ProfileUpdated { user_id, profile } => {
                self.message_queue
                    .push(NetworkMessage::ProfileUpdated { user_id, profile });
            }
            ServerMessage::ProfileDenied { reason } => {
                info!("Profile refused: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::ProfileDenied { reason });
            }
            ServerMessage::UserRenamed { client_id, name } => {
                self.usernames.insert(client_id, name.clone());
                self.message_queue
                    .push(NetworkMessage::UserRenamed { client_id, name });
            }
            ServerMessage::RenameDenied { reason } => {
                info!("Rename refused: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::RenameDenied { reason });
            }
            ServerMessage::UploadAccept { upload_id, needed } => {
                self.continue_blob_upload(now, upload_id, needed);
            }
            ServerMessage::UploadDone { upload_id, blob_id } => {
                self.message_queue
                    .push(NetworkMessage::UploadDone { upload_id, blob_id });
                self.end_blob_turn(now, upload_id);
            }
            ServerMessage::UploadRejected { upload_id, reason } => {
                info!("Upload {upload_id} rejected: {}", reason.describe());
                // The server drops whatever else comes for it.
                self.cancel_blob_upload(now, upload_id);
                self.message_queue
                    .push(NetworkMessage::UploadRejected { upload_id, reason });
            }
            ServerMessage::BlobChunk {
                blob_id,
                index,
                count,
                data,
            } => {
                if let Some(data) = self.accept_blob_chunk(now, blob_id, index, count, &data) {
                    self.message_queue
                        .push(NetworkMessage::Blob { blob_id, data });
                }
            }
            ServerMessage::BlobMissing { blob_id } => {
                self.forget_incoming_blob(&blob_id);
                // A streamed download the server cannot (or will not)
                // serve ends here: it waited for ever (P2-19).
                if let Some(d) = self.downloads.running.remove(&blob_id) {
                    d.abandon();
                    self.message_queue
                        .push(NetworkMessage::DownloadFailed { blob_id });
                }
                self.message_queue
                    .push(NetworkMessage::BlobMissing { blob_id });
            }
            ServerMessage::Direct { from, msg } => {
                let username = self.username_of(msg.client_id);
                self.message_queue.push(NetworkMessage::Direct {
                    from,
                    username,
                    id: msg.id,
                    ts: msg.ts,
                    text: msg.text,
                });
            }
            ServerMessage::MessageAck { client_ref, msg_id } => {
                self.message_queue
                    .push(NetworkMessage::MessageAck { client_ref, msg_id });
            }
            ServerMessage::MessageFailed { client_ref, reason } => {
                info!("DM {client_ref} failed: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::MessageFailed { client_ref, reason });
            }
            ServerMessage::Conversations { dms } => {
                self.message_queue
                    .push(NetworkMessage::Conversations { dms });
            }
            ServerMessage::ConversationPreviews { previews } => {
                self.message_queue
                    .push(NetworkMessage::ConversationPreviews { previews });
            }
            ServerMessage::Blocks { users } => {
                self.message_queue.push(NetworkMessage::Blocks { users });
            }
            ServerMessage::ReportAck { result } => {
                if let Err(refusal) = result {
                    info!("Report not filed: {refusal:?}");
                }
                self.message_queue
                    .push(NetworkMessage::ReportAck { result });
            }
            ServerMessage::AccountDeleted => {
                info!("The server deleted our account");
                self.message_queue.push(NetworkMessage::AccountDeleted);
            }
            ServerMessage::AccountDeleteRefused { reason } => {
                info!("Account deletion refused: {reason:?}");
                self.message_queue
                    .push(NetworkMessage::AccountDeleteRefused { reason });
            }
            ServerMessage::ChatFrom { from, msg } => {
                let username = self.username_of(msg.client_id);
                self.message_queue.push(NetworkMessage::TextMessage {
                    client_id: msg.client_id,
                    id: msg.id,
                    ts: msg.ts,
                    username,
                    text: msg.text,
                    author: Some(from),
                });
            }
            ServerMessage::Authors { authors } => {
                // A session in the lobby was never in `Init` or a
                // `UserJoined`: its name comes from here, before its post.
                for author in &authors {
                    if let Some(client_id) = author.client_id {
                        self.usernames.insert(client_id, author.name.clone());
                    }
                }
                self.message_queue.push(NetworkMessage::Authors { authors });
            }
            // ── 1.5 ─────────────────────────────────────────────────
            ServerMessage::ChannelClock {
                channel_id,
                running_ms,
            } => {
                self.message_queue.push(NetworkMessage::ChannelClock {
                    channel_id,
                    running_ms,
                });
            }
            ServerMessage::RecordingStarted {
                channel_id,
                rec_id,
                elapsed_ms,
                by_name,
                ..
            } => {
                info!("Recording #{rec_id} in channel {channel_id} (by {by_name})");
                self.message_queue.push(NetworkMessage::RecordingStarted {
                    channel_id,
                    rec_id,
                    elapsed_ms,
                    by_name,
                });
            }
            ServerMessage::RecordingStopped {
                channel_id,
                rec_id,
                duration_ms,
                reason,
                by_name,
            } => {
                info!("Recording #{rec_id} ended ({})", reason.describe());
                self.message_queue.push(NetworkMessage::RecordingStopped {
                    channel_id,
                    rec_id,
                    duration_ms,
                    reason,
                    by_name,
                });
            }
            ServerMessage::RecordingDenied { channel_id, reason } => {
                info!("Recording refused: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::RecordingDenied { channel_id, reason });
            }
            ServerMessage::RecordingReady { item } => {
                self.message_queue
                    .push(NetworkMessage::RecordingReady { item });
            }
            ServerMessage::Recordings { items, more } => {
                self.message_queue
                    .push(NetworkMessage::Recordings { items, more });
            }
            ServerMessage::RecordingTranscript { rec_id, files } => {
                self.message_queue
                    .push(NetworkMessage::RecordingTranscript { rec_id, files });
            }
            ServerMessage::BlobPart {
                blob_id,
                offset,
                total: _,
                data,
            } => self.accept_blob_part(blob_id, offset, &data),
            ServerMessage::CameraStarted {
                client_id,
                width,
                height,
            } => {
                self.message_queue.push(NetworkMessage::CameraStarted {
                    client_id,
                    width,
                    height,
                });
            }
            ServerMessage::CameraStopped { client_id } => {
                self.reassembler
                    .forget_sender(client_id | protocol::recording::CAMERA_TRACK_BIT);
                self.message_queue
                    .push(NetworkMessage::CameraStopped { client_id });
            }
            ServerMessage::CameraDenied { target_id, reason } => {
                info!("Camera refused: {}", reason.describe());
                self.message_queue
                    .push(NetworkMessage::CameraDenied { target_id, reason });
            }
            // For our camera: to the UI, which hands them to the camera
            // thread (one a second at most, and a keyframe now and then:
            // the hop costs nothing that matters).
            ServerMessage::CameraKeyframeRequested { viewer_id } => {
                debug!("camera keyframe asked by {viewer_id:#x}");
                self.message_queue
                    .push(NetworkMessage::CameraKeyframeRequested);
            }
            ServerMessage::CameraHealth {
                worst_loss,
                viewers,
                ..
            } => {
                self.message_queue.push(NetworkMessage::CameraHealth {
                    worst_loss,
                    viewers,
                });
            } // No catch-all: the match is exhaustive on purpose, so a
              // new ServerMessage variant is a compile error here (a
              // reminder to handle it) instead of a silent log line.
              // Truly unknown wire data never reaches this match — it
              // fails deserialization above and is skipped.
        }
    }

    fn username_of(&self, client_id: ClientId) -> String {
        self.usernames
            .get(&client_id)
            .cloned()
            .unwrap_or_else(|| fallback_username(client_id))
    }

    // ── Voice lane ──────────────────────────────────────────────────

    fn process_voice_messages(&mut self) {
        while let Some(message) = self.driver.recv(self.server, Lane::Voice) {
            // [sender_id][voice packet] — sender stamped by the server.
            let Some((sender_id, packet)) = split_sender(&message) else {
                continue;
            };
            let Some((header, frame)) = parse_voice(packet) else {
                continue;
            };
            self.message_queue.push(Hot::VoiceData {
                client_id: sender_id,
                seq: header.seq,
                timestamp: header.timestamp,
                data: frame.to_vec(),
                red: header.is_red(),
            });
        }
    }

    // ── Video lane ──────────────────────────────────────────────────

    /// Groups arrive per sharer (the track). A reset group means the
    /// relay abandoned it for us — we were behind — so any partial
    /// frame of that sharer is dropped; the next group starts with a
    /// keyframe.
    fn process_video_messages(&mut self, now: Instant) {
        while let Some((track, item)) = self.driver.recv_video(self.server) {
            match item {
                VideoItem::GroupStart | VideoItem::GroupEnd => {}
                VideoItem::GroupReset => {
                    self.reassembler.forget_sender(track);
                    log::debug!("video group from {track:#x} reset by the relay (we were behind)");
                    // The relay gave up on that group; a keyframe is
                    // what gets us back in.
                    if track & protocol::recording::CAMERA_TRACK_BIT == 0 {
                        self.send_request_keyframe(now, track);
                    } else {
                        let target_id = track & !protocol::recording::CAMERA_TRACK_BIT;
                        self.send_control(now, &ClientMessage::RequestCameraKeyframe { target_id });
                    }
                }
                VideoItem::Chunk(message) => {
                    let Some((sender_id, chunk)) = split_sender(&message) else {
                        continue;
                    };
                    // A camera is a stream of its own: its id carries
                    // the camera bit from here to the decoder (1.5).
                    let sender_id = sender_id | (track & protocol::recording::CAMERA_TRACK_BIT);
                    if let Some(frame) = self.reassembler.push_chunk(sender_id, chunk) {
                        self.message_queue.push(Hot::VideoFrame {
                            client_id: frame.sender_id,
                            seq: frame.seq,
                            is_keyframe: frame.is_keyframe,
                            width: u32::from(frame.width),
                            height: u32::from(frame.height),
                            timestamp_ms: frame.timestamp_ms,
                            data: frame.data,
                        });
                    }
                }
            }
        }
    }

    // ── System audio lane ───────────────────────────────────────────

    fn process_system_audio_messages(&mut self) {
        while let Some(message) = self.driver.recv(self.server, Lane::SystemAudio) {
            let Some((sender_id, packet)) = split_sender(&message) else {
                continue;
            };
            let Some((header, payload)) = parse_system_audio(packet) else {
                continue;
            };
            self.message_queue.push(Hot::SystemAudioData {
                client_id: sender_id,
                seq: header.seq,
                data: payload.to_vec(),
            });
        }
    }

    // ── Outbound messages ───────────────────────────────────────────

    fn send_control(&mut self, now: Instant, msg: &ClientMessage) {
        debug_assert!(!msg.is_upload_chunk(), "uploads go through send_media");
        match protocol::encode_client_message(msg) {
            Some(encoded) => {
                if let Err(e) = self.driver.send(now, self.server, msg.lane(), &encoded) {
                    log::debug!("send on {} failed: {e}", msg.lane());
                }
            }
            None => warn!("Failed to serialize client message"),
        }
    }

    pub fn send_message(&mut self, now: Instant, text: String) {
        self.send_control(now, &ClientMessage::Chat(text));
    }

    /// Queue a chat image for a *paced* upload: split into
    /// [`protocol::IMAGE_CHUNK_BYTES`] chunks on one Media stream, which
    /// the transport trickles out at [`protocol::MEDIA_UPLOAD_PACE`] so
    /// the router queue voice shares never backs up behind bulk. Images
    /// go one at a time: one sent while another is on its way waits in
    /// [`Self::image_queue`]. `token` is the UI's name for it (its
    /// card), what progress is reported under and `CancelImage` names.
    pub fn send_image(&mut self, now: Instant, token: u64, data: Vec<u8>) {
        if data.len() > protocol::MAX_CHAT_IMAGE_BYTES {
            warn!("Refusing oversized image ({} KB)", data.len() / 1024);
            return;
        }
        if self.image_upload.is_some() {
            self.image_queue.push_back((token, data));
            return;
        }
        self.start_image(now, token, &data);
    }

    fn start_image(&mut self, now: Instant, token: u64, data: &[u8]) {
        let Some(frames) = chunk_upload(data, 0, |upload_id, index, count, chunk| {
            ClientMessage::ChatImageChunk {
                upload_id,
                index,
                count,
                data: chunk,
            }
        }) else {
            return;
        };
        match self.driver.send_media(now, self.server, frames) {
            Ok(id) => {
                self.image_upload = Some((token, id));
                self.report_upload_progress();
            }
            Err(e) => {
                warn!("Image upload could not start: {e}");
                self.next_image(now);
            }
        }
    }

    /// The image slot is free: the next image waiting goes.
    fn next_image(&mut self, now: Instant) {
        if self.image_upload.is_none()
            && let Some((token, data)) = self.image_queue.pop_front()
        {
            self.start_image(now, token, &data);
        }
    }

    /// Upload our log file to the server (spec §9.1), at most once per
    /// ten minutes. The bytes are the tail the UI decided to send, ≤
    /// [`protocol::MAX_LOG_UPLOAD_BYTES`].
    pub fn send_log(&mut self, now: Instant, data: &[u8]) {
        if self
            .last_log_upload
            .is_some_and(|t| now.duration_since(t) < LOG_UPLOAD_MIN_INTERVAL)
        {
            warn!("Log upload skipped: one per ten minutes");
            return;
        }
        let tail = if data.len() > protocol::MAX_LOG_UPLOAD_BYTES {
            &data[data.len() - protocol::MAX_LOG_UPLOAD_BYTES..]
        } else {
            data
        };
        let Some(frames) = chunk_upload(tail, 1, |upload_id, index, count, chunk| {
            ClientMessage::LogUploadChunk {
                upload_id,
                index,
                count,
                data: chunk,
            }
        }) else {
            return;
        };
        match self.driver.send_media(now, self.server, frames) {
            Ok(_) => {
                self.last_log_upload = Some(now);
                info!("Uploading {} KB of log to the server", tail.len() / 1024);
            }
            Err(e) => warn!("Log upload could not start: {e}"),
        }
    }

    /// Report each upload's progress as the transport takes its bytes,
    /// and forget uploads the transport retired (acknowledged, reset, or
    /// gone with the connection): a cancel must never reach a stream
    /// that is over, or someone else's.
    fn report_upload_progress(&mut self) {
        if self.image_upload.is_none() && self.blob_uploads.is_empty() {
            return;
        }
        let image_was_on = self.image_upload.is_some();
        let Self {
            driver,
            server,
            image_upload,
            blob_uploads,
            upload_pct,
            message_queue,
            ..
        } = self;
        // Whether the upload is still the transport's.
        let mut report = |upload: UploadKey, id: UploadId| {
            let progress = driver.upload_progress(*server, id);
            let pct = match progress {
                Some((written, total)) if total > 0 => (written * 100 / total) as u8,
                // Nothing to send, or retired: fully acknowledged.
                _ => 100,
            };
            if upload_pct.insert(upload, pct) != Some(pct) {
                message_queue.push(NetworkMessage::UploadProgress { upload, pct });
            }
            if progress.is_none() {
                upload_pct.remove(&upload);
            }
            progress.is_some()
        };
        image_upload.take_if(|(token, id)| !report(UploadKey::Image(*token), *id));
        blob_uploads.retain(|upload_id, id| report(UploadKey::Blob(*upload_id), *id));
        if image_was_on && self.image_upload.is_none() {
            self.next_image(Instant::now());
        }
    }

    /// Fold one relayed chunk into its image; `Some(bytes)` when the
    /// image completes and its content hash checks out
    /// ([`RelayedImages`]).
    fn accept_image_chunk(
        &mut self,
        now: Instant,
        client_id: u64,
        index: u32,
        count: u32,
        hash: [u8; 32],
        data: &[u8],
    ) -> Option<Vec<u8>> {
        match self
            .incoming_images
            .accept(now, client_id, index, count, hash, data)
        {
            Ok(image) => image,
            Err(why) => {
                warn!("Relayed image from {client_id:#x} dropped: {why}");
                None
            }
        }
    }

    /// Fold one fetched chunk into its blob; `Some(bytes)` when whole
    /// and the hash checks out. Same bounds as images, with the blob
    /// ceiling; the hash is the blob's id, so nothing else is trusted.
    /// A fetched file is done with (whole, broken, missing, stalled,
    /// cancelled): its partial and its stream go.
    fn forget_incoming_blob(&mut self, blob_id: &[u8; 32]) {
        self.incoming_blobs.remove(blob_id);
        self.blob_streams.remove(blob_id);
    }

    /// Start a streamed download (1.5).
    fn begin_download(
        &mut self,
        now: Instant,
        blob_id: [u8; 32],
        size: u64,
        path: &std::path::Path,
    ) {
        match crate::downloads::Download::create(path, size) {
            Ok(d) => {
                self.downloads.running.insert(blob_id, d);
                self.send_control(now, &ClientMessage::FetchBlobFrom { blob_id, offset: 0 });
            }
            Err(e) => {
                warn!("Download not started: {e}");
                self.message_queue
                    .push(NetworkMessage::DownloadFailed { blob_id });
            }
        }
    }

    /// One part of a streamed download; the last one starts the check.
    fn accept_blob_part(&mut self, blob_id: [u8; 32], offset: u64, data: &[u8]) {
        let Some(d) = self.downloads.running.get_mut(&blob_id) else {
            return;
        };
        match d.write(offset, data) {
            Ok(Some(pct)) => self
                .message_queue
                .push(NetworkMessage::DownloadProgress { blob_id, pct }),
            Ok(None) => {}
            Err(e) => {
                warn!("Download write failed: {e}");
                self.downloads.running.remove(&blob_id);
                self.message_queue
                    .push(NetworkMessage::DownloadFailed { blob_id });
                return;
            }
        }
        if !self
            .downloads
            .running
            .get(&blob_id)
            .is_some_and(crate::downloads::Download::complete)
        {
            return;
        }
        let Some(d) = self.downloads.running.remove(&blob_id) else {
            return;
        };
        let Some(tx) = self.self_tx.clone() else {
            d.abandon();
            return;
        };
        // Closed, synced and checked on a worker: a sync of a third of
        // a gigabyte can take hundreds of milliseconds on a phone, and
        // the network thread carries voice (P2-51).
        let spawned = thread::Builder::new()
            .name("download-check".into())
            .spawn(move || {
                let (path, ok) = match d.finish() {
                    Ok(path) => {
                        let ok = crate::downloads::check(&path, &blob_id);
                        (path, ok)
                    }
                    Err(e) => {
                        warn!("Download not closed: {e}");
                        (std::path::PathBuf::new(), false)
                    }
                };
                tx.send(NetworkControl::DownloadChecked { blob_id, path, ok })
                    .ok();
            });
        if spawned.is_err() {
            self.message_queue
                .push(NetworkMessage::DownloadFailed { blob_id });
        }
    }

    fn accept_blob_chunk(
        &mut self,
        now: Instant,
        blob_id: [u8; 32],
        index: u32,
        count: u32,
        data: &[u8],
    ) -> Option<Vec<u8>> {
        if count == 0 || count > protocol::MAX_BLOB_CHUNKS || index >= count {
            return None;
        }
        if self.ignored_blobs.contains(&blob_id) {
            return None;
        }
        if index == 0 {
            self.incoming_blobs.entry(blob_id).or_insert_with(|| {
                let expect = protocol::IMAGE_CHUNK_BYTES * count as usize;
                Reassembly::new(count, blob_id, now, expect.min(protocol::MAX_BLOB_BYTES))
            });
            if let Some(stream) = self.driver.last_media_stream(self.server) {
                self.blob_streams.entry(blob_id).or_insert(stream);
            }
        }
        let entry = self.incoming_blobs.get_mut(&blob_id)?;
        match entry.push(index, count, data, protocol::MAX_BLOB_BYTES, now) {
            Folded::More => {
                let pct = entry.pct();
                if pct != entry.last_pct {
                    entry.last_pct = pct;
                    self.message_queue
                        .push(NetworkMessage::BlobProgress { blob_id, pct });
                }
                None
            }
            Folded::Whole(bytes) => {
                self.forget_incoming_blob(&blob_id);
                Some(bytes)
            }
            Folded::Broken(why) => {
                self.forget_incoming_blob(&blob_id);
                warn!("Fetched file dropped: {why}");
                self.message_queue
                    .push(NetworkMessage::BlobFailed { blob_id });
                None
            }
        }
    }

    /// Give up on transfers that stopped coming: an image two minutes
    /// after it began, a file two minutes after its last chunk (idle,
    /// not age: a big file over a slow link outlives the image window).
    /// On the link-stats tick; this used to run only when a chunk of
    /// some other transfer arrived, so a partial with no successor
    /// stayed for the rest of the session.
    fn prune_transfers(&mut self, now: Instant) {
        self.incoming_images.prune(now);
        let stalled: Vec<[u8; 32]> = self
            .incoming_blobs
            .iter()
            .filter(|(_, blob)| now.duration_since(blob.last_chunk) >= IMAGE_PARTIAL_TTL)
            .map(|(id, _)| *id)
            .collect();
        for blob_id in stalled {
            self.forget_incoming_blob(&blob_id);
            warn!("Fetched file dropped: nothing more of it came");
            self.message_queue
                .push(NetworkMessage::BlobFailed { blob_id });
        }
        // A streamed download with nothing for a minute has stalled:
        // failed, so Save works again, instead of a ring for ever (P2-19).
        let stalled: Vec<[u8; 32]> = self
            .downloads
            .running
            .iter()
            .filter(|(_, d)| now.duration_since(d.last_part) >= DOWNLOAD_STALL)
            .map(|(id, _)| *id)
            .collect();
        for blob_id in stalled {
            if let Some(d) = self.downloads.running.remove(&blob_id) {
                warn!("A download stalled: nothing of it came for {DOWNLOAD_STALL:?}");
                d.abandon();
                self.message_queue
                    .push(NetworkMessage::DownloadFailed { blob_id });
            }
        }
    }

    /// Upload a blob (spec §7): at once if no other is with the
    /// server, else when its turn comes (`upload_turns`).
    fn begin_blob_upload(
        &mut self,
        now: Instant,
        upload_id: u32,
        name: String,
        mime: String,
        data: Vec<u8>,
    ) {
        if u32::try_from(data.len()).is_err() {
            return;
        }
        let blob = QueuedBlob {
            upload_id,
            name,
            mime,
            data,
        };
        if let Some(blob) = self.blob_turns.ask(blob) {
            self.announce_blob(now, blob);
        }
    }

    /// Announce a blob whose turn it is: the server answers whether it
    /// needs the bytes, and `continue_blob_upload` sends them on one
    /// paced Media stream.
    ///
    /// The file is hashed on a worker first: hashing a large one here
    /// held this thread — voice included — for 25–100 ms (review
    /// 2026-10, P2-39). The announcement goes when the hash comes back
    /// ([`Self::blob_prepared`]).
    fn announce_blob(&mut self, now: Instant, blob: QueuedBlob) {
        let upload_id = blob.upload_id;
        let Some(tx) = self.self_tx.clone() else {
            let prep = BlobPrep::hash(blob);
            self.blob_prepared(now, prep);
            return;
        };
        self.preparing.insert(upload_id);
        let spawned = std::thread::Builder::new()
            .name("upload-prep".into())
            .spawn(move || {
                let _ = tx.send(NetworkControl::BlobPrepared(BlobPrep::hash(blob)));
            });
        if let Err(e) = spawned {
            warn!("Upload {upload_id} could not be prepared: {e}");
            self.preparing.remove(&upload_id);
            self.end_blob_turn(now, upload_id);
        }
    }

    /// A worker's result for an upload ([`BlobPrep`]): the announcement
    /// once it is hashed, the stream once its frames are built. Nothing
    /// if the upload was cancelled meanwhile (or belongs to a session
    /// before this one).
    fn blob_prepared(&mut self, now: Instant, prep: BlobPrep) {
        let upload_id = prep.upload_id();
        if self.self_tx.is_some() && !self.preparing.remove(&upload_id) {
            return;
        }
        match prep {
            BlobPrep::Hashed {
                upload_id,
                name,
                mime,
                blob_id,
                data,
            } => {
                // Checked when it was asked for.
                let size = u32::try_from(data.len()).unwrap_or(u32::MAX);
                self.send_control(
                    now,
                    &ClientMessage::UploadBegin {
                        upload_id,
                        name,
                        mime,
                        size,
                        sha256: blob_id,
                    },
                );
                self.pending_blobs
                    .insert(upload_id, PendingBlob { blob_id, data });
            }
            BlobPrep::Framed {
                upload_id,
                frames: None,
            } => {
                // Nothing will come of it: the next one need not wait.
                self.end_blob_turn(now, upload_id);
            }
            BlobPrep::Framed {
                upload_id,
                frames: Some(frames),
            } => match self.driver.send_media(now, self.server, frames) {
                Ok(id) => {
                    self.blob_uploads.insert(upload_id, id);
                    self.report_upload_progress();
                }
                Err(e) => {
                    warn!("Blob upload could not start: {e}");
                    self.end_blob_turn(now, upload_id);
                }
            },
        }
    }

    /// `upload_id` is over — stored, refused, already known, cancelled:
    /// if it was the one with the server, the next one waiting is
    /// announced.
    fn end_blob_turn(&mut self, now: Instant, upload_id: u32) {
        if let Some(next) = self.blob_turns.over(upload_id) {
            self.announce_blob(now, next);
        }
    }

    fn continue_blob_upload(&mut self, now: Instant, upload_id: u32, needed: bool) {
        let Some(pending) = self.pending_blobs.remove(&upload_id) else {
            return;
        };
        if !needed {
            // Known hash: the server's `UploadDone` will not come; the
            // announcement was the whole exchange.
            self.message_queue.push(NetworkMessage::UploadDone {
                upload_id,
                blob_id: pending.blob_id,
            });
            self.end_blob_turn(now, upload_id);
            return;
        }
        // Framed on a worker too: every chunk copied and encoded, the
        // whole file over again, was on this thread (P2-39).
        let Some(tx) = self.self_tx.clone() else {
            let prep = BlobPrep::frame(upload_id, &pending.data);
            self.blob_prepared(now, prep);
            return;
        };
        self.preparing.insert(upload_id);
        let spawned = std::thread::Builder::new()
            .name("upload-prep".into())
            .spawn(move || {
                let prep = BlobPrep::frame(upload_id, &pending.data);
                drop(pending);
                let _ = tx.send(NetworkControl::BlobPrepared(prep));
            });
        if let Err(e) = spawned {
            warn!("Upload {upload_id} could not be framed: {e}");
            self.preparing.remove(&upload_id);
            self.end_blob_turn(now, upload_id);
        }
    }

    /// Stop a blob upload: still waiting for its turn → never
    /// announced; not yet accepted → forgotten; in flight → its media
    /// stream is reset, so the server drops the partial. The next one
    /// waiting takes the turn (its announcement replaces this one on
    /// the server).
    fn cancel_blob_upload(&mut self, now: Instant, upload_id: u32) {
        if self.blob_turns.forget(upload_id) {
            return;
        }
        // A worker out for it: its result is dropped when it comes.
        self.preparing.remove(&upload_id);
        if self.pending_blobs.remove(&upload_id).is_none()
            && let Some(id) = self.blob_uploads.remove(&upload_id)
        {
            self.upload_pct.remove(&UploadKey::Blob(upload_id));
            let _ = self.driver.cancel_media(now, self.server, id);
        }
        self.end_blob_turn(now, upload_id);
    }

    /// Stop image `token`: its stream is reset if it is on its way
    /// (and the next one goes), or it leaves the queue.
    fn cancel_image(&mut self, now: Instant, token: u64) {
        if let Some((_, id)) = self.image_upload.take_if(|(t, _)| *t == token) {
            self.upload_pct.remove(&UploadKey::Image(token));
            let _ = self.driver.cancel_media(now, self.server, id);
            self.next_image(now);
        } else {
            self.image_queue.retain(|(t, _)| *t != token);
        }
    }

    pub fn send_speaking_status(&mut self, now: Instant, is_speaking: bool) {
        // Edge-triggered by the voice thread; dedupe defensively in case
        // the same state is ever delivered twice.
        if is_speaking == self.last_speaking_sent {
            return;
        }
        self.send_control(now, &ClientMessage::Speaking(is_speaking));
        self.last_speaking_sent = is_speaking;
    }

    /// Send one voice packet: a bare Opus frame (`flags == 0`) or a
    /// redundant audio bundle (`VOICE_FLAG_RED`). One datagram per audio
    /// packet — no bundling of *frames* here, no added latency (see
    /// `protocol::voice`); RED bundles carry copies of packets already
    /// sent, which costs bytes, not delay.
    pub fn send_voice_frame(
        &mut self,
        now: Instant,
        seq: u32,
        ts_48k: u32,
        flags: u8,
        payload: &[u8],
    ) {
        // Into one buffer kept for it: a packet was a new `Vec`, fifty
        // a second (review 2026-10, P3-41).
        if !pack_voice_into(&mut self.voice_buf, seq, ts_48k, flags, payload) {
            log::debug!(
                "Dropping voice packet seq={seq}: invalid size {} bytes",
                payload.len()
            );
            return;
        }
        if self
            .voice_sent
            .is_none_or(|at| now.duration_since(at) >= VOICE_RUN_GAP)
        {
            self.voice_since = Some(now);
        }
        self.voice_sent = Some(now);
        if let Err(e) = self
            .driver
            .send(now, self.server, Lane::Voice, &self.voice_buf)
        {
            log::debug!("voice packet seq={seq} not sent: {e}");
        }
    }

    /// Chunk and send an encoded H.264 frame. A keyframe opens a new
    /// group (spec §6.2) — the previous one is finished, or reset if
    /// the uplink still had bytes of it waiting. Delta frames ride the
    /// open group; with none open (nothing since the last reset) they
    /// are dropped, since without their keyframe they decode to noise.
    #[allow(clippy::too_many_arguments)]
    pub fn send_video_frame(
        &mut self,
        now: Instant,
        seq: u32,
        is_keyframe: bool,
        width: u16,
        height: u16,
        timestamp_ms: u32,
        data: &[u8],
    ) {
        self.video_sent = Some(now);
        if is_keyframe {
            self.driver.video_new_group(now, self.server, OWN_TRACK);
        }
        if !self.driver.video_group_open(self.server, OWN_TRACK) {
            if !self.video_no_group {
                // Counted in the sharer's summary line (abandoned groups).
                debug!(
                    "Video frame seq={seq} dropped: the current group was abandoned (uplink behind) — \
                     waiting for the next keyframe"
                );
                self.video_no_group = true;
            }
            return;
        }
        if self.video_no_group {
            debug!("Video resumed at keyframe seq={seq}");
            self.video_no_group = false;
        }

        // `pack_video_frame` refuses empty or oversize frames (past the
        // chunk format's 255 × 1080 B limit). The encoder's VBV keeps
        // frames well under it, but a misbehaving codec must not kill
        // the stream — drop the frame; the viewer sees a seq gap and
        // recovers via keyframe request.
        match pack_video_frame(seq, is_keyframe, width, height, timestamp_ms, data) {
            Some(chunks) => {
                for chunk in chunks {
                    let _ = self.driver.send(now, self.server, Lane::Video, &chunk);
                }
            }
            None => warn!(
                "Encoded frame seq={seq} not packable ({} bytes, max {}), dropping",
                data.len(),
                protocol::MAX_VIDEO_FRAME_BYTES,
            ),
        }
    }

    /// Send an encoded system audio (Opus stereo) packet.
    pub fn send_system_audio(
        &mut self,
        now: Instant,
        seq: u32,
        channels: u8,
        duration_ms: u16,
        opus: &[u8],
    ) {
        match pack_system_audio(seq, channels, duration_ms, opus) {
            Some(packet) => {
                let _ = self
                    .driver
                    .send(now, self.server, Lane::SystemAudio, &packet);
            }
            None => warn!(
                "System audio packet not packable ({} bytes), dropping",
                opus.len()
            ),
        }
    }

    /// One encoded frame of our camera, on its own uplink track (1.5):
    /// as [`Self::send_video_frame`], with its own group state.
    #[allow(clippy::too_many_arguments)]
    pub fn send_camera_frame(
        &mut self,
        now: Instant,
        seq: u32,
        is_keyframe: bool,
        width: u16,
        height: u16,
        timestamp_ms: u32,
        data: &[u8],
    ) {
        self.video_sent = Some(now);
        let track = protocol::recording::CAMERA_UPLINK_TRACK;
        if is_keyframe {
            self.driver.video_new_group(now, self.server, track);
        }
        if !self.driver.video_group_open(self.server, track) {
            self.camera_no_group = true;
            return;
        }
        if std::mem::take(&mut self.camera_no_group) {
            debug!("Camera resumed at keyframe seq={seq}");
        }
        match pack_video_frame(seq, is_keyframe, width, height, timestamp_ms, data) {
            Some(chunks) => {
                for chunk in chunks {
                    let _ = self.driver.send_video(now, self.server, track, &chunk);
                }
            }
            None => warn!(
                "Camera frame seq={seq} not packable ({} bytes), dropping",
                data.len()
            ),
        }
    }

    /// Our camera on: the room is told its size (frames follow).
    pub fn send_camera_start(&mut self, now: Instant, width: u16, height: u16) {
        self.camera_no_group = false;
        self.send_control(now, &ClientMessage::CameraStart { width, height });
    }

    /// Our camera off: close its group cleanly, then tell the room.
    pub fn send_camera_stop(&mut self, now: Instant) {
        self.driver
            .video_finish_group(now, self.server, protocol::recording::CAMERA_UPLINK_TRACK);
        self.send_control(now, &ClientMessage::CameraStop);
    }

    /// Stop sharing: close the open group cleanly, then tell the room.
    pub fn send_screen_share_stop(&mut self, now: Instant) {
        self.driver.video_finish_group(now, self.server, OWN_TRACK);
        self.video_no_group = false;
        self.send_control(now, &ClientMessage::ScreenShareStop);
    }

    pub fn send_unsubscribe_screen(&mut self, now: Instant, target_id: u64) {
        self.reassembler.forget_sender(target_id);
        // Not watched: not hidden either, or watching again later
        // starts black (P1-2).
        set_stream_hidden(target_id, false);
        self.send_control(now, &ClientMessage::UnsubscribeScreen { target_id });
    }

    /// Ask the server to relay a keyframe request to the user we're
    /// watching. Travels on the signal lane: reliable, but never queued
    /// behind chat or presence traffic.
    pub fn send_request_keyframe(&mut self, now: Instant, target_id: u64) {
        *self.keyframe_requests_sent.entry(target_id).or_insert(0) += 1;
        // A camera's stream id carries the camera bit: its keyframe is
        // asked for through the camera's own gate.
        let bit = protocol::recording::CAMERA_TRACK_BIT;
        if target_id & bit == 0 {
            self.send_control(now, &ClientMessage::RequestKeyframe { target_id });
        } else {
            self.send_control(
                now,
                &ClientMessage::RequestCameraKeyframe {
                    target_id: target_id & !bit,
                },
            );
        }
    }

    /// What the session produced this pass. The caller drains it and
    /// gives it back ([`Self::return_messages`]), so its room is reused:
    /// a fresh `Vec` every pass was an allocation per wake (review
    /// 2026-10, P3-41).
    fn poll_messages(&mut self) -> Vec<Routed> {
        std::mem::take(&mut self.message_queue.0)
    }

    /// The drained batch back, for its capacity.
    fn return_messages(&mut self, batch: Vec<Routed>) {
        if self.message_queue.0.is_empty() {
            self.message_queue.0 = batch;
        }
    }

    /// The session is over and its reason has been reported.
    pub fn is_closed(&self) -> bool {
        self.phase == Phase::Closed
    }

    /// Close the connection and push the close packet out.
    pub fn disconnect(&mut self) {
        let now = Instant::now();
        if self.phase != Phase::Closed {
            self.driver.video_finish_group(now, self.server, OWN_TRACK);
            self.driver.close(now, self.server, "bye");
            self.phase = Phase::Closed;
        }
        self.flush();
    }
}

/// Split `data` into one `Media` frame per [`protocol::IMAGE_CHUNK_BYTES`]
/// chunk, each an encoded `build` message. `upload_id` is per kind so
/// the server tells an image from a log.
fn chunk_upload(
    data: &[u8],
    upload_id: u32,
    build: impl Fn(u32, u32, u32, Vec<u8>) -> ClientMessage,
) -> Option<Vec<protocol::Bytes>> {
    let chunks: Vec<&[u8]> = data.chunks(protocol::IMAGE_CHUNK_BYTES).collect();
    if chunks.is_empty() {
        return None;
    }
    let count = u32::try_from(chunks.len()).ok()?;
    let mut frames = Vec::with_capacity(chunks.len());
    for (i, chunk) in chunks.into_iter().enumerate() {
        let index = u32::try_from(i).ok()?;
        let msg = build(upload_id, index, count, chunk.to_vec());
        let encoded = protocol::encode_client_message(&msg)?;
        frames.push(protocol::Bytes::from(encoded));
    }
    Some(frames)
}

// ════════════════════════════════════════════════════════════════════════
//  Network control messages (UI thread → network thread)
// ════════════════════════════════════════════════════════════════════════

/// The running voice engine's packet handles, which the voice thread
/// hands over at each start (review P1-5): received voice goes straight
/// into the engine, stamped at the socket read, and the encoder's
/// packets straight out — no hop through the voice thread either way.
pub struct VoiceLink {
    pub incoming: IncomingSender,
    pub outgoing: Receiver<AudioPacket>,
    /// A microphone test, or Settings' meter out of a voice room: our
    /// packets are dropped, not sent.
    pub testing: Arc<AtomicBool>,
    /// An engine started with no session (`VoiceControl::Start` without
    /// a client id): none of its packets is ever sent. Fixed for the
    /// link's life — a session brings a new engine and a new link — so
    /// what a microphone heard for a meter cannot follow the user into
    /// a room.
    pub local_only: bool,
}

impl std::fmt::Debug for VoiceLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceLink").finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub enum NetworkControl {
    Connect {
        addr: SocketAddr,
        nickname: String,
        /// The invite code for a first visit, if we have one.
        invite_code: Option<String>,
        /// The pinned server identity (`SHA256:…`); `None` = trust on
        /// first use. An unparsable value is treated as `None`.
        fingerprint: Option<String>,
        /// Our own identity key: the login.
        client_key: Arc<ClientKey>,
        /// Settings live next to the executable (telemetry).
        portable: bool,
    },
    /// Announce and, if the server wants it, send a blob. Ends in
    /// `NetworkMessage::UploadDone` / `UploadRejected`.
    UploadBlob {
        upload_id: u32,
        name: String,
        mime: String,
        data: Vec<u8>,
    },
    FetchBlob {
        blob_id: protocol::BlobId,
    },
    /// Stop an upload: forgotten if not yet accepted, the stream reset
    /// if the bytes are going. Nothing answers.
    CancelUpload {
        upload_id: u32,
    },
    /// An upload worker's result (internal: the network thread's own
    /// workers post it, `BlobPrep`).
    BlobPrepared(BlobPrep),
    /// Stop the image send in flight (the stream is reset).
    /// Stop the image with this token (`SendImage`).
    CancelImage {
        token: u64,
    },
    /// Stop a fetch: the partial is dropped and later chunks of this
    /// blob are ignored until it is asked for again.
    CancelFetch {
        blob_id: protocol::BlobId,
    },
    /// Fetch a blob of `size` bytes in streamed parts, written to
    /// `path` as they come (1.5). Ends in `DownloadDone` or
    /// `DownloadFailed`.
    DownloadBlob {
        blob_id: protocol::BlobId,
        size: u64,
        path: std::path::PathBuf,
    },
    /// Stop a streamed download: the server's stream ends and the
    /// partial file is deleted.
    CancelDownload {
        blob_id: protocol::BlobId,
    },
    /// A download-check worker's verdict (internal).
    DownloadChecked {
        blob_id: protocol::BlobId,
        path: std::path::PathBuf,
        ok: bool,
    },
    Disconnect,
    /// Send a message that needs nothing else from the network thread:
    /// an edit, a channel change, an admin command, a block. Each of
    /// these was a variant here restating the wire message field for
    /// field, and an arm passing it on (review P2-53).
    Send(ClientMessage),
    SendMessage(String),
    /// Send a chat image (encoded PNG; the UI caps it at
    /// `protocol::MAX_CHAT_IMAGE_BYTES` before it gets here).
    SendImage {
        token: u64,
        data: Vec<u8>,
    },
    /// Upload our log to the server (the tail, ≤ 2 MiB).
    SendLog(Vec<u8>),
    /// The voice engine started (`Some`) or stopped (`None`).
    VoiceLink(Option<VoiceLink>),
    SendSpeakingStatus(bool),

    // ── Voice channels ──────────────────────────────────────────────

    // ── Screen share ────────────────────────────────────────────────
    /// Signal that we stopped sharing.
    ScreenShareStop,
    /// Our camera's frames flow at this size (1.5).
    CameraStart {
        width: u16,
        height: u16,
    },
    /// Our camera closed.
    CameraStop,
    /// Request a fresh keyframe from the user we're watching
    /// (viewer → server → sharer).
    RequestKeyframe {
        target_id: u64,
    },
    /// Unsubscribe from a remote user's screen share stream.
    UnsubscribeScreen {
        target_id: u64,
    },

    // ── Telemetry (spec §9.1) ───────────────────────────────────────
    /// A notable moment, forwarded to the server immediately.
    TelemetryEvent(TelemetryEvent),
    /// Latest audio counters for the periodic sample.
    TelemetryAudio(AudioSample),
    /// Latest sharing counters (`None` when not sharing).
    TelemetrySharing(Option<SharingSample>),
    /// Latest per-stream viewing counters.
    TelemetryViewing(Vec<ViewingSample>),

    Shutdown,
}

// ════════════════════════════════════════════════════════════════════════
//  Network thread handle
// ════════════════════════════════════════════════════════════════════════

pub struct NetworkThreadHandle {
    pub tx: Sender<NetworkControl>,
    pub msg_rx: Receiver<NetworkMessage>,
    /// Joined by the frontend on shutdown (with a timeout).
    pub join_handle: Option<thread::JoinHandle<()>>,
}

impl NetworkThreadHandle {
    /// Spawn the network thread with pre-created channels.
    ///
    /// The caller creates channels externally so that `network_tx` can be
    /// shared with the voice thread before the network thread starts
    /// (resolving the circular dependency). `msg_tx` must be unbounded:
    /// the network thread never waits for the UI (review P1-16).
    ///
    /// # Panics
    /// If the OS refuses to create the thread.
    pub fn spawn(
        tx: Sender<NetworkControl>,
        inputs: NetworkInputs,
        msg_tx: Sender<NetworkMessage>,
        msg_rx: Receiver<NetworkMessage>,
        voice_tx: Sender<VoiceControl>,
        screen_tx: impl Into<ScreenTx>,
        wake: WakeFn,
    ) -> Self {
        let screen_tx = screen_tx.into();
        // The thread's own way back in, for its upload workers.
        let self_tx = tx.clone();
        let join_handle = thread::Builder::new()
            .name("client-network".into())
            .spawn(move || {
                run_network_loop(
                    &inputs.control,
                    &self_tx,
                    &inputs.media,
                    &msg_tx,
                    &voice_tx,
                    &screen_tx,
                    &wake,
                );
            })
            .expect("failed to spawn network thread");

        Self {
            tx,
            msg_rx,
            join_handle: Some(join_handle),
        }
    }

    /// Send shutdown and wait for the thread to exit.
    pub fn shutdown(&mut self) {
        let _ = self.tx.send(NetworkControl::Shutdown);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for NetworkThreadHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ── Thread loop ─────────────────────────────────────────────────────────

/// Handle one control message. Returns `false` when the loop should stop.
#[allow(clippy::too_many_lines)]
fn handle_control(
    ctrl: NetworkControl,
    client: &mut Option<NetworkClient>,
    voice: &mut Option<VoiceLink>,
    msg_tx: &Sender<NetworkMessage>,
    self_tx: &Sender<NetworkControl>,
    wake: &WakeFn,
) -> bool {
    let now = Instant::now();
    match ctrl {
        NetworkControl::Connect {
            addr,
            nickname,
            invite_code,
            fingerprint,
            client_key,
            portable,
        } => {
            // Replace any existing session cleanly first.
            if let Some(mut old) = client.take() {
                old.disconnect();
            }
            let pin = fingerprint.as_deref().and_then(|fp| {
                let parsed = fp.parse::<Fingerprint>().ok();
                if parsed.is_none() {
                    warn!("Ignoring unparsable server fingerprint '{fp}'");
                }
                parsed
            });
            match NetworkClient::connect(
                addr,
                &nickname,
                invite_code.as_deref(),
                pin,
                client_key,
                portable,
            ) {
                // Connected is announced once the server admits us.
                Ok(mut c) => {
                    c.self_tx = Some(self_tx.clone());
                    *client = Some(c);
                }
                Err(e) => {
                    msg_tx
                        .send(NetworkMessage::Disconnected {
                            kind: DisconnectKind::LocalError,
                            detail: e,
                        })
                        .ok();
                    wake();
                }
            }
        }
        NetworkControl::Disconnect => {
            if let Some(mut c) = client.take() {
                c.disconnect();
            }
            msg_tx
                .send(NetworkMessage::Disconnected {
                    kind: DisconnectKind::UserRequested,
                    detail: "user disconnected".into(),
                })
                .ok();
            wake();
        }
        // A message that needs nothing from this thread but sending.
        NetworkControl::Send(message) => {
            if let Some(c) = client {
                c.send_control(now, &message);
            }
        }
        NetworkControl::SendMessage(text) => {
            if let Some(c) = client {
                c.send_message(now, text);
            }
        }
        NetworkControl::SendImage { token, data } => {
            if let Some(c) = client {
                c.send_image(now, token, data);
            }
        }
        NetworkControl::UploadBlob {
            upload_id,
            name,
            mime,
            data,
        } => {
            if let Some(c) = client {
                c.begin_blob_upload(now, upload_id, name, mime, data);
            }
        }
        NetworkControl::CancelUpload { upload_id } => {
            if let Some(c) = client {
                c.cancel_blob_upload(now, upload_id);
            }
        }
        NetworkControl::BlobPrepared(prep) => {
            if let Some(c) = client {
                c.blob_prepared(now, prep);
            }
        }
        NetworkControl::DownloadBlob {
            blob_id,
            size,
            path,
        } => {
            if let Some(c) = client {
                c.begin_download(now, blob_id, size, &path);
            }
        }
        NetworkControl::CancelDownload { blob_id } => {
            if let Some(c) = client
                && let Some(d) = c.downloads.running.remove(&blob_id)
            {
                // Asked again from its end, the server's download reads
                // nothing more and ends: without this the rest of the
                // file came down for nothing (P1-23). Every server that
                // streams downloads answers it so.
                let offset = d.abandon();
                c.send_control(now, &ClientMessage::FetchBlobFrom { blob_id, offset });
            }
        }
        NetworkControl::DownloadChecked { blob_id, path, ok } => {
            let msg = if ok {
                NetworkMessage::DownloadDone { blob_id, path }
            } else {
                warn!("A download did not hash to its file; dropped");
                NetworkMessage::DownloadFailed { blob_id }
            };
            msg_tx.send(msg).ok();
            wake();
        }
        NetworkControl::CancelImage { token } => {
            if let Some(c) = client {
                c.cancel_image(now, token);
            }
        }
        NetworkControl::CancelFetch { blob_id } => {
            if let Some(c) = client {
                // The server stops sending it too: it went on to the
                // end, for nothing (review 2026-10, P3-44).
                if let Some(stream) = c.blob_streams.get(&blob_id).copied() {
                    c.driver.stop_media(now, c.server, stream);
                }
                c.forget_incoming_blob(&blob_id);
                c.ignored_blobs.insert(blob_id);
            }
        }
        NetworkControl::FetchBlob { blob_id } => {
            if let Some(c) = client {
                c.ignored_blobs.remove(&blob_id);
            }
            if let Some(c) = client {
                c.send_control(now, &ClientMessage::FetchBlob { blob_id });
            }
        }
        NetworkControl::SendLog(data) => {
            if let Some(c) = client {
                c.send_log(now, &data);
            }
        }
        NetworkControl::VoiceLink(link) => *voice = link,
        NetworkControl::SendSpeakingStatus(speaking) => {
            if let Some(c) = client {
                c.send_speaking_status(now, speaking);
            }
        }

        // ── Screen share controls ───────────────────────────────────
        NetworkControl::CameraStart { width, height } => {
            if let Some(c) = client {
                c.send_camera_start(now, width, height);
            }
        }
        NetworkControl::CameraStop => {
            if let Some(c) = client {
                c.send_camera_stop(now);
            }
        }
        NetworkControl::ScreenShareStop => {
            if let Some(c) = client {
                c.send_screen_share_stop(now);
            }
        }
        NetworkControl::RequestKeyframe { target_id } => {
            if let Some(c) = client {
                c.send_request_keyframe(now, target_id);
            }
        }
        NetworkControl::UnsubscribeScreen { target_id } => {
            if let Some(c) = client {
                c.send_unsubscribe_screen(now, target_id);
            }
        }

        NetworkControl::TelemetryEvent(event) => {
            if let Some(c) = client {
                c.send_event(now, event);
            }
        }
        NetworkControl::TelemetryAudio(sample) => {
            if let Some(c) = client {
                c.set_audio_sample(sample);
            }
        }
        NetworkControl::TelemetrySharing(sample) => {
            if let Some(c) = client {
                c.set_sharing_sample(sample);
            }
        }
        NetworkControl::TelemetryViewing(samples) => {
            if let Some(c) = client {
                c.set_viewing_samples(samples);
            }
        }

        NetworkControl::Shutdown => {
            if let Some(mut c) = client.take() {
                c.disconnect();
            }
            return false;
        }
    }
    true
}

/// The user lets this app send telemetry (Settings → General →
/// Privacy, 1.5): off, no sample and no event leaves, whatever the
/// server offers. Any thread.
static TELEMETRY_ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Allow or stop telemetry to every server, from now on.
pub fn set_telemetry_allowed(allowed: bool) {
    TELEMETRY_ALLOWED.store(allowed, Ordering::Relaxed);
}

fn telemetry_allowed() -> bool {
    TELEMETRY_ALLOWED.load(Ordering::Relaxed)
}

/// Whether anyone can see the app (`set_ui_visible`): what only feeds
/// the screen is not sent to it otherwise.
static UI_VISIBLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Streams whose viewer nobody can see (a minimized window): their
/// video goes no further than this thread. The screen thread dropped
/// it, after the hop and a copy (review 2026-10, P1-2). Their sound
/// still goes on.
static HIDDEN_STREAMS: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());
/// Any stream in [`HIDDEN_STREAMS`]: a frame looks at the list only then.
static ANY_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Stream `client_id`'s viewer went out of sight (`true`) or came back.
/// Any thread.
pub fn set_stream_hidden(client_id: u64, hidden: bool) {
    let Ok(mut list) = HIDDEN_STREAMS.lock() else {
        return;
    };
    list.retain(|id| *id != client_id);
    if hidden {
        list.push(client_id);
    }
    ANY_HIDDEN.store(!list.is_empty(), Ordering::Relaxed);
}

fn stream_hidden(client_id: u64) -> bool {
    ANY_HIDDEN.load(Ordering::Relaxed)
        && HIDDEN_STREAMS
            .lock()
            .is_ok_and(|list| list.contains(&client_id))
}

/// A new session: nothing of the old one's viewers is hidden. The list
/// is process-wide, and a sharer's next stream reuses their `client_id`
/// — minimized once, their picture was dropped here for the rest of the
/// run (review 2026-10-27, P1-2).
fn forget_hidden_streams() {
    if let Ok(mut list) = HIDDEN_STREAMS.lock() {
        list.clear();
    }
    ANY_HIDDEN.store(false, Ordering::Relaxed);
}

/// Streams whose sound this thread hands to the decoder itself: it went
/// through the screen thread, a wake there per 20 ms packet of every
/// watched stream (review 2026-10, P2-45). The screen thread adds a
/// stream when it starts its decoder and takes it out before the decoder
/// goes; until then packets go its way, which starts the decoder.
static STREAM_AUDIO: std::sync::Mutex<Vec<(u64, audio::stream::StreamAudioSender)>> =
    std::sync::Mutex::new(Vec::new());
/// Any stream in [`STREAM_AUDIO`].
static ANY_STREAM_AUDIO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Send stream `client_id`'s sound to `to` from now on, or (`None`)
/// through the screen thread again. Any thread.
pub(crate) fn route_stream_audio(client_id: u64, to: Option<audio::stream::StreamAudioSender>) {
    let Ok(mut list) = STREAM_AUDIO.lock() else {
        return;
    };
    list.retain(|(id, _)| *id != client_id);
    if let Some(to) = to {
        list.push((client_id, to));
    }
    ANY_STREAM_AUDIO.store(!list.is_empty(), Ordering::Relaxed);
}

/// Stream `client_id`'s sound: to its decoder if it runs, else to the
/// screen thread, which starts one.
fn route_stream_audio_packet(
    client_id: u64,
    packet: audio::stream::StreamAudioPacket,
    screen_tx: &ScreenTx,
) {
    if let Some(packet) = routed_stream_audio(client_id, packet) {
        let _ = screen_tx.try_send(ScreenControl::IncomingSystemAudio {
            client_id,
            seq: packet.seq,
            data: packet.data,
        });
    }
}

/// Hand `packet` to stream `client_id`'s decoder if it is routed here;
/// otherwise give it back. Sent under the lock, so once a route is
/// taken out nothing more reaches that decoder.
fn routed_stream_audio(
    client_id: u64,
    packet: audio::stream::StreamAudioPacket,
) -> Option<audio::stream::StreamAudioPacket> {
    if !ANY_STREAM_AUDIO.load(Ordering::Relaxed) {
        return Some(packet);
    }
    let Ok(list) = STREAM_AUDIO.lock() else {
        return Some(packet);
    };
    match list.iter().find(|(id, _)| *id == client_id) {
        Some((_, to)) => {
            to.send(packet);
            None
        }
        None => Some(packet),
    }
}

/// The app went off screen (a phone in the background) or came back.
/// Off screen the link stats are not handed to the UI: they were a wake
/// of its thread every two seconds to redraw a line nobody could see
/// (review P2-48). Any thread.
pub fn set_ui_visible(visible: bool) {
    UI_VISIBLE.store(visible, Ordering::Relaxed);
}

/// Events worth a warning, said once and then counted: at most a line
/// every [`Self::EVERY`], with how many there were since the last.
#[derive(Default)]
struct Tally {
    count: u32,
    said: Option<Instant>,
}

impl Tally {
    const EVERY: Duration = Duration::from_secs(5);

    /// One more. The count to report, when a line is due.
    fn note(&mut self, now: Instant) -> Option<u32> {
        self.count += 1;
        if self
            .said
            .is_some_and(|at| now.duration_since(at) < Self::EVERY)
        {
            return None;
        }
        self.said = Some(now);
        Some(std::mem::take(&mut self.count))
    }
}

/// Route one thing the session produced to whoever consumes it: media
/// and link feedback to the voice/screen threads (hot paths, bypassing
/// the app), everything else to the app.
fn route_message(
    msg: Routed,
    msg_tx: &Sender<NetworkMessage>,
    voice: Option<&VoiceLink>,
    voice_tx: &Sender<VoiceControl>,
    screen_tx: &ScreenTx,
    wake: &WakeFn,
    frames_dropped: &mut Tally,
) {
    let msg = match msg {
        Routed::Hot(hot) => {
            route_hot(hot, voice, voice_tx, screen_tx, frames_dropped);
            return;
        }
        Routed::App(msg) => msg,
    };
    match msg {
        // Screen share signaling → screen thread + app
        NetworkMessage::ScreenShareStarted {
            client_id,
            width,
            height,
            scope,
        } => {
            // The app tells the screen thread, on its own channel: a
            // `try_send` here could be dropped, and a viewer stayed open
            // on a frozen frame with its decoder (review 2026-10, P2-13).
            let _ = msg_tx.send(NetworkMessage::ScreenShareStarted {
                client_id,
                width,
                height,
                scope,
            });
            wake();
        }
        NetworkMessage::ScreenShareStopped { client_id } => {
            let _ = msg_tx.send(NetworkMessage::ScreenShareStopped { client_id });
            wake();
        }

        // Link stats → app (UI only): nothing to show them on while
        // the app is off screen.
        NetworkMessage::NetworkStats { .. } => {
            if UI_VISIBLE.load(Ordering::Relaxed) {
                let _ = msg_tx.send(msg);
                wake();
            }
        }

        // Everything else → app. These carry state (join / leave, init,
        // chat, mute states, denials, identity) — losing one desyncs
        // the UI until reconnect, so never `try_send`. The app's channel
        // is unbounded (review P1-16), so this never blocks the network
        // thread either; the app drains it every event-loop pass.
        other => {
            let _ = msg_tx.send(other);
            wake();
        }
    }
}

/// Media and link feedback, straight to the thread that uses them.
fn route_hot(
    hot: Hot,
    voice: Option<&VoiceLink>,
    voice_tx: &Sender<VoiceControl>,
    screen_tx: &ScreenTx,
    frames_dropped: &mut Tally,
) {
    match hot {
        // Voice → the engine, stamped here at the socket read (review
        // P1-5). No engine (it is starting, or stopped): dropped.
        Hot::VoiceData {
            client_id,
            seq,
            timestamp,
            data,
            red,
        } => {
            let payload_type = if red {
                PayloadType::Red
            } else {
                PayloadType::Opus
            };
            if let Some(link) = voice {
                let packet = AudioPacket::new_typed(seq, timestamp, client_id, payload_type, data);
                let _ = link.incoming.send(packet);
            }
        }

        // Video → screen thread
        Hot::VideoFrame {
            client_id,
            seq,
            is_keyframe,
            width,
            height,
            timestamp_ms,
            data,
        } => {
            // Nobody can see it: the screen thread would drop it, and
            // asks for a keyframe when the viewer is back.
            if stream_hidden(client_id) {
                return;
            }
            if let Err(e) = screen_tx.try_send(ScreenControl::IncomingVideoFrame {
                client_id,
                seq,
                is_keyframe,
                width,
                height,
                timestamp_ms,
                data,
            }) {
                // Once, then counted: a screen thread that is behind
                // drops every frame, and each was a line (review P3-15).
                log::debug!("Screen channel: dropped frame seq={seq} keyframe={is_keyframe}: {e}");
                if let Some(n) = frames_dropped.note(Instant::now()) {
                    warn!("The screen thread is behind: {n} video frame(s) dropped before it");
                }
            }
        }

        // System audio → its decoder, or the screen thread to start one
        Hot::SystemAudioData {
            client_id,
            seq,
            data,
        } => route_stream_audio_packet(
            client_id,
            audio::stream::StreamAudioPacket { data, seq },
            screen_tx,
        ),

        // Keyframe request from a viewer → screen thread
        Hot::KeyframeRequested { viewer_id } => {
            // The sharer's summary line counts these (review P3-15).
            debug!("Keyframe requested by viewer {viewer_id:#x}");
            let _ = screen_tx.try_send(ScreenControl::ForceKeyframe);
        }

        // The relay's account of our voice → voice thread: this is the
        // encoder's only loss input (spec §6.1). RTT lets its rate
        // controller tell congestion (loss + RTT inflation: send fewer
        // bytes) from random loss (add redundancy).
        Hot::VoiceReceiverReport {
            loss_pct,
            rtt_ms,
            exercised,
        } => {
            if exercised {
                let _ = voice_tx.try_send(VoiceControl::SetUplinkLoss(loss_pct));
            }
            let _ = voice_tx.try_send(VoiceControl::SetLinkRtt(rtt_ms));
        }

        // Our video uplink → screen thread (drives the bitrate ladder
        // while sharing).
        Hot::UplinkVideo {
            behind_pct,
            rtt_ms,
            kbps_up,
            groups_started,
            groups_reset,
            path_loss_pct,
        } => {
            let _ = screen_tx.try_send(ScreenControl::UplinkStats {
                loss_pct: behind_pct,
                rtt_ms,
                kbps_up,
                groups_started,
                groups_reset,
                path_loss_pct,
            });
        }

        // Viewer health for our stream → screen thread (sharer's stats)
        Hot::StreamHealth {
            worst_loss,
            worst_rtt_ms,
            viewers,
        } => {
            let _ = screen_tx.try_send(ScreenControl::StreamHealth {
                worst_loss,
                worst_rtt_ms,
                viewers,
            });
        }
    }
}

/// Our share's media on its way to the wire: what the screen thread
/// and the system-audio encoder hand the network thread. It has its
/// own bounded channel ([`MEDIA_QUEUE`]), filled by `try_send`, so a
/// burst of frames can drop frames but can never sit in front of the
/// UI's commands or make a sender wait (review P1-16).
#[derive(Debug)]
pub enum MediaOut {
    /// An encoded H.264 frame for the video lane.
    VideoFrame {
        seq: u32,
        is_keyframe: bool,
        width: u16,
        height: u16,
        /// Capture time, ms (wraps at u32; viewers unwrap it).
        timestamp_ms: u32,
        data: Vec<u8>,
    },
    /// An encoded H.264 frame of our camera (1.5), for its own track.
    CameraFrame {
        seq: u32,
        is_keyframe: bool,
        width: u16,
        height: u16,
        timestamp_ms: u32,
        data: Vec<u8>,
    },
    /// An Opus stereo system-audio packet for the system audio lane.
    SystemAudio {
        seq: u32,
        channels: u8,
        duration_ms: u16,
        data: Vec<u8>,
    },
}

/// What the network thread reads besides its socket: the commands, and
/// our share's media on its own bounded channel.
pub struct NetworkInputs {
    pub control: Receiver<NetworkControl>,
    pub media: Receiver<MediaOut>,
}

/// Slots in the outbound media channel: about 2 s of a 60 fps share
/// with its sound. A network thread that far behind is not going to
/// send those frames in time to matter.
pub const MEDIA_QUEUE: usize = 256;

/// Media handed to the transport in one loop pass before it flushes.
const MEDIA_BURST: usize = 64;

/// What woke the network loop.
enum Woke {
    Control(NetworkControl),
    /// A frame or a sound packet of our own share.
    Media(MediaOut),
    /// The voice encoder's next packet, or its channel closing with
    /// the engine.
    Voice(Result<AudioPacket, RecvError>),
    /// A datagram rang, a deadline came, or there was no waiting.
    Due,
    /// The media channel's senders are all gone.
    MediaGone,
    Gone,
}

#[allow(clippy::too_many_lines)] // one loop: wait, commands, media, voice, poll
fn run_network_loop(
    control_rx: &Receiver<NetworkControl>,
    self_tx: &Sender<NetworkControl>,
    media_rx: &Receiver<MediaOut>,
    msg_tx: &Sender<NetworkMessage>,
    voice_tx: &Sender<VoiceControl>,
    screen_tx: &ScreenTx,
    wake: &WakeFn,
) {
    let mut client: Option<NetworkClient> = None;
    let mut voice: Option<VoiceLink> = None;
    let no_voice = crossbeam_channel::never::<AudioPacket>();
    let no_inbound = crossbeam_channel::never::<()>();
    // The media channel, until its senders are gone: then one that never
    // delivers. A closed one is always ready, and the loop spun on it
    // (dev and test builds, where the screen thread can end first —
    // review 2026-10, P3-47).
    let mut media_rx = media_rx.clone();
    let mut frames_dropped = Tally::default();
    let mut running = true;

    while running {
        LOOP_PASSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // Block on what can have work for us: a command, our share's
        // next frame or sound packet (review P1-16), the voice encoder's
        // next packet (review P1-5), an arriving datagram through the inbound
        // wake (`inbound_wake.rs`). The timeout is `loop_wait`: until the
        // transport's next deadline or our own periodic stats, so acks,
        // keep-alives, video deadlines and the upload pacer are never
        // late and nothing ticks for nothing (review P1-2); 1 ms only
        // when nothing announces datagrams and the socket must be
        // polled. Disconnected there is no deadline, so no timeout.
        let outgoing = voice.as_ref().map_or(&no_voice, |v| &v.outgoing);
        let woke = match &mut client {
            Some(c) if c.has_backlog() => match control_rx.try_recv() {
                Ok(ctrl) => Woke::Control(ctrl),
                // Media waiting is picked up by the drain below.
                Err(TryRecvError::Empty) => Woke::Due,
                Err(TryRecvError::Disconnected) => Woke::Gone,
            },
            Some(c) => {
                let wait = c.loop_wait(Instant::now());
                let ready = c.inbound_ready();
                crossbeam_channel::select! {
                    recv(control_rx) -> msg => msg.map_or(Woke::Gone, Woke::Control),
                    recv(media_rx) -> media => media.map_or(Woke::MediaGone, Woke::Media),
                    recv(outgoing) -> packet => Woke::Voice(packet),
                    recv(ready.as_ref().unwrap_or(&no_inbound)) -> rang => {
                        if rang.is_ok() {
                            c.took_inbound();
                        } else {
                            c.lost_inbound();
                        }
                        Woke::Due
                    },
                    default(wait) => Woke::Due,
                }
            }
            // No session, nothing to send media on: what the screen
            // thread still queues is dropped as it comes.
            None => crossbeam_channel::select! {
                recv(control_rx) -> msg => msg.map_or(Woke::Gone, Woke::Control),
                recv(media_rx) -> media => media.map_or(Woke::MediaGone, Woke::Media),
                recv(outgoing) -> packet => Woke::Voice(packet),
            },
        };
        let woke = match woke {
            Woke::MediaGone => {
                media_rx = crossbeam_channel::never();
                Woke::Due
            }
            other => other,
        };

        // Commands first, whatever woke the loop: the screen thread
        // announces a share on the command channel before its first
        // frame goes on the media one, and that order must hold here.
        let mut first_media = None;
        match woke {
            Woke::Control(ctrl) => {
                if !handle_control(ctrl, &mut client, &mut voice, msg_tx, self_tx, wake) {
                    running = false;
                }
            }
            Woke::Media(media) => first_media = Some(media),
            Woke::Voice(Ok(packet)) => send_voice(client.as_mut(), voice.as_ref(), &packet),
            // The engine is gone; the voice thread says so too, or
            // hands over the next one.
            Woke::Voice(Err(RecvError)) => voice = None,
            // Taken care of above.
            Woke::Due | Woke::MediaGone => {}
            Woke::Gone => break,
        }
        // Drain a bounded burst of whatever else queued up.
        for _ in 0..63 {
            match control_rx.try_recv() {
                Ok(ctrl) => {
                    if !handle_control(ctrl, &mut client, &mut voice, msg_tx, self_tx, wake) {
                        running = false;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    running = false;
                    break;
                }
            }
        }
        let mut sent = 0;
        while let Some(media) = first_media.take().or_else(|| {
            (sent < MEDIA_BURST)
                .then(|| media_rx.try_recv().ok())
                .flatten()
        }) {
            sent += 1;
            send_media(client.as_mut(), media);
        }

        // Whatever else the encoder has queued, before the transport
        // flushes.
        if let Some(link) = &voice {
            loop {
                match link.outgoing.try_recv() {
                    Ok(packet) => send_voice(client.as_mut(), Some(link), &packet),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        voice = None;
                        break;
                    }
                }
            }
        }

        // Poll network
        if let Some(c) = &mut client {
            c.update();
            let mut batch = c.poll_messages();
            for msg in batch.drain(..) {
                route_message(
                    msg,
                    msg_tx,
                    voice.as_ref(),
                    voice_tx,
                    screen_tx,
                    wake,
                    &mut frames_dropped,
                );
            }
            c.return_messages(batch);
            if c.is_closed() {
                // The reason was already reported by the session.
                client = None;
            }
        }
    }
}

/// A frame or a sound packet of our share onto its lane; dropped when
/// there is no session.
fn send_media(client: Option<&mut NetworkClient>, media: MediaOut) {
    let Some(c) = client else {
        return;
    };
    let now = Instant::now();
    match media {
        MediaOut::VideoFrame {
            seq,
            is_keyframe,
            width,
            height,
            timestamp_ms,
            data,
        } => c.send_video_frame(now, seq, is_keyframe, width, height, timestamp_ms, &data),
        MediaOut::CameraFrame {
            seq,
            is_keyframe,
            width,
            height,
            timestamp_ms,
            data,
        } => c.send_camera_frame(now, seq, is_keyframe, width, height, timestamp_ms, &data),
        MediaOut::SystemAudio {
            seq,
            channels,
            duration_ms,
            data,
        } => c.send_system_audio(now, seq, channels, duration_ms, &data),
    }
}

/// One of our voice packets onto the wire, unless a microphone test
/// owns the engine, the engine was started for no session, or there
/// is no session. The packet's ssrc is not
/// sent: the server stamps the authenticated sender id on relay.
fn send_voice(client: Option<&mut NetworkClient>, link: Option<&VoiceLink>, packet: &AudioPacket) {
    let (Some(c), Some(link)) = (client, link) else {
        return;
    };
    if link.local_only || link.testing.load(Ordering::Relaxed) {
        return;
    }
    let flags = match packet.header.payload_type {
        PayloadType::Red => VOICE_FLAG_RED,
        PayloadType::Opus => 0,
    };
    c.send_voice_frame(
        Instant::now(),
        packet.header.seq,
        packet.header.timestamp,
        flags,
        &packet.opus_data,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `bytes` as relayed image chunks: (index, count, hash, chunk).
    fn relayed(bytes: &[u8]) -> Vec<(u32, u32, [u8; 32], Vec<u8>)> {
        let mut hasher = transport::sha256::Hasher::new();
        hasher.update(bytes);
        let hash = hasher.finish();
        let chunks: Vec<&[u8]> = bytes.chunks(protocol::IMAGE_CHUNK_BYTES).collect();
        let count = u32::try_from(chunks.len()).unwrap();
        chunks
            .into_iter()
            .enumerate()
            .map(|(i, c)| (u32::try_from(i).unwrap(), count, hash, c.to_vec()))
            .collect()
    }

    #[test]
    fn two_images_from_one_sender_interleaved_both_arrive() {
        let now = Instant::now();
        let a: Vec<u8> = (0..40_000u32).map(|i| (i % 251) as u8).collect();
        let b: Vec<u8> = (0..30_000u32).map(|i| (i % 241) as u8).collect();
        let (ca, cb) = (relayed(&a), relayed(&b));
        let mut images = RelayedImages::default();
        let mut whole = Vec::new();
        for i in 0..ca.len().max(cb.len()) {
            for chunks in [&ca, &cb] {
                if let Some((index, count, hash, data)) = chunks.get(i)
                    && let Some(image) = images
                        .accept(now, 7, *index, *count, *hash, data)
                        .expect("alive")
                {
                    whole.push(image);
                }
            }
        }
        whole.sort_by_key(Vec::len);
        assert_eq!(whole, vec![b, a]);
    }

    #[test]
    fn a_fifth_image_from_one_sender_pushes_out_the_stalest() {
        let start = Instant::now();
        let mut images = RelayedImages::default();
        let pictures: Vec<Vec<u8>> = (0..5u8).map(|n| vec![n; 40_000]).collect();
        for (n, picture) in pictures.iter().enumerate() {
            let (index, count, hash, data) = &relayed(picture)[0];
            let at = start + Duration::from_secs(n as u64);
            assert!(images
                .accept(at, 7, *index, *count, *hash, data)
                .unwrap()
                .is_none());
        }
        assert_eq!(images.0.len(), IMAGES_PER_SENDER);
        let first = relayed(&pictures[0]);
        assert!(!images.0.contains_key(&(7, first[0].2)), "the stalest went");
        // Another sender is not counted against this one.
        let (index, count, hash, data) = &relayed(&[9; 100])[0];
        assert!(images
            .accept(start, 8, *index, *count, *hash, data)
            .unwrap()
            .is_some());
        assert_eq!(images.0.len(), IMAGES_PER_SENDER);
        // Pruned from the last chunk: the newest stays a while longer.
        images.prune(start + IMAGE_PARTIAL_TTL + Duration::from_secs(2));
        assert_eq!(images.0.len(), 2);
    }

    fn audit(ids: std::ops::Range<u64>) -> protocol::AdminOutcome {
        protocol::AdminOutcome::Audit(
            ids.map(|id| protocol::AuditEntry {
                id,
                ts: id,
                actor: None,
                target: None,
                action: "test".to_string(),
                detail: None,
            })
            .collect(),
        )
    }

    /// Review P0-1: pages arrive before the result that closes them.
    #[test]
    fn admin_pages_are_joined_in_order_when_the_result_lands() {
        let mut pages = AdminPages::default();
        pages.hold(7, audit(0..3));
        // Another answer in between keeps its own rows.
        pages.hold(8, audit(100..101));
        pages.hold(7, audit(3..5));
        let mut result = Ok(audit(5..6));
        pages.close(7, &mut result);
        assert_eq!(result, Ok(audit(0..6)));
        let mut other = Ok(audit(101..102));
        pages.close(8, &mut other);
        assert_eq!(other, Ok(audit(100..102)));
        assert!(pages.held.is_empty());

        // An answer of one message is left as it came.
        let mut single = Ok(audit(0..2));
        pages.close(9, &mut single);
        assert_eq!(single, Ok(audit(0..2)));
    }

    #[test]
    fn answers_that_never_close_do_not_pile_up() {
        let mut pages = AdminPages::default();
        for id in 0..20 {
            pages.hold(id, audit(0..1));
        }
        assert_eq!(pages.held.len(), MAX_OPEN_ADMIN_ANSWERS);
        // The newest are the ones kept.
        assert!(pages.held.contains_key(&19));
        assert!(!pages.held.contains_key(&0));
    }

    #[test]
    fn a_refusal_drops_the_pages_and_a_flood_is_cut() {
        let mut pages = AdminPages::default();
        pages.hold(1, audit(0..3));
        let mut refused = Err(protocol::AdminError::NoPermission);
        pages.close(1, &mut refused);
        assert_eq!(refused, Err(protocol::AdminError::NoPermission));
        assert!(pages.held.is_empty());

        // Rows of another listing under the same id do not mix in.
        pages.hold(2, protocol::AdminOutcome::Invites(Vec::new()));
        let mut result = Ok(audit(0..1));
        pages.close(2, &mut result);
        assert_eq!(result, Ok(audit(0..1)));

        let cap = MAX_HELD_ADMIN_ROWS as u64;
        pages.hold(3, audit(0..cap));
        pages.hold(3, audit(cap..cap + 1));
        let mut result = Ok(audit(cap + 1..cap + 2));
        pages.close(3, &mut result);
        let Ok(joined) = result else {
            panic!("an answer");
        };
        assert_eq!(
            joined.rows(),
            MAX_HELD_ADMIN_ROWS + 1,
            "the page past the cap was dropped"
        );
    }

    fn whole(parts: &[&[u8]]) -> [u8; 32] {
        let mut hasher = transport::sha256::Hasher::new();
        for part in parts {
            hasher.update(part);
        }
        hasher.finish()
    }

    #[test]
    fn chunks_in_order_make_the_whole_and_it_is_checked() {
        let now = Instant::now();
        let parts: [&[u8]; 3] = [&[1; 100], &[2; 100], &[3; 7]];
        let mut r = Reassembly::new(3, whole(&parts), now, 0);
        assert!(matches!(r.push(0, 3, parts[0], 1000, now), Folded::More));
        assert_eq!(r.pct(), 33);
        assert!(matches!(r.push(1, 3, parts[1], 1000, now), Folded::More));
        let Folded::Whole(bytes) = r.push(2, 3, parts[2], 1000, now) else {
            panic!("the last chunk completes it");
        };
        assert_eq!(bytes, parts.concat());

        // The same chunks under another hash: refused at the end.
        let mut r = Reassembly::new(3, [0; 32], now, 0);
        let _ = r.push(0, 3, parts[0], 1000, now);
        let _ = r.push(1, 3, parts[1], 1000, now);
        assert!(matches!(
            r.push(2, 3, parts[2], 1000, now),
            Folded::Broken(_)
        ));
    }

    #[test]
    fn a_chunk_out_of_turn_or_past_the_cap_breaks_the_transfer() {
        let now = Instant::now();
        let mut r = Reassembly::new(3, [0; 32], now, 0);
        assert!(matches!(
            r.push(1, 3, &[1; 10], 1000, now),
            Folded::Broken(_)
        ));
        let mut r = Reassembly::new(3, [0; 32], now, 0);
        assert!(matches!(r.push(0, 3, &[1; 10], 1000, now), Folded::More));
        // The same chunk again (a second stream of the same file) is
        // passed over; a gap is the end.
        assert!(matches!(r.push(0, 3, &[1; 10], 1000, now), Folded::More));
        assert_eq!(r.bytes.len(), 10);
        assert!(matches!(
            r.push(2, 3, &[1; 10], 1000, now),
            Folded::Broken(_)
        ));
        let mut r = Reassembly::new(3, [0; 32], now, 0);
        assert!(matches!(
            r.push(0, 4, &[1; 10], 1000, now),
            Folded::Broken(_)
        ));
        let mut r = Reassembly::new(3, [0; 32], now, 0);
        assert!(matches!(r.push(0, 3, &[1; 600], 1000, now), Folded::More));
        assert!(matches!(
            r.push(1, 3, &[1; 600], 1000, now),
            Folded::Broken(_)
        ));
    }

    #[test]
    fn warnings_are_said_once_then_counted() {
        let t0 = Instant::now();
        let mut tally = Tally::default();
        assert_eq!(tally.note(t0), Some(1), "the first, at once");
        assert_eq!(tally.note(t0 + Duration::from_secs(1)), None);
        assert_eq!(tally.note(t0 + Duration::from_secs(2)), None);
        assert_eq!(
            tally.note(t0 + Tally::EVERY),
            Some(3),
            "the two in between and this one"
        );
    }
}
