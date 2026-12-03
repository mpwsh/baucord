//! Control-plane message types and their serialization.
//!
//! Messages are serialized with `postcard` (compact varint encoding) and
//! travel on the Control, Signal or Media lane — each variant knows its
//! own lane via [`ClientMessage::lane`] / [`ServerMessage::lane`], so
//! call sites can't misroute.
//!
//! **Compatibility policy** (see [`crate::features`]): a breaking change
//! bumps [`crate::ALPN`] and old peers are refused in the handshake. An
//! additive change is a *new message variant*, appended at the end of
//! its enum, sent only when the peer announced the matching feature bit.
//! Never add a field to an existing struct — postcard is positional.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::admin::{AdminCommand, AdminError, AdminOutcome, RestrictionKind};
use crate::lanes::Lane;
use crate::permissions::{Rank, RoleId};

/// Transport-assigned identity of a connection, valid for its lifetime.
/// The server assigns a random non-zero id at admission and every peer
/// learns it from [`ServerMessage::Welcome`] / [`ServerMessage::Init`].
pub type ClientId = u64;

/// Stable identity behind a display name: `SHA-256(client public key)`.
/// Not honored by a 1.0 server (Part C of the spec); always `None` in
/// [`ServerMessage::Welcome`] until the `IDENTITY` feature ships.
pub type UserId = [u8; 32];

/// Display string for the wire version, sent in `Hello` for the
/// server's logs (the ALPN already gates compatibility).
pub const CLIENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Upper bound for a serialized control message, both ways. Anything
/// larger is dropped before deserialization — a cheap guard against
/// hostile length games, independent of any transport-level buffer
/// bound — and refused at encode, so an oversized message fails where
/// it was built instead of vanishing at the peer.
///
/// 17 KiB, the size of one chunk of an upload plus its envelope. Until
/// 1.2.1 this constant said 64 KiB while both decoders checked the
/// image bound first, so 17 KiB was the real limit every shipped peer
/// enforces: a larger message (a history page, an admin list) was
/// dropped without a trace (review P0-1). Lists are fitted to
/// [`LIST_ITEMS_BUDGET`] by their senders ([`keep_prefix_that_fits`],
/// [`keep_suffix_that_fits`], [`split_to_fit`]).
pub const MAX_CONTROL_MESSAGE_BYTES: usize = MAX_IMAGE_MESSAGE_BYTES;

/// Room a list message keeps for everything but its items: the variant
/// tag, ids, flags and the length varints.
pub const LIST_ENVELOPE_BYTES: usize = 1024;

/// How many bytes the items of one list message may take.
pub const LIST_ITEMS_BUDGET: usize = MAX_CONTROL_MESSAGE_BYTES - LIST_ENVELOPE_BYTES;

/// Maximum payload of a chat image (PNG, JPEG, or animated GIF),
/// enforced on both ends: the sending client downscales/rejects until
/// it fits, and both reassembly paths refuse anything larger — so a
/// modified client can't spray relay memory. Sized for memes: static
/// images rarely approach this, animated GIFs do.
///
/// Images never travel as one wire message: they are sliced into
/// [`IMAGE_CHUNK_BYTES`] chunks and *paced* onto the wire (see
/// [`MEDIA_UPLOAD_PACE`] / server relay pacing), so bulk media never
/// floods the queues that voice shares — that flooding, not raw size,
/// is what breaks calls during uploads.
pub const MAX_CHAT_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// Upper bound for a serialized upload chunk (a chat image, a log, a
/// blob): one [`IMAGE_CHUNK_BYTES`] chunk plus headroom for the envelope
/// (postcard varints and ids are a handful of bytes). The same bound as
/// [`MAX_CONTROL_MESSAGE_BYTES`]: no message is larger.
pub const MAX_IMAGE_MESSAGE_BYTES: usize = IMAGE_CHUNK_BYTES + 1024;

/// Payload of one image chunk. Small on purpose: a voice packet that
/// lands mid-chunk waits at most `chunk / uplink_rate` behind it
/// (16 KiB at 5 Mbit/s ≈ 25 ms — inside what the jitter buffer
/// absorbs), where a whole 10 MiB message would park voice behind
/// seconds of queue.
pub const IMAGE_CHUNK_BYTES: usize = 16 * 1024;

/// Most chunks a single image may span (ceil of the size cap, plus one
/// for the remainder). Reassemblers refuse anything claiming more.
#[allow(clippy::cast_possible_truncation)] // 641 with current constants
pub const MAX_IMAGE_CHUNKS: u32 = (MAX_CHAT_IMAGE_BYTES / IMAGE_CHUNK_BYTES + 1) as u32;

/// The largest blob the wire carries (spec §7: `files.max_mb` is capped
/// here whatever the config says), and the chunks it spans.
pub const MAX_BLOB_BYTES: usize = 50 * 1024 * 1024;
/// Most chunks a blob may span: the ceiling of [`MAX_BLOB_BYTES`] in
/// [`IMAGE_CHUNK_BYTES`] pieces, plus one for the remainder. Reassemblers
/// refuse anything claiming more.
#[allow(clippy::cast_possible_truncation)] // 3201 with current constants
pub const MAX_BLOB_CHUNKS: u32 = (MAX_BLOB_BYTES / IMAGE_CHUNK_BYTES + 1) as u32;

/// Size cap for a "send my log" upload (§9.1) **[default]**.
pub const MAX_LOG_UPLOAD_BYTES: usize = 2 * 1024 * 1024;

/// Most chunks a log upload may span.
#[allow(clippy::cast_possible_truncation)] // 129 with current constants
pub const MAX_LOG_UPLOAD_CHUNKS: u32 = (MAX_LOG_UPLOAD_BYTES / IMAGE_CHUNK_BYTES + 1) as u32;

/// Client upload pacing for image chunks, bytes per second. Chosen to
/// sit under typical home uplinks so the router queue stays shallow
/// and voice never waits behind bulk: a 1 MiB image takes ~2 s, the
/// 10 MiB worst case ~20 s (with live progress in the UI).
pub const MEDIA_UPLOAD_PACE: usize = 512 * 1024;

// ── Shared payload types ────────────────────────────────────────────────

/// A text message attributed to a specific client.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    /// Server-assigned, unique for the server's lifetime (history,
    /// replies and reactions get a stable handle from day one).
    pub id: u64,
    /// Server wall clock, milliseconds since the Unix epoch.
    pub ts: u64,
    /// The author's session.
    pub client_id: ClientId,
    /// The text as typed, at most `limits.max_chat_bytes`.
    pub text: String,
}

/// Why the server refused a screen-share request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DenyReason {
    /// The server's concurrent-sharer cap is reached.
    ShareLimitReached,
    /// The stream already has the maximum number of viewers.
    ViewerLimitReached,
    /// The subscribe target is not currently sharing.
    NotSharing,
    /// The announced share dimensions were out of range.
    InvalidDimensions,
    /// The stream is channel-scoped and the viewer is in a different
    /// voice channel.
    NotInChannel,
    // ── 1.1 ─────────────────────────────────────────────────────────
    /// The user's roles do not allow it, or a restriction removed it.
    NotPermitted,
}

impl DenyReason {
    /// Human-readable form for UI display.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            DenyReason::ShareLimitReached => "the server's screen share limit is reached",
            DenyReason::ViewerLimitReached => "this stream is at its viewer limit",
            DenyReason::NotSharing => "that user is not sharing their screen",
            DenyReason::InvalidDimensions => "the share dimensions were rejected",
            DenyReason::NotInChannel => "this stream is only visible in its voice channel",
            DenyReason::NotPermitted => "you are not allowed to share here",
        }
    }
}

// ── Voice channels (rooms) ──────────────────────────────────────────────
//
// Not to be confused with transport lanes (`crate::lanes`):
// a voice channel is a server-defined *room* that scopes voice routing
// and (optionally) screen-share visibility. Rooms are static per server
// run, defined in server.yaml, and identified on the wire by their
// index in that list.

/// One voice channel (room) as announced to clients in
/// [`ServerMessage::Init`]. The password itself never crosses the wire
/// server→client — only the fact that one is required.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelInfo {
    /// Stable id for this server run: the index in the config list.
    pub id: u16,
    /// The name as the config or its creator spelled it.
    pub name: String,
    /// Whether [`ClientMessage::JoinChannel`] must carry a password.
    pub has_password: bool,
    /// Maximum members, `None` = unlimited. The default channel never
    /// has a limit (enforced by server config validation).
    pub user_limit: Option<u16>,
}

/// Who may see (and subscribe to) a screen share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShareScope {
    /// Only members of the sharer's current voice channel. The stream
    /// follows the sharer across channel moves.
    Channel,
    /// Every user on the server, regardless of voice channel.
    Everyone,
}

/// Why the server refused a [`ClientMessage::JoinChannel`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelDenyReason {
    /// The channel id does not exist on this server.
    NoSuchChannel,
    /// The channel requires a password and the supplied one was missing
    /// or wrong.
    WrongPassword,
    /// The channel is at its user limit.
    ChannelFull,
    // ── 1.1 ─────────────────────────────────────────────────────────
    /// The user's roles do not allow joining channels.
    NotPermitted,
}

impl ChannelDenyReason {
    /// Human-readable form for UI display.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            ChannelDenyReason::NoSuchChannel => "that channel does not exist",
            ChannelDenyReason::WrongPassword => "wrong channel password",
            ChannelDenyReason::ChannelFull => "the channel is full",
            ChannelDenyReason::NotPermitted => "you are not allowed to join channels",
        }
    }
}

// ── Admission ───────────────────────────────────────────────────────────

/// How the client asks to be let in (spec §3.2).
///
/// 1.0 had only the shared room password. 1.1 admits by device key: a
/// known key logs in with `Key`, a first visit presents an invite code
/// with `Invite`. `Shared` stays so a 1.0 client's `Hello` still
/// decodes — and is refused with [`RefusedReason::BadHello`], which
/// that client already renders as "update baucord".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Auth {
    /// The 1.0 room secret. Refused by a 1.1 server.
    Shared {
        /// The room password, if the room had one.
        password: Option<String>,
    },
    /// "You know this device": `Hello.client_key` is the login. Every
    /// visit after the first.
    Key,
    /// A first visit: `Hello.client_key` plus an invite code. The
    /// server creates the user, links the key and grants the code's
    /// role. A known key sending a code is logged in as `Key` and no
    /// use is burned.
    Invite {
        /// The code as typed; the server canonicalizes it.
        code: String,
    },
}

/// Proof that the client holds a stable Ed25519 identity key: the public
/// key and its signature over this TLS session's exporter value
/// (`export_keying_material("baucord-client-auth")`), so a replayed
/// `Hello` proves nothing on another session.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientKeyProof {
    /// The Ed25519 public key, raw.
    pub public_key: [u8; 32],
    /// 64-byte Ed25519 signature.
    pub signature: Vec<u8>,
}

/// Why a `Hello` without a valid invite needs one (spec §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NeedInviteReason {
    /// The server has never seen this key.
    UnknownKey,
    /// This key was unlinked from its user by an admin; it cannot
    /// found a second user. An admin has to re-link it.
    KeyRetired,
}

/// Why an invite code was not accepted (spec §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InviteInvalidReason {
    /// Its expiry has passed.
    Expired,
    /// An admin revoked it.
    Revoked,
    /// Its use cap is reached.
    Exhausted,
    /// No such code.
    Unknown,
}

/// Why admission was refused. Not `Copy`: a ban carries its reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RefusedReason {
    /// The shared password is missing or wrong (1.0 servers only).
    WrongPassword,
    /// `network.max_clients` reached.
    ServerFull,
    /// Too many failed admissions from this address recently.
    RateLimited,
    /// The `Hello` was malformed, arrived too late, or used the 1.0
    /// password variant against a 1.1 server.
    BadHello,
    // ── 1.1 (feature bit `INVITES`) ─────────────────────────────────
    /// Unknown (or retired) key and no invite code: the client shows
    /// the invite field.
    NeedInvite {
        /// Which: an unknown key, or a retired one.
        why: NeedInviteReason,
    },
    /// The code did not admit: the client says which and keeps the
    /// field.
    InviteInvalid {
        /// Which way the code failed.
        why: InviteInvalidReason,
    },
    /// The chosen name belongs to someone else: ask for another.
    NameInUse,
    /// A `server` restriction on the key, user or address. `until` is
    /// milliseconds since the Unix epoch; `None` is indefinite.
    Banned {
        /// When the ban ends; `None` for until lifted.
        until: Option<u64>,
        /// The reason the admin gave.
        reason: String,
    },
}

impl RefusedReason {
    /// Human-readable form for UI display.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            RefusedReason::WrongPassword => "wrong server password",
            RefusedReason::ServerFull => "the server is full",
            RefusedReason::RateLimited => "too many attempts — try again in a minute",
            RefusedReason::BadHello => "the server did not understand the handshake",
            RefusedReason::NeedInvite {
                why: NeedInviteReason::UnknownKey,
            } => "this server needs an invite code",
            RefusedReason::NeedInvite {
                why: NeedInviteReason::KeyRetired,
            } => "this device was removed from your user; ask an admin to re-link it",
            RefusedReason::InviteInvalid {
                why: InviteInvalidReason::Expired,
            } => "that invite code has expired",
            RefusedReason::InviteInvalid {
                why: InviteInvalidReason::Revoked,
            } => "that invite code was revoked",
            RefusedReason::InviteInvalid {
                why: InviteInvalidReason::Exhausted,
            } => "that invite code has been used up",
            RefusedReason::InviteInvalid {
                why: InviteInvalidReason::Unknown,
            } => "that invite code is not valid",
            RefusedReason::NameInUse => "that name is already in use",
            RefusedReason::Banned { .. } => "you are banned from this server",
        }
    }
}

// ── Telemetry (§9.1) ────────────────────────────────────────────────────
//
// The client's own view of its session, sent as data so the operator
// can line it up with the server's `link:` line for the same
// connection without asking anyone for a log file.

/// Client build and platform.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClientInfo {
    /// The app's version (`CARGO_PKG_VERSION`).
    pub version: String,
    /// The platform (`windows`, `macos`, `linux`, `android`, `ios`).
    pub os: String,
    /// The CPU architecture (`x86_64`, `aarch64`).
    pub arch: String,
    /// Settings live next to the executable (portable install).
    pub portable: bool,
}

/// Transport path statistics. `loss_pct` is *transport-level* (packets
/// the QUIC stack declared lost) and informational: it never steers a
/// media decision (spec §6.1).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
pub struct PathSample {
    /// Smoothed round-trip time to the server, milliseconds.
    pub rtt_ms: u32,
    /// Packets the QUIC stack declared lost, as a percentage of those sent.
    pub loss_pct: f32,
    /// The congestion window, bytes.
    pub cwnd: u64,
    /// Bytes sent and not yet acknowledged.
    pub bytes_in_flight: u64,
    /// Sending rate over the sample's window, kbit/s.
    pub kbps_up: f32,
    /// Receiving rate over the sample's window, kbit/s.
    pub kbps_down: f32,
    /// Datagrams dropped at send time (buffer full or too large).
    pub datagram_send_drops: u64,
    /// Times the transport reported `DatagramsBlocked`.
    pub datagrams_blocked: u64,
}

/// Audio encode / decode counters, all already computed for the local
/// `audio stats:` line.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AudioSample {
    // ── encode ──
    /// The Opus bitrate in force, bits per second.
    pub bitrate_bps: u32,
    /// Opus band as the ladder names it (`"wide"`, `"narrow"`, …).
    pub band: String,
    /// Milliseconds of audio per packet (20 or 40).
    pub frame_ms: u32,
    /// Whether a redundant copy of the previous frame rides in each packet.
    pub red: bool,
    /// The packet-loss hint given to the Opus encoder for in-band FEC, 0 to
    /// 100.
    pub fec_hint_pct: u32,
    /// The uplink loss the receiver reports, smoothed, as a percentage.
    pub smoothed_loss_pct: f32,
    /// The encoder transmitted enough packets in the last window for
    /// its receiver report to count (spec §6.1).
    pub exercised: bool,
    /// Voice packets sent this session.
    pub packets_sent: u64,
    /// The last Opus encode, microseconds.
    pub encode_us: u64,
    /// Capture glitches: discontinuities the OS reported plus ring
    /// overflows.
    pub input_overruns: u64,
    /// Playback underruns: times the output ran dry.
    pub output_underruns: u64,
    /// The capture device opened, by name.
    pub input_device: String,
    /// The playback device opened, by name.
    pub output_device: String,
    // ── decode ──
    /// Voice packets received this session.
    pub packets_received: u64,
    /// Voice packets that never arrived (by sequence gaps).
    pub packets_lost: u64,
    /// Packets recovered from in-band FEC in the following packet.
    pub fec_recoveries: u64,
    /// Packets recovered from a RED copy in a later packet.
    pub red_recoveries: u64,
    /// Frames the decoder had to make up (packet-loss concealment).
    pub plc_frames: u64,
    /// The jitter measured at the receiver, milliseconds.
    pub jitter_ms: u32,
    /// The jitter buffer's current target depth, milliseconds.
    pub jitter_target_ms: u32,
    /// The last Opus decode, microseconds.
    pub decode_us: u64,
}

/// Screen-share sender counters.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SharingSample {
    /// The preset the share runs at (`720p30`, `1080p60`, ...).
    pub preset: String,
    /// The rate ladder's rung as a percentage of the preset's bitrate.
    pub rung_pct: u32,
    /// Frames encoded per second over the sample's window.
    pub fps_encoded: f32,
    /// The frame-rate scale the pacer applied under distress, percent of
    /// the preset's.
    pub fps_scale_pct: u32,
    /// Keyframes the sharer forced (a new viewer, a stream restart).
    pub forced_keyframes: u64,
    /// Keyframes viewers asked for.
    pub keyframe_requests: u64,
    /// The encoder in use (`h264_nvenc`, `libx264`, ...).
    pub encoder: String,
    /// Groups the sharer reset because they fell behind the deadline.
    pub groups_reset: u64,
}

/// Screen-share viewer counters, one per watched stream.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ViewingSample {
    /// Whose stream this is.
    pub sharer: ClientId,
    /// Frames decoded and shown.
    pub frames_decoded: u64,
    /// Frames dropped before showing (late, or the viewer hidden).
    pub frames_dropped: u64,
    /// Keyframes this viewer asked the sharer for.
    pub keyframe_requests_sent: u64,
    /// The last decode, microseconds.
    pub decode_us: u64,
}

/// One periodic telemetry sample: every 10 s while connected, once a
/// minute while nothing moves (review 2026-10, P3-40).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TelemetrySample {
    /// The build and platform.
    pub client: ClientInfo,
    /// The transport path.
    pub path: PathSample,
    /// The voice engine's counters, when one is running.
    pub audio: Option<AudioSample>,
    /// The share's counters, while sharing.
    pub sharing: Option<SharingSample>,
    /// One entry per stream being watched.
    pub viewing: Vec<ViewingSample>,
}

/// A notable moment, sent immediately (a handful per session).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TelemetryEvent {
    // (Variants carry a `String` or two; the size spread is small.)
    /// The audio rate ladder moved.
    RateRungChanged {
        /// The rung now in force, 0 = the top.
        level: u32,
        /// The Opus bitrate at that rung, bits per second.
        bitrate_bps: u32,
        /// Whether redundancy is on at that rung.
        red: bool,
    },
    /// The server-identity prompt was shown to the user.
    IdentityPromptShown,
    /// An audio device changed or was restarted.
    DeviceChanged {
        /// What changed, as the engine logged it.
        description: String,
    },
    /// A burst of capture discontinuities.
    InputDiscontinuityBurst {
        /// Discontinuities in the burst.
        count: u64,
    },
    /// The transport reported send-buffer pressure.
    SendBufferPressure,
    /// A screen share started, with the preset and the encoder it opened
    /// on.
    ShareStarted {
        /// The preset (`720p30`, `1080p60`, ...).
        preset: String,
        /// The encoder it opened on.
        encoder: String,
    },
    /// The screen share ended.
    ShareStopped,
    /// The connection ended, as the client understood it.
    Disconnected {
        /// The reason, as shown to the user.
        reason: String,
    },
    // ── 1.5, sent only to a server with `features::CAMERA` ──────────
    /// Our camera went on: the device, how it was opened, the encoder.
    CameraStarted {
        /// The device's name as the system gives it ("HD Pro Webcam C920").
        camera: String,
        /// What it was opened at and the size sent ("1280x720 30 fps
        /// Nv12, sending 720p").
        mode: String,
        /// The encoder it opened on (`h264_videotoolbox`, ...).
        encoder: String,
    },
    /// Our camera went off.
    CameraStopped,
}

// ── Client → Server ─────────────────────────────────────────────────────

/// Which conversation a history request is about (spec §6). DMs are
/// 1.1.1; the variant exists so the shape does not change then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConvRef {
    /// The general chat.
    General,
    /// The direct-message conversation with this user.
    Dm(UserId),
}

/// One stored message (spec §6): authored by a user who may well be
/// offline, so it names the author rather than a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryMessage {
    /// The message's id, as `ChatMessage::id`.
    pub id: u64,
    /// Milliseconds since the Unix epoch.
    pub ts: u64,
    /// The author's account.
    pub user_id: UserId,
    /// The author's name of record at the time of sending.
    pub name: String,
    /// The text, as last edited.
    pub text: String,
    /// Whether the text was edited after it was sent.
    pub edited: bool,
}

/// Why a channel could not be created, edited or deleted (spec §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChannelUiDenyReason {
    /// A channel of that name exists already.
    NameTaken,
    /// The actor lacks the permission the change needs.
    NoPermission,
    /// Config channels belong to the file: rename yes, delete no.
    ConfigOwned,
    /// The creator already owns `user_channels.max_per_user`.
    Limit,
    /// No channel has that id.
    NoSuchChannel,
    /// A malformed request: empty name, absurd limit.
    Invalid,
}

impl ChannelUiDenyReason {
    /// Human-readable form for UI display.
    #[must_use]
    pub fn describe(&self) -> &'static str {
        match self {
            Self::NameTaken => "a channel with that name exists",
            Self::NoPermission => "you may not do that to this channel",
            Self::ConfigOwned => "that channel comes from the server's config file",
            Self::Limit => "you already own as many channels as allowed",
            Self::NoSuchChannel => "that channel does not exist",
            Self::Invalid => "that channel request was not valid",
        }
    }
}

/// A user-created channel's settings, sent whole on create and edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSpec {
    /// The channel's name (1 to 32 characters after trimming).
    pub name: String,
    /// A password newcomers must give to join; `None` for an open channel.
    pub password: Option<String>,
    /// At most this many people at once; `None` for no cap.
    pub user_limit: Option<u16>,
    /// Joinable from this role's rank up; `None` = everyone.
    pub min_role: Option<RoleId>,
    /// Kept when empty; otherwise deleted after
    /// `user_channels.temporary_after_min` empty.
    pub permanent: bool,
    /// Idle minutes before a member is moved to the AFK channel; `None`
    /// = the server default.
    pub afk_after_min: Option<u16>,
}

/// Messages sent from a client to the server.
// The variants' docs say what their fields are; a line per field would
// restate the names (`missing_docs` stays on for the variants' kin).
#[allow(missing_docs)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMessage {
    /// First message on the Control stream. The server answers with
    /// [`ServerMessage::Welcome`] followed by [`ServerMessage::Init`],
    /// or [`ServerMessage::Refused`] and closes.
    Hello {
        username: String,
        auth: Auth,
        /// Stable identity proof (Part C); a 1.0 server only logs it.
        client_key: Option<ClientKeyProof>,
        /// Capability bits ([`crate::features`]).
        features: u64,
        client_version: String,
    },

    /// Send a text chat message to the room.
    Chat(String),

    /// Our local speaking state changed (edge-triggered).
    Speaking(bool),

    /// Broadcast our mute/deafen state to other users. The server also
    /// uses `deafened` to stop relaying voice to us entirely.
    AudioState { muted: bool, deafened: bool },

    // ── Screen share signaling ──────────────────────────────────────
    /// We started sharing our screen. Dimensions are the quality preset
    /// bounds; per-frame actual dimensions travel in the video headers.
    /// `scope` decides who may see and subscribe to the stream.
    ScreenShareStart {
        width: u16,
        height: u16,
        scope: ShareScope,
    },

    /// We stopped sharing our screen.
    ScreenShareStop,

    /// Subscribe to another user's screen share stream.
    SubscribeScreen { target_id: ClientId },

    /// Unsubscribe from another user's screen share stream.
    UnsubscribeScreen { target_id: ClientId },

    /// Request a fresh keyframe from a sharer we are subscribed to
    /// (viewer → server → sharer). Travels on the signal channel so it
    /// can never queue behind chat.
    RequestKeyframe { target_id: ClientId },

    // ── Chat, continued ─────────────────────────────────────────────
    /// One slice of a chat image upload (PNG/JPEG/GIF, total ≤
    /// [`MAX_CHAT_IMAGE_BYTES`]). The client paces these onto the wire
    /// at [`MEDIA_UPLOAD_PACE`]; the server reassembles, validates,
    /// and relays the image re-chunked and paced per receiver. A new
    /// `upload_id` from the same client abandons any incomplete one.
    ChatImageChunk {
        /// Sender-scoped upload identifier (wrapping counter).
        upload_id: u32,
        /// 0-based chunk index.
        index: u32,
        /// Total chunks in this upload; constant across its chunks and
        /// bounded by [`MAX_IMAGE_CHUNKS`].
        count: u32,
        data: Vec<u8>,
    },

    // ── Voice channels ──────────────────────────────────────────────
    /// Move to another voice channel. `password` is required when the
    /// channel's [`ChannelInfo::has_password`] is set. The server
    /// answers with [`ServerMessage::UserMovedChannel`] (broadcast,
    /// including to us) or [`ServerMessage::JoinChannelDenied`].
    JoinChannel {
        channel_id: u16,
        password: Option<String>,
    },

    // ── Telemetry (feature bit `TELEMETRY`) ─────────────────────────
    /// Periodic sample of the client's own view (§9.1). Boxed: the
    /// sample is a few hundred bytes of counters and would otherwise
    /// size every `ClientMessage` on the hot path.
    Telemetry(Box<TelemetrySample>),
    /// A notable moment (§9.1).
    TelemetryEvent(TelemetryEvent),
    /// One slice of a "send my log to this server" upload; same
    /// chunking as images, size-capped by [`MAX_LOG_UPLOAD_BYTES`].
    LogUploadChunk {
        upload_id: u32,
        index: u32,
        count: u32,
        data: Vec<u8>,
    },

    // ── 1.1: invites (feature bit `INVITES`) ────────────────────────
    /// Mint an invite code (spec §3.1). Needs `CREATE_INVITES`. A
    /// member gets guest codes; `grants_role` other than guest needs
    /// `MANAGE_INVITES`, and admin codes only come from the CLI.
    /// Expiry longer than the default (24 h) also needs
    /// `MANAGE_INVITES`; the server clamps and reports what it minted.
    /// Answered with `InviteCreated` or `InviteDenied`.
    CreateInvite {
        /// `None` = guest.
        grants_role: Option<RoleId>,
        /// Seconds from now; `None` = the default.
        expires_secs: Option<u64>,
        /// `None` = unlimited.
        max_uses: Option<u32>,
    },

    // ── 1.1: administration (feature bit `ROLES`) ───────────────────
    /// An administrative action (spec §8), checked like any other
    /// message and audited by the server. Answered with `AdminResult`
    /// carrying the same `request_id`.
    Admin {
        request_id: u32,
        command: AdminCommand,
    },

    // ── 1.1: history (feature bit `HISTORY`) ────────────────────────
    /// Older messages: those with an id below `before` (`None` = the
    /// newest), at most `limit`. Answered with `History`, or
    /// `HistoryUnavailable` when the store cannot answer in time.
    FetchHistory {
        conv: ConvRef,
        before: Option<u64>,
        limit: u16,
    },
    /// Replace the text of your own message.
    EditMessage { msg_id: u64, text: String },
    /// Remove your own message.
    DeleteMessage { msg_id: u64 },

    // ── 1.1: channels from the UI (feature bit `CHANNELS_UI`) ───────
    /// Create a channel (needs `CREATE_CHANNELS`; spec §5).
    CreateChannel(ChannelSpec),
    /// Edit a channel you own (`MANAGE_OWN_CHANNELS`) or any
    /// (`MANAGE_CHANNELS`). A config channel accepts only a rename.
    EditChannel { channel_id: u16, spec: ChannelSpec },
    /// Delete a channel you own, or any with `MANAGE_CHANNELS`.
    DeleteChannel { channel_id: u16 },
    /// Send a member of your channel back to the default channel.
    ChannelKick { channel_id: u16, user_id: UserId },

    // ── 1.1.2: profiles (feature bit `PROFILES`, spec §7.1) ─────────
    /// How this user's name looks; sent right after `Session` on every
    /// connect and on every change. The server validates (contrast,
    /// the gold band, the avatar's size) and answers by broadcasting
    /// [`ServerMessage::ProfileUpdated`] or with
    /// [`ServerMessage::ProfileDenied`].
    SetProfile(Profile),
    /// A new name while connected. Checked like the name at `Hello`;
    /// answered by [`ServerMessage::UserRenamed`] to everyone, or
    /// [`ServerMessage::RenameDenied`].
    SetNickname { name: String },

    // ── 1.1.2: blobs (feature bit `BLOBS`, spec §7) ─────────────────
    /// Announce an upload. `sha256` lets a known blob be acknowledged
    /// without transfer. Until files land, only avatar-sized images
    /// (`avatars.max_kb`) are accepted.
    UploadBegin {
        upload_id: u32,
        name: String,
        mime: String,
        size: u32,
        sha256: BlobId,
    },
    /// One slice of the announced upload; same pacing and bounds as
    /// [`ClientMessage::ChatImageChunk`].
    UploadChunk {
        upload_id: u32,
        index: u32,
        count: u32,
        data: Vec<u8>,
    },
    /// Ask for a blob's bytes; they arrive as
    /// [`ServerMessage::BlobChunk`] on a Media stream, or
    /// [`ServerMessage::BlobMissing`].
    FetchBlob { blob_id: BlobId },

    // ── 1.1.1: direct messages (feature bit `DM`, spec §6) ──────────
    /// A message to one user. `client_ref` is the sender's own handle
    /// for the reply: [`ServerMessage::MessageAck`] once stored (and
    /// delivered if they are online) or [`ServerMessage::MessageFailed`].
    DirectMessage {
        to: UserId,
        text: String,
        client_ref: u32,
    },
    /// Everything up to `msg_id` in `conv` has been seen; the unread
    /// count in [`ServerMessage::Conversations`] starts after it.
    MarkRead { conv: ConvRef, msg_id: u64 },

    // ── 1.1.3: files in conversations (feature bit `FILES`, spec §7) ─
    /// Post an uploaded blob (yours, per [`ClientMessage::UploadBegin`]
    /// → [`ServerMessage::UploadDone`]) into a conversation. Answered
    /// with [`ServerMessage::MessageAck`] or
    /// [`ServerMessage::MessageFailed`] on `client_ref`, then delivered
    /// to everyone as [`ServerMessage::FileMessage`].
    SendFile {
        conv: ConvRef,
        blob_id: BlobId,
        client_ref: u32,
    },

    // ── 1.2: block, report, delete (feature bit `SAFETY`) ────────────
    /// Block `user` on this account, on every device, until
    /// [`ClientMessage::Unblock`]: their messages are hidden here,
    /// their voice and stream sound are not relayed to this user, and
    /// DMs between the two are refused. Answered with
    /// [`ServerMessage::Blocks`].
    Block { user: UserId },
    /// Lift a [`ClientMessage::Block`]. Answered with
    /// [`ServerMessage::Blocks`].
    Unblock { user: UserId },
    /// Report a message or a person to the server's moderators.
    /// `note` is optional free text (at most
    /// [`crate::safety::MAX_REPORT_NOTE_BYTES`]). Answered with
    /// [`ServerMessage::ReportAck`].
    Report {
        target: crate::safety::ReportTarget,
        reason: crate::safety::ReportReason,
        note: String,
    },
    /// Delete this account on this server, with everything it posted.
    /// Answered with [`ServerMessage::AccountDeleted`] (then the
    /// session ends) or [`ServerMessage::AccountDeleteRefused`].
    DeleteAccount,

    // ── 1.5: recording (feature bit `RECORDING`) ─────────────────────
    /// Start recording `channel_id` (needs `record`, and being in it).
    /// Answered by [`ServerMessage::RecordingStarted`] to everyone who
    /// sees the channel, or [`ServerMessage::RecordingDenied`].
    StartRecording { channel_id: u16 },
    /// Stop the recording in `channel_id` (needs `record`, from
    /// anywhere). Answered by [`ServerMessage::RecordingStopped`].
    StopRecording { channel_id: u16 },
    /// Older recordings of this user: those with an id below `before`
    /// (`None` = the newest). Answered with [`ServerMessage::Recordings`].
    FetchRecordings { before: Option<u64> },
    /// Take a recording off this user's list; others keep theirs.
    RemoveRecording { rec_id: u64 },
    /// Every recording up to `up_to` has been seen.
    MarkRecordingsSeen { up_to: u64 },

    // ── 1.5: large files (feature bit `LARGE_BLOBS`) ─────────────────
    /// The bytes of a blob from `offset` on, as
    /// [`ServerMessage::BlobPart`]s; resumable. For files over
    /// [`MAX_BLOB_BYTES`] (recordings), and any other.
    FetchBlobFrom { blob_id: BlobId, offset: u64 },

    // ── 1.5: cameras (feature bit `CAMERA`) ──────────────────────────
    /// Our camera is on: its groups ride the uplink track
    /// [`crate::recording::CAMERA_UPLINK_TRACK`]. Needs `camera`;
    /// seen by our channel only.
    CameraStart { width: u16, height: u16 },
    /// Our camera is off.
    CameraStop,
    /// Watch someone's camera (a tile on screen).
    SubscribeCamera { target_id: ClientId },
    /// Stop watching someone's camera.
    UnsubscribeCamera { target_id: ClientId },
    /// Ask a camera we watch for a fresh keyframe.
    RequestCameraKeyframe { target_id: ClientId },
}

impl ClientMessage {
    /// The lane this message must be sent on.
    #[must_use]
    pub fn lane(&self) -> Lane {
        match self {
            // Timely, tiny, must never queue behind chat; an upload's
            // announcement and a blob fetch ride here too (spec §7).
            ClientMessage::RequestKeyframe { .. }
            | ClientMessage::SubscribeScreen { .. }
            | ClientMessage::UnsubscribeScreen { .. }
            | ClientMessage::JoinChannel { .. }
            | ClientMessage::UploadBegin { .. }
            | ClientMessage::FetchBlob { .. }
            | ClientMessage::FetchBlobFrom { .. }
            | ClientMessage::SubscribeCamera { .. }
            | ClientMessage::UnsubscribeCamera { .. }
            | ClientMessage::RequestCameraKeyframe { .. } => Lane::Signal,
            // Bulk rides its own stream per upload.
            ClientMessage::ChatImageChunk { .. }
            | ClientMessage::LogUploadChunk { .. }
            | ClientMessage::UploadChunk { .. } => Lane::Media,
            // Everything else, named: a new variant does not compile
            // until its lane is chosen here.
            ClientMessage::Hello { .. }
            | ClientMessage::Chat(..)
            | ClientMessage::Speaking(..)
            | ClientMessage::AudioState { .. }
            | ClientMessage::ScreenShareStart { .. }
            | ClientMessage::ScreenShareStop
            | ClientMessage::Telemetry(..)
            | ClientMessage::TelemetryEvent(..)
            | ClientMessage::CreateInvite { .. }
            | ClientMessage::Admin { .. }
            | ClientMessage::FetchHistory { .. }
            | ClientMessage::EditMessage { .. }
            | ClientMessage::DeleteMessage { .. }
            | ClientMessage::CreateChannel(..)
            | ClientMessage::EditChannel { .. }
            | ClientMessage::DeleteChannel { .. }
            | ClientMessage::ChannelKick { .. }
            | ClientMessage::SetProfile(..)
            | ClientMessage::SetNickname { .. }
            | ClientMessage::DirectMessage { .. }
            | ClientMessage::MarkRead { .. }
            | ClientMessage::SendFile { .. }
            | ClientMessage::Block { .. }
            | ClientMessage::Unblock { .. }
            | ClientMessage::Report { .. }
            | ClientMessage::DeleteAccount
            | ClientMessage::StartRecording { .. }
            | ClientMessage::StopRecording { .. }
            | ClientMessage::FetchRecordings { .. }
            | ClientMessage::RemoveRecording { .. }
            | ClientMessage::MarkRecordingsSeen { .. }
            | ClientMessage::CameraStart { .. }
            | ClientMessage::CameraStop => Lane::Control,
        }
    }

    /// Whether this message is a media-upload chunk (rides a Media
    /// stream that the upload opens and finishes): what [`Self::lane`]
    /// puts on the Media lane.
    #[must_use]
    pub fn is_upload_chunk(&self) -> bool {
        self.lane() == Lane::Media
    }
}

// ── Server → Client ─────────────────────────────────────────────────────

/// Messages sent from the server to clients.
// As for `ClientMessage`: the variants' docs name their fields.
#[allow(missing_docs)]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMessage {
    /// Admission granted. Always followed by [`ServerMessage::Init`].
    Welcome {
        client_id: ClientId,
        /// Always `None` on a 1.0 server (Part C).
        user_id: Option<UserId>,
        /// The server's capability bits; the client uses the
        /// intersection with its own.
        features: u64,
    },

    /// Admission refused; the server closes the connection after this.
    Refused { reason: RefusedReason },

    /// Initialization payload for a newly connected client: the current
    /// user list, our authoritative client id, server name and greeting,
    /// plus the voice-channel roster: every channel this server defines
    /// and which channel each connected user (including us) is in.
    Init {
        usernames: HashMap<ClientId, String>,
        client_id: ClientId,
        server_name: String,
        greeting: String,
        channels: Vec<ChannelInfo>,
        memberships: HashMap<ClientId, u16>,
    },

    /// A new client connected (always into the default channel).
    UserJoined {
        client_id: ClientId,
        username: String,
        channel_id: u16,
    },

    /// A client disconnected.
    UserLeft { client_id: ClientId },

    /// A chat message from a client.
    Chat(ChatMessage),

    /// A client's speaking state changed.
    Speaking {
        client_id: ClientId,
        is_speaking: bool,
    },

    /// A client's mute/deafen state changed.
    AudioState {
        client_id: ClientId,
        muted: bool,
        deafened: bool,
    },

    // ── Screen share signaling ──────────────────────────────────────
    /// A client started sharing their screen. Channel-scoped shares are
    /// only announced to the sharer's channel; receiving this means the
    /// stream is watchable from where you are.
    ScreenShareStarted {
        client_id: ClientId,
        width: u16,
        height: u16,
        scope: ShareScope,
    },

    /// A client stopped sharing their screen — or, for channel-scoped
    /// streams, the stream became invisible to *you* (the sharer or you
    /// moved channels). Either way: clear the LIVE badge and close any
    /// viewer window for this stream.
    ScreenShareStopped { client_id: ClientId },

    /// The server refused our `ScreenShareStart`.
    ShareDenied { reason: DenyReason },

    /// The server refused our `SubscribeScreen`.
    SubscribeDenied {
        target_id: ClientId,
        reason: DenyReason,
    },

    /// A viewer needs a keyframe from us — force an IDR.
    /// Signal channel: must not queue behind chat.
    KeyframeRequested { viewer_id: ClientId },

    /// Periodic health report for a stream we are sharing, aggregated
    /// across our viewers. Drives sender-side rate adaptation.
    /// Signal channel; stale reports are harmless (newer overwrite).
    StreamHealth {
        /// Worst observed packet loss among viewers, 0.0–1.0.
        worst_loss: f32,
        /// Worst observed round-trip time among viewers, in ms.
        worst_rtt_ms: f32,
        /// Number of connected viewers.
        viewers: u16,
    },

    // ── Chat, continued ─────────────────────────────────────────────
    /// One slice of a relayed chat image. The server paces these per
    /// receiver so a big image never floods anyone's downlink queue —
    /// the receiving side of the same voice-protection scheme as
    /// [`ClientMessage::ChatImageChunk`].
    ChatImageChunk {
        /// The client whose image this is.
        client_id: ClientId,
        /// The sender's upload id — `(client_id, upload_id)` keys the
        /// receiver's reassembly.
        upload_id: u32,
        index: u32,
        count: u32,
        /// Server-assigned message id / timestamp, same as
        /// [`ChatMessage`] (repeated per chunk; postcard has no header).
        id: u64,
        ts: u64,
        /// SHA-256 of the complete image, so receivers can cache by
        /// content and a later blob store can dedup against them.
        hash: [u8; 32],
        data: Vec<u8>,
    },

    // ── Voice channels ──────────────────────────────────────────────
    /// A client moved to another voice channel. Broadcast to everyone
    /// including the mover — the UI treats the echo as authoritative
    /// for its own position (same contract as `Speaking`).
    UserMovedChannel {
        client_id: ClientId,
        channel_id: u16,
    },

    /// The server refused our `JoinChannel`.
    JoinChannelDenied {
        channel_id: u16,
        reason: ChannelDenyReason,
    },

    /// The server's channel list changed (hot-reloaded server.yaml).
    /// Carries the full new list *and* authoritative memberships —
    /// channel ids are list indexes, so a reload renumbers them and
    /// clients must resync wholesale rather than patch incrementally.
    ChannelListUpdated {
        channels: Vec<ChannelInfo>,
        memberships: HashMap<ClientId, u16>,
    },

    // ── Receiver report (spec §6.1) ─────────────────────────────────
    /// The relay's view of *this client's* voice over the last
    /// reporting interval: what its listeners actually miss, counted
    /// from the voice sequence numbers where the packets arrive. The
    /// only loss figure that may drive the audio rate ladder.
    VoiceReceiverReport {
        received: u32,
        expected: u32,
        lost: u32,
        late: u32,
        /// The server's path RTT to this client, ms.
        rtt_ms: u32,
    },

    // ── 1.1: sessions and invites (feature bit `INVITES`) ───────────
    /// Who this session is, right after `Welcome` (spec §10). The
    /// client renders what `permissions` allows; it never decides.
    Session {
        user_id: UserId,
        /// Bitset from [`crate::permissions`]: this user's roles
        /// unioned, minus active restrictions.
        permissions: u64,
        /// `false`: this server forgets roles, bans and invites when it
        /// restarts (spec §1.1). The client shows a standing notice.
        persistent: bool,
    },
    /// This session is over by the server's decision (spec §4.1). The
    /// connection closes 300 ms later; the client renders a final
    /// disconnect with the reason and does not auto-reconnect — except
    /// after `Replaced`, which is its own newer connection winning.
    Removed {
        kind: RemovedKind,
        reason: String,
        /// Display name of who did it; `server` for automatic ones.
        by: String,
    },
    /// Answer to `CreateInvite`.
    InviteCreated {
        code: String,
        grants_role: RoleId,
        /// Milliseconds since the Unix epoch; `None` = never.
        expires_at: Option<u64>,
        max_uses: Option<u32>,
    },
    /// `CreateInvite` was refused.
    InviteDenied { reason: InviteDenyReason },

    // ── 1.1: roles and moderation (feature bit `ROLES`) ─────────────
    /// Who a session is, for the roster: after each `UserJoined`, and
    /// once per user after `Init`. Roles come from the server's tables;
    /// no client asserts its own (spec §8).
    UserDetails {
        client_id: ClientId,
        user_id: UserId,
        roles: Vec<RoleId>,
        /// From xp (spec §9.1), when the server tracks progress.
        level: u16,
    },
    /// A restriction now applies to this session (spec §4.2): the UI
    /// shows it instead of letting the action fail silently. `until`
    /// in milliseconds since the Unix epoch; `None` = until lifted.
    Restricted {
        kind: RestrictionKind,
        until: Option<u64>,
        reason: String,
    },
    /// A restriction on this session ended (lifted, or ran out).
    RestrictionLifted { kind: RestrictionKind },
    /// The answer to `ClientMessage::Admin`.
    AdminResult {
        request_id: u32,
        result: Result<AdminOutcome, AdminError>,
    },

    // ── 1.1: history (feature bit `HISTORY`) ────────────────────────
    /// A page of messages, oldest first. Right after `Init` the last
    /// `history.replay` of the general chat arrive this way; `more`
    /// says an older page exists (`FetchHistory` with `before` = the
    /// first id here). A page is one message of at most
    /// [`MAX_CONTROL_MESSAGE_BYTES`]: the server keeps the newest rows
    /// that fit and says `more`.
    History {
        conv: ConvRef,
        messages: Vec<HistoryMessage>,
        more: bool,
    },
    /// The store could not answer in time (a stalled disk): the client
    /// keeps what it has and may retry after `retry_secs`.
    HistoryUnavailable { conv: ConvRef, retry_secs: u16 },
    /// A message's text changed (its author's edit, relayed to everyone who
    /// has it).
    MessageEdited { msg_id: u64, text: String },
    /// A message is gone (its author's or a moderator's doing); clients
    /// drop it from view.
    MessageDeleted { msg_id: u64 },
    /// Chat is rate limited (`limits.chat`); the message was dropped.
    ChatRateLimited { retry_ms: u32 },

    // ── 1.1: progress (feature bit `PROGRESS`) ──────────────────────
    /// Your xp crossed a level (spec §9.1).
    ProgressUpdate { xp: u64, level: u16 },

    // ── 1.1: channels from the UI (feature bit `CHANNELS_UI`) ───────
    /// What `ChannelInfo` cannot say, one per channel after `Init` and
    /// after every `ChannelListUpdated`. `stable_id` survives the
    /// renumbering a list change causes (0 for config channels).
    ChannelDetails {
        channel_id: u16,
        stable_id: u64,
        owner: Option<UserId>,
        min_role: Option<RoleId>,
        permanent: bool,
        afk_after_min: Option<u16>,
        is_afk: bool,
    },
    /// A create/edit/delete/kick was refused.
    ChannelDenied { reason: ChannelUiDenyReason },
    /// The server moved this session to the AFK channel after
    /// `after_min` idle minutes (spec §5).
    MovedIdle { after_min: u16 },

    // ── 1.1.2: profiles (feature bit `PROFILES`, spec §7.1) ─────────
    /// A session's profile, sent right after each `UserDetails` and as
    /// a batch after `Init` to sessions that negotiated `PROFILES`.
    UserProfile {
        client_id: ClientId,
        profile: Profile,
    },
    /// A profile changed (or was reset by an admin); everyone renders
    /// from it.
    ProfileUpdated { user_id: UserId, profile: Profile },
    /// The session's `SetProfile` was refused.
    ProfileDenied { reason: ProfileDenyReason },
    /// A session changed its name; every roster renames it.
    UserRenamed { client_id: ClientId, name: String },
    /// The session's `SetNickname` was refused; its name stands.
    RenameDenied { reason: RenameDenyReason },

    // ── 1.1.2: blobs (feature bit `BLOBS`, spec §7) ─────────────────
    /// `needed: false` = the server already has this hash; reference
    /// it, send nothing.
    UploadAccept { upload_id: u32, needed: bool },
    /// The upload is complete and stored; `blob_id` is what messages and
    /// profiles reference.
    UploadDone { upload_id: u32, blob_id: BlobId },
    /// The upload was refused, at its start or once whole; nothing was
    /// stored.
    UploadRejected {
        upload_id: u32,
        reason: UploadRejectReason,
    },
    /// One slice of a fetched blob, on a Media stream paced like an
    /// image relay; the client verifies the hash once whole.
    BlobChunk {
        blob_id: BlobId,
        index: u32,
        count: u32,
        data: Vec<u8>,
    },
    /// The blob a `FetchBlob` asked for is not on this server (evicted, or
    /// never there).
    BlobMissing { blob_id: BlobId },

    // ── 1.1.1: direct messages (feature bit `DM`, spec §6) ──────────
    /// A live DM from `from`; `msg.client_id` is their session.
    Direct { from: UserId, msg: ChatMessage },
    /// The sender's DM has its id: stored (with persistence) and
    /// delivered to every session of the recipient that is online.
    MessageAck { client_ref: u32, msg_id: u64 },
    /// The sender's DM was not delivered; `client_ref` says which one.
    MessageFailed {
        client_ref: u32,
        reason: DmFailReason,
    },
    /// The DM conversations this user has, with unread counts; sent
    /// after the general replay on join and after a change (a DM
    /// arrived while away, a mark moved).
    Conversations { dms: Vec<DmSummary> },

    // ── 1.1: progress, everyone's (feature bit `PROGRESS`) ──────────
    /// How far a session's user is (spec §9.1), for the profile card's
    /// bar: the whole roster to a newcomer after `Init`, the newcomer
    /// to everyone, and once a minute for whoever gained xp.
    /// `UserDetails` carries the level alone; this is the xp behind
    /// it, and `progress::xp_for_level` / `cost_of_level` turn the
    /// pair into a fraction.
    UserProgress {
        client_id: ClientId,
        xp: u64,
        level: u16,
    },

    // ── 1.1.3: files in conversations (feature bit `FILES`, spec §7) ─
    /// A file in `conv` — General or a DM — from `from`; `msg.text` is
    /// empty, the card draws from `attachment`. Sessions without the
    /// bit get a plain [`ServerMessage::Chat`] naming the file instead.
    FileMessage {
        conv: ConvRef,
        from: UserId,
        msg: ChatMessage,
        attachment: Attachment,
    },
    /// The attachments of a [`ServerMessage::History`] page, by message
    /// id, sent right after it (a file row's `text` is empty there).
    HistoryAttachments {
        conv: ConvRef,
        items: Vec<(u64, Attachment)>,
    },

    // ── 1.1.4: the audit as it happens (feature bit `ADMIN_FEED`) ────
    /// One audit line, the moment it is written, to sessions holding
    /// `ADMIN_CHANNEL` (spec §8). `entry.id` is 0: the store numbers
    /// rows later; `AuditLog` is the paged, numbered read.
    AuditLine { entry: crate::admin::AuditEntry },

    // ── 1.1.3: the role table (feature bit `ROLE_LIST`) ──────────────
    /// Every role the server has, in rank order: after `Session` on
    /// join, and to everyone when the table changes (a `server role`
    /// command). Custom roles have no built-in name; this is how a
    /// client shows "streamer" on the card and offers it in the menu.
    RoleList { roles: Vec<RoleInfo> },

    // ── 1.2: block, report, delete (feature bit `SAFETY`) ────────────
    /// Everyone this user has blocked: after `Session` on join, and to
    /// every session of the user after a `Block` or `Unblock`.
    Blocks {
        users: Vec<crate::safety::BlockedUser>,
    },
    /// The answer to a `Report`.
    ReportAck {
        result: Result<(), crate::safety::ReportRefusal>,
    },
    /// This session's account is gone (its own `DeleteAccount`); the
    /// session ends right after. The client forgets the server.
    AccountDeleted,
    /// The `DeleteAccount` was refused; the account stands.
    AccountDeleteRefused {
        reason: crate::safety::DeleteRefusal,
    },
    /// A general-chat message with its author's account: what a
    /// `SAFETY` session gets instead of [`ServerMessage::Chat`], so a
    /// message from someone in the lobby (whose `UserDetails` nobody
    /// gets) can still be reported and its author blocked.
    ChatFrom { from: UserId, msg: ChatMessage },
    /// Who wrote what this session is about to get, for authors it has
    /// no roster row for: someone in the lobby (whose join nobody saw)
    /// right before their post or DM, and whoever wrote a history page
    /// or is on the other end of a listed DM conversation right before
    /// that page or list. A name and a look, nothing about presence.
    /// `SAFETY` sessions (1.2).
    Authors { authors: Vec<AuthorInfo> },
    /// Rows of an admin listing that did not fit its `AdminResult`
    /// (1.2.1, feature bit `ADMIN_PAGES`). Sent *before* the result,
    /// in order, under the same request id: the result carries the
    /// last rows and closes the answer, so a client joins what it
    /// holds when the result lands and never shows half a list.
    AdminRows {
        request_id: u32,
        rows: crate::admin::AdminOutcome,
    },

    // ── 1.5: the channel timer (feature bit `CHANNEL_CLOCK`) ─────────
    /// How long `channel_id` has had someone in it, in milliseconds as
    /// of sending; `None` = empty. On each edge (first in, last out),
    /// and for every channel after `Init` and `ChannelListUpdated`.
    /// The client counts on from its own monotonic clock.
    ChannelClock {
        channel_id: u16,
        running_ms: Option<u64>,
    },

    // ── 1.5: recording (feature bit `RECORDING`) ─────────────────────
    /// `channel_id` is recording, for `elapsed_ms` so far: on start, and
    /// for each running recording after `Init` and `ChannelListUpdated`.
    RecordingStarted {
        channel_id: u16,
        rec_id: u64,
        elapsed_ms: u64,
        by: UserId,
        by_name: String,
    },
    /// The recording in `channel_id` ended. `by_name` is who stopped
    /// it, `None` when the server did.
    RecordingStopped {
        channel_id: u16,
        rec_id: u64,
        duration_ms: u64,
        reason: crate::recording::RecordingStopReason,
        by_name: Option<String>,
    },
    /// A `StartRecording` or `StopRecording` was refused.
    RecordingDenied {
        channel_id: u16,
        reason: crate::recording::RecordingDenyReason,
    },
    /// A recording this user was in is ready: a message from Server.
    RecordingReady {
        item: crate::recording::RecordingItem,
    },
    /// This user's recordings, newest first: after `Session`, and in
    /// answer to `FetchRecordings`. `more`: older ones exist.
    Recordings {
        items: Vec<crate::recording::RecordingItem>,
        more: bool,
    },

    // ── 1.5: large files (feature bit `LARGE_BLOBS`) ─────────────────
    /// One piece of a blob fetched with `FetchBlobFrom`, on a Media
    /// stream paced like `BlobChunk`. `total` is the blob's size; the
    /// last piece ends there. The client checks the SHA-256 at the end.
    BlobPart {
        blob_id: BlobId,
        offset: u64,
        total: u64,
        data: Vec<u8>,
    },

    // ── 1.5: cameras (feature bit `CAMERA`) ──────────────────────────
    /// Someone in our channel turned their camera on. Its groups reach
    /// a subscriber on the track `client_id | CAMERA_TRACK_BIT`.
    CameraStarted {
        client_id: ClientId,
        width: u16,
        height: u16,
    },
    /// A camera went off, or out of our view (a channel move).
    CameraStopped { client_id: ClientId },
    /// A `CameraStart` (`target_id: None`) or `SubscribeCamera` was
    /// refused.
    CameraDenied {
        target_id: Option<ClientId>,
        reason: DenyReason,
    },
    /// A viewer needs a keyframe from our camera.
    CameraKeyframeRequested { viewer_id: ClientId },
    /// Our camera's viewers, as `StreamHealth` is for a share.
    CameraHealth {
        worst_loss: f32,
        worst_rtt_ms: f32,
        viewers: u16,
    },

    // ── 1.5: the Messages inbox (feature bit `DM_PREVIEW`) ───────────
    /// Right after `Conversations`: the newest line of each, for the
    /// inbox's second line.
    ConversationPreviews { previews: Vec<DmPreview> },

    // ── 1.6.0: transcripts (feature bit `TRANSCRIPTS`) ──────────────
    /// A recording's transcript, from Server: when it is written (after
    /// `RecordingReady`, maybe long after), and for each recording
    /// listed in `Recordings` that has one, right after it. Only to the
    /// recording's people, who alone may fetch these files.
    RecordingTranscript {
        rec_id: u64,
        files: Vec<crate::recording::TranscriptFile>,
    },
}

/// Why a DM was not sent (spec §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DmFailReason {
    /// No store, and the recipient is not online to take it live.
    Offline,
    /// A guest on either end, or a `dm` restriction on the sender.
    NoPermission,
    /// No such user.
    NoSuchUser,
    /// The store did not confirm within the deadline; nothing was
    /// delivered.
    Store,
    // 1.1.3 (only to sessions with `FILES`):
    /// `SendFile` named a blob the server does not have, or one that
    /// is not yours.
    NoSuchBlob,
    // 1.2 (only to sessions with `SAFETY`; others get `NoPermission`):
    /// The recipient cannot take messages from the sender. Said the
    /// same way whichever side blocked the other.
    Unavailable,
}

impl DmFailReason {
    /// The reason as a sentence for the chat line.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::Offline => "they are offline and this server does not keep messages",
            Self::NoPermission => "direct messages are for members",
            Self::NoSuchUser => "no such user",
            Self::Store => "the server could not store the message; try again",
            Self::NoSuchBlob => "the file is not on the server",
            Self::Unavailable => "they cannot get messages from you",
        }
    }
}

/// A file posted into a conversation (spec §7): the blob and what the
/// card shows. `mime` is what the server sniffed; the name is
/// sanitized for display and never a path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    /// The blob's identity: the SHA-256 of its bytes.
    pub blob_id: BlobId,
    /// The file name as uploaded, made safe to save.
    pub name: String,
    /// The MIME type as declared and sniffed.
    pub mime: String,
    /// The size in bytes.
    pub size: u32,
}

/// One role as the table has it (spec §4), for clients to name what
/// `UserDetails.roles` carries by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleInfo {
    /// The role's id, as `UserDetails::roles` carries it.
    pub id: RoleId,
    /// The role's name: a built-in's, or the custom name.
    pub name: String,
    /// Where the role stands for `min_role` gates.
    pub rank: Rank,
    /// The permission bits the role grants (`permissions::*`).
    pub permissions: u64,
    /// Whether it is one of the four built-in roles (which cannot be
    /// deleted).
    pub builtin: bool,
    /// A glyph from `permissions::ROLE_ICONS`, or `""`.
    pub icon: String,
    /// An RGB name-style color for the badge and the card, 0 = none.
    pub color: u32,
}

/// One DM conversation as the list shows it (spec §6).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmSummary {
    /// The other party.
    pub user_id: UserId,
    /// Their name of record.
    pub name: String,
    /// Messages from them not yet read here.
    pub unread: u32,
    /// The newest message's `ts`, milliseconds since the Unix epoch.
    pub last_ts: u64,
    /// The newest message's id (the client's paging cursor).
    pub last_msg_id: u64,
}

/// The newest line of one DM conversation (1.5,
/// [`ServerMessage::ConversationPreviews`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DmPreview {
    /// The other party, as in [`DmSummary::user_id`].
    pub user_id: UserId,
    /// We wrote it.
    pub mine: bool,
    /// Its text on one line, cut to [`DM_PREVIEW_CHARS`]; a file's
    /// name when it is a file.
    pub text: String,
}

/// How much of a line [`DmPreview::text`] carries, in characters.
pub const DM_PREVIEW_CHARS: usize = 100;

/// One author in [`ServerMessage::Authors`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorInfo {
    /// The author's account.
    pub user_id: UserId,
    /// Their session, when the post they wrote is arriving live (its
    /// `client_id` names no one the receiver was told about); `None`
    /// for history and conversation lists.
    pub client_id: Option<ClientId>,
    /// Their name of record now.
    pub name: String,
    /// How the author's name is drawn, and their picture.
    pub profile: Profile,
}

/// The SHA-256 of a blob's bytes: its identity everywhere (spec §7).
pub type BlobId = [u8; 32];

/// How a name is drawn (spec §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NameStyle {
    /// The regular weight.
    #[default]
    Normal,
    /// Bold.
    Bold,
    /// Italic.
    Italic,
}

/// How a user's name looks, and their picture (spec §7.1). Kept on
/// the user row, so it follows the key across visits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Profile {
    /// `0xRRGGBB`; `None` = the client's default name color.
    pub name_color: Option<u32>,
    /// How the name is drawn.
    pub name_style: NameStyle,
    /// A 128×128 PNG/JPEG/WebP blob the client uploaded.
    pub avatar: Option<BlobId>,
}

/// Why `SetProfile` was refused (spec §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileDenyReason {
    /// The gold band (hue 38°–65°, saturation ≥ 0.35) without `ADMIN`.
    ReservedColor,
    /// Under 3:1 against the chat background.
    LowContrast,
    /// One change per 30 s.
    RateLimited,
    /// An admin reset it with `lock`; a `profile` restriction stands.
    Locked,
    /// The avatar is not a blob the server holds, or not an image of
    /// the allowed size.
    BadAvatar,
}

impl ProfileDenyReason {
    /// The reason as a sentence for the chat line.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::ReservedColor => "gold is reserved for admins",
            Self::LowContrast => "that color does not read on the chat background",
            Self::RateLimited => "one profile change every 30 seconds",
            Self::Locked => "an admin locked your profile",
            Self::BadAvatar => "the server does not have that picture",
        }
    }
}

/// Why `SetNickname` was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RenameDenyReason {
    /// Someone online has it, or a guest asked for an offline
    /// member's name.
    Taken,
    /// Empty after sanitizing.
    Invalid,
    /// One rename per 30 s.
    RateLimited,
}

impl RenameDenyReason {
    /// The reason as a sentence for the chat line.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::Taken => "that name is in use",
            Self::Invalid => "that name is empty",
            Self::RateLimited => "one rename every 30 seconds",
        }
    }
}

/// Why `UploadBegin` or the finished upload was refused (spec §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UploadRejectReason {
    /// Larger than the server's cap for this kind of upload.
    TooLarge,
    /// Not PNG/JPEG/WebP (declared or sniffed).
    BadType,
    /// The bytes do not hash to what `UploadBegin` said.
    HashMismatch,
    /// A second upload before the first finished, or chunks for an
    /// upload never announced.
    NotAnnounced,
    /// The server is not storing blobs at the moment (its blob store
    /// is full, or the upload kind is not enabled yet).
    Refused,
    // 1.1.3 (only to sessions with `FILES`):
    /// Over `files.per_user_daily_mb` for today.
    Quota,
    /// The blob store is at `files.total_cap_gb` with nothing to evict.
    Full,
    /// No `UPLOAD` permission (guests), or files are not kept here.
    NoPermission,
}

impl UploadRejectReason {
    /// The reason as a sentence for the chat line.
    #[must_use]
    pub fn describe(self) -> &'static str {
        match self {
            Self::TooLarge => "the file is larger than this server allows",
            Self::BadType => "only PNG, JPEG and WebP images are accepted",
            Self::HashMismatch => "the upload did not match its announced hash",
            Self::NotAnnounced => "the upload was not announced first",
            Self::Refused => "the server refused the upload",
            Self::Quota => "you have uploaded your daily allowance",
            Self::Full => "the server's file store is full",
            Self::NoPermission => "you may not upload files here",
        }
    }
}

/// Why a session was ended (spec §4.1).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RemovedKind {
    /// Access unchanged; rejoining is one click.
    Disconnected,
    /// Access revoked until an admin lifts it.
    Kicked,
    /// Access revoked and the key and address blocked; `until` in
    /// milliseconds since the Unix epoch, `None` = indefinite.
    Banned {
        /// When the ban ends, milliseconds since the Unix epoch; `None`
        /// for until lifted.
        until: Option<u64>,
    },
    /// The same user signed in from a newer connection (auto-reconnect
    /// after a blackout); this older session yields.
    Replaced,
}

/// Why `CreateInvite` was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InviteDenyReason {
    /// No `CREATE_INVITES`, or no `MANAGE_INVITES` for that role.
    NoPermission,
    /// No such role, or a role that codes may not grant (admin).
    RoleNotAllowed,
}

impl ServerMessage {
    /// The lane this message must be sent on.
    #[must_use]
    pub fn lane(&self) -> Lane {
        match self {
            ServerMessage::ChatImageChunk { .. }
            | ServerMessage::BlobChunk { .. }
            | ServerMessage::BlobPart { .. } => Lane::Media,
            ServerMessage::KeyframeRequested { .. }
            | ServerMessage::StreamHealth { .. }
            | ServerMessage::CameraKeyframeRequested { .. }
            | ServerMessage::CameraHealth { .. }
            | ServerMessage::UploadAccept { .. }
            | ServerMessage::UploadDone { .. }
            | ServerMessage::UploadRejected { .. }
            | ServerMessage::BlobMissing { .. } => Lane::Signal,
            // Everything else, named: a new variant does not compile
            // until its lane is chosen here.
            ServerMessage::Welcome { .. }
            | ServerMessage::Refused { .. }
            | ServerMessage::Init { .. }
            | ServerMessage::UserJoined { .. }
            | ServerMessage::UserLeft { .. }
            | ServerMessage::Chat(..)
            | ServerMessage::Speaking { .. }
            | ServerMessage::AudioState { .. }
            | ServerMessage::ScreenShareStarted { .. }
            | ServerMessage::ScreenShareStopped { .. }
            | ServerMessage::ShareDenied { .. }
            | ServerMessage::SubscribeDenied { .. }
            | ServerMessage::UserMovedChannel { .. }
            | ServerMessage::JoinChannelDenied { .. }
            | ServerMessage::ChannelListUpdated { .. }
            | ServerMessage::VoiceReceiverReport { .. }
            | ServerMessage::Session { .. }
            | ServerMessage::Removed { .. }
            | ServerMessage::InviteCreated { .. }
            | ServerMessage::InviteDenied { .. }
            | ServerMessage::UserDetails { .. }
            | ServerMessage::Restricted { .. }
            | ServerMessage::RestrictionLifted { .. }
            | ServerMessage::AdminResult { .. }
            | ServerMessage::AdminRows { .. }
            | ServerMessage::History { .. }
            | ServerMessage::HistoryUnavailable { .. }
            | ServerMessage::MessageEdited { .. }
            | ServerMessage::MessageDeleted { .. }
            | ServerMessage::ChatRateLimited { .. }
            | ServerMessage::ProgressUpdate { .. }
            | ServerMessage::ChannelDetails { .. }
            | ServerMessage::ChannelDenied { .. }
            | ServerMessage::MovedIdle { .. }
            | ServerMessage::UserProfile { .. }
            | ServerMessage::ProfileUpdated { .. }
            | ServerMessage::ProfileDenied { .. }
            | ServerMessage::UserRenamed { .. }
            | ServerMessage::RenameDenied { .. }
            | ServerMessage::Direct { .. }
            | ServerMessage::MessageAck { .. }
            | ServerMessage::MessageFailed { .. }
            | ServerMessage::Conversations { .. }
            | ServerMessage::UserProgress { .. }
            | ServerMessage::FileMessage { .. }
            | ServerMessage::HistoryAttachments { .. }
            | ServerMessage::AuditLine { .. }
            | ServerMessage::RoleList { .. }
            | ServerMessage::Blocks { .. }
            | ServerMessage::ReportAck { .. }
            | ServerMessage::AccountDeleted
            | ServerMessage::AccountDeleteRefused { .. }
            | ServerMessage::ChatFrom { .. }
            | ServerMessage::Authors { .. }
            | ServerMessage::ChannelClock { .. }
            | ServerMessage::RecordingStarted { .. }
            | ServerMessage::RecordingStopped { .. }
            | ServerMessage::RecordingDenied { .. }
            | ServerMessage::RecordingReady { .. }
            | ServerMessage::Recordings { .. }
            | ServerMessage::CameraStarted { .. }
            | ServerMessage::CameraStopped { .. }
            | ServerMessage::CameraDenied { .. }
            | ServerMessage::ConversationPreviews { .. }
            | ServerMessage::RecordingTranscript { .. } => Lane::Control,
        }
    }

    /// Whether this message is a media-upload chunk (rides a Media
    /// stream that the relay opens and finishes per image): what
    /// [`Self::lane`] puts on the Media lane.
    #[must_use]
    pub fn is_upload_chunk(&self) -> bool {
        self.lane() == Lane::Media
    }

    /// The capability bit ([`crate::features`]) a session must have
    /// negotiated to be sent this message; 0 for what every admitted
    /// client decodes. A peer that never announced the bit cannot
    /// decode the variant — it was added with the bit — so the server
    /// checks this once, where it sends, instead of at each caller:
    /// the callers disagreed (`Session` went out on `INVITES` at
    /// `Hello` and on `ROLES` after a reload — review P3-6). Named
    /// variant by variant: a new one does not compile until its bit is
    /// chosen.
    #[must_use]
    pub const fn required_feature(&self) -> u64 {
        use crate::features;
        match self {
            ServerMessage::Welcome { .. }
            | ServerMessage::Refused { .. }
            | ServerMessage::Init { .. }
            | ServerMessage::UserJoined { .. }
            | ServerMessage::UserLeft { .. }
            | ServerMessage::Chat(..)
            | ServerMessage::Speaking { .. }
            | ServerMessage::AudioState { .. }
            | ServerMessage::ScreenShareStarted { .. }
            | ServerMessage::ScreenShareStopped { .. }
            | ServerMessage::ShareDenied { .. }
            | ServerMessage::SubscribeDenied { .. }
            | ServerMessage::KeyframeRequested { .. }
            | ServerMessage::StreamHealth { .. }
            | ServerMessage::ChatImageChunk { .. }
            | ServerMessage::UserMovedChannel { .. }
            | ServerMessage::JoinChannelDenied { .. }
            | ServerMessage::ChannelListUpdated { .. }
            | ServerMessage::VoiceReceiverReport { .. } => 0,
            ServerMessage::Session { .. }
            | ServerMessage::Removed { .. }
            | ServerMessage::InviteCreated { .. }
            | ServerMessage::InviteDenied { .. } => features::INVITES,
            ServerMessage::UserDetails { .. }
            | ServerMessage::Restricted { .. }
            | ServerMessage::RestrictionLifted { .. }
            | ServerMessage::AdminResult { .. } => features::ROLES,
            ServerMessage::History { .. }
            | ServerMessage::HistoryUnavailable { .. }
            | ServerMessage::MessageEdited { .. }
            | ServerMessage::MessageDeleted { .. }
            | ServerMessage::ChatRateLimited { .. } => features::HISTORY,
            ServerMessage::ProgressUpdate { .. } => features::PROGRESS,
            ServerMessage::ChannelDetails { .. }
            | ServerMessage::ChannelDenied { .. }
            | ServerMessage::MovedIdle { .. } => features::CHANNELS_UI,
            ServerMessage::UserProfile { .. }
            | ServerMessage::ProfileUpdated { .. }
            | ServerMessage::ProfileDenied { .. }
            | ServerMessage::UserRenamed { .. }
            | ServerMessage::RenameDenied { .. } => features::PROFILES,
            ServerMessage::UploadAccept { .. }
            | ServerMessage::UploadDone { .. }
            | ServerMessage::UploadRejected { .. }
            | ServerMessage::BlobChunk { .. }
            | ServerMessage::BlobMissing { .. } => features::BLOBS,
            ServerMessage::Direct { .. }
            | ServerMessage::MessageAck { .. }
            | ServerMessage::MessageFailed { .. }
            | ServerMessage::Conversations { .. } => features::DM,
            ServerMessage::UserProgress { .. } => features::PROGRESS_ALL,
            ServerMessage::FileMessage { .. } | ServerMessage::HistoryAttachments { .. } => {
                features::FILES
            }
            ServerMessage::AuditLine { .. } => features::ADMIN_FEED,
            ServerMessage::RoleList { .. } => features::ROLE_LIST,
            ServerMessage::Blocks { .. }
            | ServerMessage::ReportAck { .. }
            | ServerMessage::AccountDeleted
            | ServerMessage::AccountDeleteRefused { .. }
            | ServerMessage::ChatFrom { .. }
            | ServerMessage::Authors { .. } => features::SAFETY,
            ServerMessage::AdminRows { .. } => features::ADMIN_PAGES,
            ServerMessage::ChannelClock { .. } => features::CHANNEL_CLOCK,
            ServerMessage::RecordingStarted { .. }
            | ServerMessage::RecordingStopped { .. }
            | ServerMessage::RecordingDenied { .. }
            | ServerMessage::RecordingReady { .. }
            | ServerMessage::Recordings { .. } => features::RECORDING,
            ServerMessage::BlobPart { .. } => features::LARGE_BLOBS,
            ServerMessage::CameraStarted { .. }
            | ServerMessage::CameraStopped { .. }
            | ServerMessage::CameraDenied { .. }
            | ServerMessage::CameraKeyframeRequested { .. }
            | ServerMessage::CameraHealth { .. } => features::CAMERA,
            ServerMessage::ConversationPreviews { .. } => features::DM_PREVIEW,
            ServerMessage::RecordingTranscript { .. } => features::TRANSCRIPTS,
        }
    }
}

// ── Codec ───────────────────────────────────────────────────────────────
//
// One codec, used for both directions and by both binaries. Errors
// are logged via the caller (these return Option so hot loops can just
// skip malformed input).
//
// Length discipline lives here so client and server can't drift:
// pre-decode, anything over MAX_CONTROL_MESSAGE_BYTES is dropped unread
// (bounding the worst transient allocation); post-decode, chat-image
// and log chunks must also carry at most one IMAGE_CHUNK_BYTES chunk.
// Blob chunks (`UploadChunk`, `BlobChunk`) have only the message cap
// here; their reassembly bounds the running total. Encode applies the
// same caps so a buggy caller fails locally instead of poisoning the
// wire.

/// A message enum on the wire: what the one codec below needs to know
/// about a direction.
trait Wire: Serialize + serde::de::DeserializeOwned {
    /// Does this message respect the length budget for its variant?
    fn len_ok(&self, wire_len: usize) -> bool;
}

impl Wire for ClientMessage {
    fn len_ok(&self, wire_len: usize) -> bool {
        match self {
            ClientMessage::ChatImageChunk { data, count, .. } => {
                data.len() <= IMAGE_CHUNK_BYTES && *count <= MAX_IMAGE_CHUNKS
            }
            ClientMessage::LogUploadChunk { data, count, .. } => {
                data.len() <= IMAGE_CHUNK_BYTES && *count <= MAX_LOG_UPLOAD_CHUNKS
            }
            _ => wire_len <= MAX_CONTROL_MESSAGE_BYTES,
        }
    }
}

impl Wire for ServerMessage {
    fn len_ok(&self, wire_len: usize) -> bool {
        match self {
            ServerMessage::ChatImageChunk { data, count, .. } => {
                data.len() <= IMAGE_CHUNK_BYTES && *count <= MAX_IMAGE_CHUNKS
            }
            _ => wire_len <= MAX_CONTROL_MESSAGE_BYTES,
        }
    }
}

/// Serialize a message. `None` on serializer failure (should never
/// happen for these types; treated as a droppable event) or if the
/// message exceeds its variant's length budget.
fn encode<M: Wire>(msg: &M) -> Option<Vec<u8>> {
    let bytes = postcard::to_allocvec(msg).ok()?;
    msg.len_ok(bytes.len()).then_some(bytes)
}

/// Deserialize a message from untrusted bytes.
fn decode<M: Wire>(bytes: &[u8]) -> Option<M> {
    if bytes.is_empty() || bytes.len() > MAX_CONTROL_MESSAGE_BYTES {
        return None;
    }
    let msg: M = postcard::from_bytes(bytes).ok()?;
    msg.len_ok(bytes.len()).then_some(msg)
}

/// Serialize a [`ClientMessage`]. `None` on serializer failure or if
/// the message exceeds its variant's length budget.
///
/// The pair round-trips, and a message over its budget is refused at
/// the sender, never at the receiver:
///
/// ```
/// use protocol::{decode_client_message, encode_client_message, ClientMessage};
///
/// let wire = encode_client_message(&ClientMessage::Chat("hello".into())).unwrap();
/// assert!(matches!(decode_client_message(&wire), Some(ClientMessage::Chat(t)) if t == "hello"));
///
/// let too_long = ClientMessage::Chat("x".repeat(protocol::MAX_CONTROL_MESSAGE_BYTES));
/// assert!(encode_client_message(&too_long).is_none());
/// ```
#[must_use]
pub fn encode_client_message(msg: &ClientMessage) -> Option<Vec<u8>> {
    encode(msg)
}

/// Deserialize a [`ClientMessage`] from untrusted bytes.
#[must_use]
pub fn decode_client_message(bytes: &[u8]) -> Option<ClientMessage> {
    decode(bytes)
}

/// Serialize a [`ServerMessage`]. `None` on serializer failure or if
/// the message exceeds its variant's length budget.
#[must_use]
pub fn encode_server_message(msg: &ServerMessage) -> Option<Vec<u8>> {
    encode(msg)
}

/// Deserialize a [`ServerMessage`] from untrusted bytes.
#[must_use]
pub fn decode_server_message(bytes: &[u8]) -> Option<ServerMessage> {
    decode(bytes)
}

// ── Fitting lists into one message ──────────────────────────────────
//
// A list (a history page, an admin listing, the DM list) is sized item
// by item: postcard writes a `Vec` as a length varint followed by its
// items, so the items' own encodings add up to the message's body.

/// The encoded size of one list item; `usize::MAX` if it cannot encode.
fn item_len<T: Serialize>(item: &T) -> usize {
    // Counted, not written: a page of a few hundred rows was encoded
    // row by row into throwaway buffers just to measure them.
    postcard::serialize_with_flavor::<T, postcard::ser_flavors::Size, usize>(
        item,
        postcard::ser_flavors::Size::default(),
    )
    .unwrap_or(usize::MAX)
}

/// Keep the longest prefix of `items` whose encoding fits `budget`
/// bytes; returns how many were dropped from the end.
pub fn keep_prefix_that_fits<T: Serialize>(items: &mut Vec<T>, budget: usize) -> usize {
    let mut used = 0usize;
    let keep = items
        .iter()
        .take_while(|item| {
            used = used.saturating_add(item_len(*item));
            used <= budget
        })
        .count();
    let dropped = items.len() - keep;
    items.truncate(keep);
    dropped
}

/// Keep the longest suffix of `items` (the newest end of a page in
/// time order) whose encoding fits `budget` bytes; returns how many
/// were dropped from the front.
pub fn keep_suffix_that_fits<T: Serialize>(items: &mut Vec<T>, budget: usize) -> usize {
    let mut used = 0usize;
    let keep = items
        .iter()
        .rev()
        .take_while(|item| {
            used = used.saturating_add(item_len(*item));
            used <= budget
        })
        .count();
    let dropped = items.len() - keep;
    items.drain(..dropped);
    dropped
}

/// Split `items` into runs whose encodings each fit `budget` bytes, in
/// order. An item larger than the budget on its own gets a run of its
/// own (its message then fails at encode, and says so).
#[must_use]
pub fn split_to_fit<T: Serialize>(items: Vec<T>, budget: usize) -> Vec<Vec<T>> {
    let mut runs: Vec<Vec<T>> = Vec::new();
    let mut used = 0usize;
    for item in items {
        let len = item_len(&item);
        match runs.last_mut() {
            Some(run) if !run.is_empty() && used.saturating_add(len) <= budget => {
                used += len;
                run.push(item);
            }
            _ => {
                used = len;
                runs.push(vec![item]);
            }
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn history_row(id: u64, text_len: usize) -> HistoryMessage {
        HistoryMessage {
            id,
            ts: 1_700_000_000_000 + id,
            user_id: [7; 32],
            name: "someone".into(),
            text: "x".repeat(text_len),
            edited: false,
        }
    }

    #[test]
    fn a_fitted_history_page_survives_the_wire() {
        // 50 rows of 400 bytes is ~22 KiB: over what every peer decodes.
        let mut page: Vec<HistoryMessage> = (1..=50).map(|id| history_row(id, 400)).collect();
        let whole = ServerMessage::History {
            conv: ConvRef::General,
            messages: page.clone(),
            more: false,
        };
        assert!(
            encode_server_message(&whole).is_none(),
            "oversized pages fail at encode"
        );
        let dropped = keep_suffix_that_fits(&mut page, LIST_ITEMS_BUDGET);
        assert!(dropped > 0);
        assert_eq!(page.last().map(|m| m.id), Some(50), "the newest rows stay");
        let fitted = ServerMessage::History {
            conv: ConvRef::General,
            messages: page,
            more: true,
        };
        let bytes = encode_server_message(&fitted).expect("fits");
        assert!(bytes.len() <= MAX_CONTROL_MESSAGE_BYTES);
        assert!(decode_server_message(&bytes).is_some());
    }

    #[test]
    fn split_runs_each_fit_and_keep_order() {
        let rows: Vec<HistoryMessage> = (1..=100).map(|id| history_row(id, 300)).collect();
        let runs = split_to_fit(rows, LIST_ITEMS_BUDGET);
        assert!(runs.len() > 1);
        let ids: Vec<u64> = runs.iter().flatten().map(|m| m.id).collect();
        assert_eq!(ids, (1..=100).collect::<Vec<_>>());
        for run in runs {
            let msg = ServerMessage::History {
                conv: ConvRef::General,
                messages: run,
                more: false,
            };
            assert!(encode_server_message(&msg).is_some());
        }
    }

    #[test]
    fn keep_prefix_keeps_the_first_rows() {
        let mut rows: Vec<HistoryMessage> = (1..=100).map(|id| history_row(id, 300)).collect();
        let dropped = keep_prefix_that_fits(&mut rows, LIST_ITEMS_BUDGET);
        assert_eq!(rows.first().map(|m| m.id), Some(1));
        assert_eq!(rows.len() + dropped, 100);
    }

    #[test]
    fn client_message_roundtrips() {
        let msg = ClientMessage::Chat("hello".to_string());
        let bytes = encode_client_message(&msg).unwrap();
        let back = decode_client_message(&bytes).unwrap();
        assert!(matches!(back, ClientMessage::Chat(t) if t == "hello"));
    }

    #[test]
    fn server_message_roundtrips() {
        let msg = ServerMessage::StreamHealth {
            worst_loss: 0.05,
            worst_rtt_ms: 42.0,
            viewers: 3,
        };
        let bytes = encode_server_message(&msg).unwrap();
        let back = decode_server_message(&bytes).unwrap();
        assert!(matches!(
            back,
            ServerMessage::StreamHealth { viewers: 3, .. }
        ));
    }

    #[test]
    fn oversize_control_message_rejected() {
        let bytes = vec![0u8; MAX_CONTROL_MESSAGE_BYTES + 1];
        assert!(decode_client_message(&bytes).is_none());
        assert!(decode_server_message(&bytes).is_none());
    }

    #[test]
    fn garbage_rejected() {
        assert!(decode_server_message(&[0xFF, 0xFF, 0xFF, 0xFF]).is_none());
        assert!(decode_client_message(&[]).is_none());
    }

    #[test]
    fn image_chunk_roundtrips_both_directions() {
        let data = vec![0xA5u8; IMAGE_CHUNK_BYTES];
        let msg = ClientMessage::ChatImageChunk {
            upload_id: 3,
            index: 7,
            count: 40,
            data: data.clone(),
        };
        let bytes = encode_client_message(&msg).unwrap();
        let back = decode_client_message(&bytes).unwrap();
        assert!(matches!(
            back,
            ClientMessage::ChatImageChunk { upload_id: 3, index: 7, count: 40, data: d } if d == data
        ));

        let msg = ServerMessage::ChatImageChunk {
            client_id: 9,
            upload_id: 3,
            index: 7,
            count: 40,
            id: 1,
            ts: 2,
            hash: [3; 32],
            data: data.clone(),
        };
        let bytes = encode_server_message(&msg).unwrap();
        let back = decode_server_message(&bytes).unwrap();
        assert!(matches!(
            back,
            ServerMessage::ChatImageChunk { client_id: 9, upload_id: 3, data: d, .. } if d == data
        ));
    }

    #[test]
    fn oversized_or_overcounted_chunks_refused_both_ways() {
        // Payload over the chunk size: encode refuses locally…
        let big = ClientMessage::ChatImageChunk {
            upload_id: 0,
            index: 0,
            count: 1,
            data: vec![0u8; IMAGE_CHUNK_BYTES + 1],
        };
        assert!(encode_client_message(&big).is_none());
        // …and a hostile peer serializing it anyway is dropped at decode.
        let raw = postcard::to_allocvec(&big).unwrap();
        assert!(decode_client_message(&raw).is_none());

        // A chunk *claiming* an absurd total is refused outright, so
        // reassemblers never even see it.
        let overcount = ClientMessage::ChatImageChunk {
            upload_id: 0,
            index: 0,
            count: MAX_IMAGE_CHUNKS + 1,
            data: Vec::new(),
        };
        let raw = postcard::to_allocvec(&overcount).unwrap();
        assert!(decode_client_message(&raw).is_none());
    }

    #[test]
    fn huge_non_image_message_still_rejected() {
        // The pre-decode bound must not let other variants balloon:
        // a 500 KB text chat is refused post-decode.
        let msg = ClientMessage::Chat("x".repeat(500 * 1024));
        assert!(encode_client_message(&msg).is_none());
        let raw = postcard::to_allocvec(&msg).unwrap();
        assert!(decode_client_message(&raw).is_none());
    }

    #[test]
    fn image_chunks_use_media_lane() {
        let c = ClientMessage::ChatImageChunk {
            upload_id: 0,
            index: 0,
            count: 1,
            data: Vec::new(),
        };
        assert_eq!(c.lane(), Lane::Media);
        let s = ServerMessage::ChatImageChunk {
            client_id: 0,
            upload_id: 0,
            index: 0,
            count: 1,
            id: 0,
            ts: 0,
            hash: [0; 32],
            data: Vec::new(),
        };
        assert_eq!(s.lane(), Lane::Media);
    }

    #[test]
    fn join_channel_roundtrips_on_signal() {
        let msg = ClientMessage::JoinChannel {
            channel_id: 3,
            password: Some("hunter2".to_string()),
        };
        assert_eq!(msg.lane(), Lane::Signal);
        let bytes = encode_client_message(&msg).unwrap();
        let back = decode_client_message(&bytes).unwrap();
        assert!(matches!(
            back,
            ClientMessage::JoinChannel { channel_id: 3, password: Some(p) } if p == "hunter2"
        ));
    }

    #[test]
    fn init_with_channels_roundtrips() {
        let msg = ServerMessage::Init {
            usernames: HashMap::from([(1, "empe".to_string())]),
            client_id: 1,
            server_name: "baucord".to_string(),
            greeting: "hi".to_string(),
            channels: vec![
                ChannelInfo {
                    id: 0,
                    name: "Lobby".to_string(),
                    has_password: false,
                    user_limit: None,
                },
                ChannelInfo {
                    id: 1,
                    name: "Gaming".to_string(),
                    has_password: true,
                    user_limit: Some(8),
                },
            ],
            memberships: HashMap::from([(1, 0)]),
        };
        let bytes = encode_server_message(&msg).unwrap();
        let back = decode_server_message(&bytes).unwrap();
        let ServerMessage::Init {
            channels,
            memberships,
            ..
        } = back
        else {
            panic!("wrong variant");
        };
        assert_eq!(channels.len(), 2);
        assert_eq!(channels[1].user_limit, Some(8));
        assert!(channels[1].has_password);
        assert_eq!(memberships.get(&1), Some(&0));
    }

    #[test]
    fn moved_and_denied_roundtrip() {
        let bytes = encode_server_message(&ServerMessage::UserMovedChannel {
            client_id: 9,
            channel_id: 2,
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes).unwrap(),
            ServerMessage::UserMovedChannel {
                client_id: 9,
                channel_id: 2
            }
        ));

        let bytes = encode_server_message(&ServerMessage::JoinChannelDenied {
            channel_id: 2,
            reason: ChannelDenyReason::WrongPassword,
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes).unwrap(),
            ServerMessage::JoinChannelDenied {
                reason: ChannelDenyReason::WrongPassword,
                ..
            }
        ));
    }

    #[test]
    fn channel_list_update_roundtrips() {
        let msg = ServerMessage::ChannelListUpdated {
            channels: vec![ChannelInfo {
                id: 0,
                name: "Lobby".to_string(),
                has_password: false,
                user_limit: None,
            }],
            memberships: HashMap::from([(7, 0)]),
        };
        assert_eq!(msg.lane(), Lane::Control);
        let bytes = encode_server_message(&msg).unwrap();
        let ServerMessage::ChannelListUpdated {
            channels,
            memberships,
        } = decode_server_message(&bytes).unwrap()
        else {
            panic!("wrong variant");
        };
        assert_eq!(channels[0].name, "Lobby");
        assert_eq!(memberships.get(&7), Some(&0));
    }

    #[test]
    fn share_start_carries_scope() {
        let bytes = encode_client_message(&ClientMessage::ScreenShareStart {
            width: 1920,
            height: 1080,
            scope: ShareScope::Channel,
        })
        .unwrap();
        assert!(matches!(
            decode_client_message(&bytes).unwrap(),
            ClientMessage::ScreenShareStart {
                scope: ShareScope::Channel,
                ..
            }
        ));
    }

    #[test]
    fn keyframe_messages_use_signal_lane() {
        assert_eq!(
            ClientMessage::RequestKeyframe { target_id: 1 }.lane(),
            Lane::Signal
        );
        assert_eq!(
            ServerMessage::KeyframeRequested { viewer_id: 1 }.lane(),
            Lane::Signal
        );
        assert_eq!(ClientMessage::Chat(String::new()).lane(), Lane::Control);
    }

    #[test]
    fn hello_and_welcome_roundtrip() {
        let hello = ClientMessage::Hello {
            username: "chicho".to_string(),
            auth: Auth::Shared {
                password: Some("conos".to_string()),
            },
            client_key: Some(ClientKeyProof {
                public_key: [7; 32],
                signature: vec![9; 64],
            }),
            features: crate::features::CLIENT_1_0,
            client_version: "1.0.0".to_string(),
        };
        assert_eq!(hello.lane(), Lane::Control);
        let bytes = encode_client_message(&hello).unwrap();
        let ClientMessage::Hello {
            username,
            auth: Auth::Shared { password },
            client_key,
            features,
            ..
        } = decode_client_message(&bytes).unwrap()
        else {
            panic!("wrong variant");
        };
        assert_eq!(username, "chicho");
        assert_eq!(password.as_deref(), Some("conos"));
        assert_eq!(client_key.map(|k| k.public_key), Some([7; 32]));
        assert_eq!(features, crate::features::CLIENT_1_0);

        let welcome = ServerMessage::Welcome {
            client_id: 42,
            user_id: None,
            features: crate::features::TELEMETRY,
        };
        let bytes = encode_server_message(&welcome).unwrap();
        assert!(matches!(
            decode_server_message(&bytes).unwrap(),
            ServerMessage::Welcome {
                client_id: 42,
                user_id: None,
                ..
            }
        ));
    }

    #[test]
    fn refused_and_receiver_report_roundtrip() {
        let bytes = encode_server_message(&ServerMessage::Refused {
            reason: RefusedReason::WrongPassword,
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes).unwrap(),
            ServerMessage::Refused {
                reason: RefusedReason::WrongPassword
            }
        ));

        let report = ServerMessage::VoiceReceiverReport {
            received: 90,
            expected: 100,
            lost: 10,
            late: 2,
            rtt_ms: 43,
        };
        assert_eq!(report.lane(), Lane::Control);
        let bytes = encode_server_message(&report).unwrap();
        assert!(matches!(
            decode_server_message(&bytes).unwrap(),
            ServerMessage::VoiceReceiverReport {
                expected: 100,
                lost: 10,
                ..
            }
        ));
    }

    #[test]
    fn key_and_invite_auth_roundtrip_in_hello() {
        for auth in [
            Auth::Key,
            Auth::Invite {
                code: "K7FQ2MX9ABCD".to_string(),
            },
        ] {
            let msg = ClientMessage::Hello {
                username: "alice".to_string(),
                auth: auth.clone(),
                client_key: None,
                features: features_for_test(),
                client_version: CLIENT_VERSION.to_string(),
            };
            let bytes = encode_client_message(&msg).unwrap();
            let Some(ClientMessage::Hello { auth: back, .. }) = decode_client_message(&bytes)
            else {
                panic!("not a Hello");
            };
            match (auth, back) {
                (Auth::Key, Auth::Key) => {}
                (Auth::Invite { code: a }, Auth::Invite { code: b }) => assert_eq!(a, b),
                (a, b) => panic!("auth changed on the wire: {a:?} → {b:?}"),
            }
        }
    }

    fn features_for_test() -> u64 {
        crate::features::CLIENT_1_0 | crate::features::INVITES
    }

    #[test]
    fn banned_refusal_carries_until_and_reason() {
        let bytes = encode_server_message(&ServerMessage::Refused {
            reason: RefusedReason::Banned {
                until: Some(1_800_000_000_000),
                reason: "spam".to_string(),
            },
        })
        .unwrap();
        let Some(ServerMessage::Refused { reason }) = decode_server_message(&bytes) else {
            panic!("not a Refused");
        };
        assert_eq!(
            reason,
            RefusedReason::Banned {
                until: Some(1_800_000_000_000),
                reason: "spam".to_string(),
            }
        );
    }

    #[test]
    fn need_invite_reasons_describe_themselves_distinctly() {
        let unknown = RefusedReason::NeedInvite {
            why: NeedInviteReason::UnknownKey,
        };
        let retired = RefusedReason::NeedInvite {
            why: NeedInviteReason::KeyRetired,
        };
        assert_ne!(unknown.describe(), retired.describe());
    }

    #[test]
    fn session_and_removed_roundtrip_on_control() {
        let session = ServerMessage::Session {
            user_id: [9u8; 32],
            permissions: crate::permissions::MEMBER_PERMISSIONS,
            persistent: false,
        };
        assert_eq!(session.lane(), Lane::Control);
        let bytes = encode_server_message(&session).unwrap();
        let Some(ServerMessage::Session {
            user_id,
            permissions,
            persistent,
        }) = decode_server_message(&bytes)
        else {
            panic!("not a Session");
        };
        assert_eq!(user_id, [9u8; 32]);
        assert_eq!(permissions, crate::permissions::MEMBER_PERMISSIONS);
        assert!(!persistent);

        let removed = ServerMessage::Removed {
            kind: RemovedKind::Banned { until: Some(42) },
            reason: "spam".to_string(),
            by: "mpw".to_string(),
        };
        assert_eq!(removed.lane(), Lane::Control);
        let bytes = encode_server_message(&removed).unwrap();
        assert!(matches!(
            decode_server_message(&bytes),
            Some(ServerMessage::Removed {
                kind: RemovedKind::Banned { until: Some(42) },
                ..
            })
        ));
    }

    #[test]
    fn invite_messages_roundtrip() {
        let create = ClientMessage::CreateInvite {
            grants_role: Some(crate::permissions::ROLE_MEMBER),
            expires_secs: Some(3600),
            max_uses: None,
        };
        assert_eq!(create.lane(), Lane::Control);
        let bytes = encode_client_message(&create).unwrap();
        assert!(matches!(
            decode_client_message(&bytes),
            Some(ClientMessage::CreateInvite {
                grants_role: Some(2),
                expires_secs: Some(3600),
                max_uses: None,
            })
        ));

        let created = ServerMessage::InviteCreated {
            code: "K7FQ2MX9ABCD".to_string(),
            grants_role: crate::permissions::ROLE_GUEST,
            expires_at: Some(1_800_000_000_000),
            max_uses: Some(1),
        };
        let bytes = encode_server_message(&created).unwrap();
        let Some(ServerMessage::InviteCreated { code, max_uses, .. }) =
            decode_server_message(&bytes)
        else {
            panic!("not InviteCreated");
        };
        assert_eq!(code, "K7FQ2MX9ABCD");
        assert_eq!(max_uses, Some(1));

        let bytes = encode_server_message(&ServerMessage::InviteDenied {
            reason: InviteDenyReason::RoleNotAllowed,
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes),
            Some(ServerMessage::InviteDenied {
                reason: InviteDenyReason::RoleNotAllowed
            })
        ));
    }

    /// The 1.2 additions round-trip, and are appended: every older
    /// variant keeps its tag, so a 1.1 peer still decodes everything it
    /// knows (and never gets these, the bit gates them).
    #[test]
    #[allow(clippy::too_many_lines)] // one case per variant
    fn safety_messages_roundtrip_and_are_appended() {
        use crate::safety::{
            BlockedUser, DeleteRefusal, ReportReason, ReportRefusal, ReportSummary, ReportTarget,
        };
        let client_roundtrips = |msg: &ClientMessage| {
            let bytes = encode_client_message(msg).unwrap();
            let again = decode_client_message(&bytes).expect("decodes");
            encode_client_message(&again).unwrap() == bytes
        };
        let server_roundtrips = |msg: &ServerMessage| {
            let bytes = encode_server_message(msg).unwrap();
            let again = decode_server_message(&bytes).expect("decodes");
            encode_server_message(&again).unwrap() == bytes
        };
        for msg in [
            ClientMessage::Block { user: [3u8; 32] },
            ClientMessage::Unblock { user: [3u8; 32] },
            ClientMessage::Report {
                target: ReportTarget::Message {
                    conv: ConvRef::Dm([4u8; 32]),
                    msg_id: 77,
                },
                reason: ReportReason::Harassment,
                note: "keeps doing it".to_string(),
            },
            ClientMessage::Report {
                target: ReportTarget::User { user: [5u8; 32] },
                reason: ReportReason::Other,
                note: String::new(),
            },
            ClientMessage::DeleteAccount,
        ] {
            assert_eq!(msg.lane(), Lane::Control);
            assert!(client_roundtrips(&msg), "{msg:?}");
        }
        for msg in [
            ServerMessage::Blocks {
                users: vec![BlockedUser {
                    user_id: [3u8; 32],
                    name: "mallory".to_string(),
                }],
            },
            ServerMessage::ReportAck { result: Ok(()) },
            ServerMessage::ReportAck {
                result: Err(ReportRefusal::NoSuchMessage),
            },
            ServerMessage::AccountDeleted,
            ServerMessage::AccountDeleteRefused {
                reason: DeleteRefusal::LastAdmin,
            },
            ServerMessage::MessageFailed {
                client_ref: 1,
                reason: DmFailReason::Unavailable,
            },
            ServerMessage::AdminResult {
                request_id: 2,
                result: Ok(AdminOutcome::Reports(vec![ReportSummary {
                    id: 1,
                    ts: 2,
                    reporter: None,
                    target_user: Some([5u8; 32]),
                    target_name: "mallory".to_string(),
                    msg_id: Some(77),
                    in_dm: true,
                    excerpt: "hi".to_string(),
                    reason: ReportReason::Spam,
                    note: String::new(),
                    resolved: false,
                }])),
            },
            ServerMessage::ChatFrom {
                from: [6u8; 32],
                msg: ChatMessage {
                    id: 8,
                    ts: 9,
                    client_id: 10,
                    text: "hello".to_string(),
                },
            },
            ServerMessage::Authors {
                authors: vec![
                    AuthorInfo {
                        user_id: [7u8; 32],
                        client_id: Some(11),
                        name: "lurker".to_string(),
                        profile: Profile {
                            name_color: Some(0x00AA_BBCC),
                            name_style: NameStyle::Bold,
                            avatar: Some([8u8; 32]),
                        },
                    },
                    AuthorInfo {
                        user_id: [9u8; 32],
                        client_id: None,
                        name: "gone".to_string(),
                        profile: Profile::default(),
                    },
                ],
            },
        ] {
            assert!(server_roundtrips(&msg), "{msg:?}");
        }
        assert!(client_roundtrips(&ClientMessage::Admin {
            request_id: 3,
            command: AdminCommand::ListReports { resolved: true },
        }));
        assert!(client_roundtrips(&ClientMessage::Admin {
            request_id: 4,
            command: AdminCommand::ResolveReport { id: 9 },
        }));

        // Appended: the first new variant's tag follows the last 1.1 one.
        let tag = |bytes: Vec<u8>| bytes[0];
        let send_file = tag(encode_client_message(&ClientMessage::SendFile {
            conv: ConvRef::General,
            blob_id: [0u8; 32],
            client_ref: 0,
        })
        .unwrap());
        let block = tag(encode_client_message(&ClientMessage::Block { user: [0u8; 32] }).unwrap());
        assert_eq!(block, send_file + 1);
        let role_list =
            tag(encode_server_message(&ServerMessage::RoleList { roles: Vec::new() }).unwrap());
        let blocks =
            tag(encode_server_message(&ServerMessage::Blocks { users: Vec::new() }).unwrap());
        assert_eq!(blocks, role_list + 1);
        let refused = tag(encode_server_message(&ServerMessage::AccountDeleteRefused {
            reason: DeleteRefusal::LastAdmin,
        })
        .unwrap());
        let chat_from = tag(encode_server_message(&ServerMessage::ChatFrom {
            from: [0u8; 32],
            msg: ChatMessage {
                id: 0,
                ts: 0,
                client_id: 0,
                text: String::new(),
            },
        })
        .unwrap());
        assert_eq!(chat_from, refused + 1);
        let authors = tag(encode_server_message(&ServerMessage::Authors {
            authors: Vec::new(),
        })
        .unwrap());
        assert_eq!(authors, chat_from + 1);
    }

    #[test]
    #[allow(clippy::too_many_lines)] // one case per variant
    fn admin_messages_roundtrip() {
        use crate::admin::{AdminTarget, KeySummary, UserSummary};
        // The message enums carry floats and skip `PartialEq`; a round
        // trip that re-encodes to the same bytes is the equality here.
        let client_roundtrips = |msg: &ClientMessage| {
            let bytes = encode_client_message(msg).unwrap();
            let again = decode_client_message(&bytes).expect("decodes");
            encode_client_message(&again).unwrap() == bytes
        };
        let server_roundtrips = |msg: &ServerMessage| {
            let bytes = encode_server_message(msg).unwrap();
            let again = decode_server_message(&bytes).expect("decodes");
            encode_server_message(&again).unwrap() == bytes
        };

        let cmd = ClientMessage::Admin {
            request_id: 7,
            command: AdminCommand::Restrict {
                target: AdminTarget::User([1u8; 32]),
                kind: RestrictionKind::Voice,
                duration_secs: Some(1800),
                reason: "spam".to_string(),
            },
        };
        assert_eq!(cmd.lane(), Lane::Control);
        assert!(client_roundtrips(&cmd));

        assert!(server_roundtrips(&ServerMessage::AdminResult {
            request_id: 7,
            result: Ok(AdminOutcome::Users(vec![UserSummary {
                user_id: [1u8; 32],
                name: "alice".to_string(),
                roles: vec![crate::permissions::ROLE_MEMBER],
                client_id: Some(9),
                last_seen: 5,
                keys: vec![KeySummary {
                    key_hash: [1u8; 32],
                    retired: false,
                    last_seen: 5,
                }],
            }])),
        }));
        let bytes = encode_server_message(&ServerMessage::AdminResult {
            request_id: 8,
            result: Err(AdminError::Outranked),
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes),
            Some(ServerMessage::AdminResult {
                request_id: 8,
                result: Err(AdminError::Outranked)
            })
        ));
        assert!(server_roundtrips(&ServerMessage::UserDetails {
            client_id: 9,
            user_id: [1u8; 32],
            roles: vec![1, 2],
            level: 3,
        }));
        assert!(server_roundtrips(&ServerMessage::UserProgress {
            client_id: 9,
            xp: 4_242,
            level: 7,
        }));
        assert!(server_roundtrips(&ServerMessage::FileMessage {
            conv: ConvRef::General,
            from: [2u8; 32],
            msg: ChatMessage {
                id: 5,
                ts: 6,
                client_id: 7,
                text: String::new(),
            },
            attachment: Attachment {
                blob_id: [9u8; 32],
                name: "notes.pdf".into(),
                mime: "application/pdf".into(),
                size: 1_234,
            },
        }));
        assert!(server_roundtrips(&ServerMessage::HistoryAttachments {
            conv: ConvRef::General,
            items: vec![(
                5,
                Attachment {
                    blob_id: [9u8; 32],
                    name: "notes.pdf".into(),
                    mime: "application/pdf".into(),
                    size: 1_234,
                },
            )],
        }));
        assert!(server_roundtrips(&ServerMessage::AuditLine {
            entry: crate::admin::AuditEntry {
                id: 0,
                ts: 5,
                actor: Some("mpw".into()),
                action: "user.kick".into(),
                target: Some("bob".into()),
                detail: None,
            },
        }));
        assert!(server_roundtrips(&ServerMessage::RoleList {
            roles: vec![RoleInfo {
                id: 7,
                name: "streamer".into(),
                rank: 15,
                permissions: 0x1f,
                builtin: false,
                icon: "star".into(),
                color: 0x00E0_6C75,
            }],
        }));
        let bytes = encode_server_message(&ServerMessage::Restricted {
            kind: RestrictionKind::GeneralText,
            until: None,
            reason: "be nice".to_string(),
        })
        .unwrap();
        assert!(matches!(
            decode_server_message(&bytes),
            Some(ServerMessage::Restricted {
                kind: RestrictionKind::GeneralText,
                until: None,
                ..
            })
        ));
    }

    #[test]
    fn chat_message_carries_server_id_and_timestamp() {
        let msg = ServerMessage::Chat(ChatMessage {
            id: 5,
            ts: 1_700_000_000_000,
            client_id: 1,
            text: "hi".to_string(),
        });
        let bytes = encode_server_message(&msg).unwrap();
        let ServerMessage::Chat(back) = decode_server_message(&bytes).unwrap() else {
            panic!("wrong variant");
        };
        assert_eq!((back.id, back.ts), (5, 1_700_000_000_000));
    }

    #[test]
    fn telemetry_sample_roundtrips_on_control() {
        let msg = ClientMessage::Telemetry(Box::new(TelemetrySample {
            client: ClientInfo {
                version: "1.0.0".to_string(),
                os: "linux".to_string(),
                arch: "x86_64".to_string(),
                portable: true,
            },
            path: PathSample {
                rtt_ms: 40,
                ..PathSample::default()
            },
            audio: Some(AudioSample::default()),
            sharing: None,
            viewing: vec![ViewingSample {
                sharer: 9,
                ..ViewingSample::default()
            }],
        }));
        assert_eq!(msg.lane(), Lane::Control);
        let bytes = encode_client_message(&msg).unwrap();
        assert!(bytes.len() < 600, "sample is {} bytes", bytes.len());
        let ClientMessage::Telemetry(back) = decode_client_message(&bytes).unwrap() else {
            panic!("wrong variant");
        };
        assert_eq!(back.path.rtt_ms, 40);
        assert_eq!(back.viewing[0].sharer, 9);
    }

    #[test]
    fn log_upload_chunk_is_bounded_like_images() {
        let ok = ClientMessage::LogUploadChunk {
            upload_id: 1,
            index: 0,
            count: 2,
            data: vec![0; IMAGE_CHUNK_BYTES],
        };
        assert_eq!(ok.lane(), Lane::Media);
        assert!(encode_client_message(&ok).is_some());
        let overcount = ClientMessage::LogUploadChunk {
            upload_id: 1,
            index: 0,
            count: MAX_LOG_UPLOAD_CHUNKS + 1,
            data: Vec::new(),
        };
        assert!(encode_client_message(&overcount).is_none());
    }
}
