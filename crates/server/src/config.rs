//! Server configuration.
//!
//! Deliberately absent compared to earlier versions: `protocol_id` and
//! any channel IDs/buffer sizes. Those are wire-protocol facts owned by
//! the `protocol` crate — making them configurable only created ways for
//! a deployment to disagree with every client. What remains configurable
//! is genuinely deployment-specific: addresses, capacity, limits, auth.

use std::fs;
use std::net::SocketAddr;
use std::path::Path;

use ramble_core::{Language, SpeechModel};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: ServerSettings,
    pub network: NetworkSettings,
    pub limits: LimitSettings,
    pub identity: IdentitySettings,
    pub persistence: PersistenceSettings,
    pub logging: LoggingSettings,
    /// Voice channels (rooms). Omitting the key gives a single open
    /// "Lobby" default channel, so pre-channels configs keep working.
    /// This list is the hot-reloaded *base*; channels people create
    /// from the client live in the database (spec §5).
    pub channels: Vec<ChannelSettings>,
    /// Policy for channels created from the client.
    pub user_channels: UserChannelSettings,
    /// Voice channel recording (1.5).
    pub recording: RecordingSettings,
}

/// Voice channel recording (1.5): the server mixes a channel's voice
/// into one WAV and gives it to the people who were in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingSettings {
    /// `false`: every start is refused and no recorder thread runs.
    pub enabled: bool,
    /// 48000, 24000 or 16000: what Opus decodes to directly.
    pub sample_rate_hz: u32,
    /// A recording ends itself here; at most 720 (the WAV's 4 GiB).
    pub max_minutes: u32,
    /// Recordings at once on the server.
    pub max_concurrent: u32,
    /// Recordings kept on disk; a start is refused at the cap.
    pub total_cap_gb: u32,
    /// Files are deleted this many days after recording; 0 keeps them
    /// forever.
    pub retain_days: u32,
    /// Also write a transcript of each recording (1.7.0): what each
    /// person said and when, with who talked over whom, as JSON, text
    /// and `WebVTT`, written to the recordings' spool and moved into
    /// `blobs/` beside the recording, kept as long as the recordings.
    /// Speech to text runs on this server, with `transcribe_model`,
    /// downloaded the first time into `RAMBLE_MODELS_DIR` (by default
    /// `models/` in `identity.dir`). Needs a server built with the
    /// `transcribe` feature: the Docker image is, and a build by hand is
    /// with `--features transcribe`.
    pub transcribe: bool,
    /// The speech model transcripts are made with:
    ///
    /// - `parakeet` (the default): about 670 MB on disk and about as
    ///   much memory while transcribing. Works out the language of
    ///   each stretch of speech itself, and gives each word's time.
    /// - `canary`: about 1 GB on disk and about 1.7 GB of memory,
    ///   slower. Told the language spoken (`transcribe_language`) and
    ///   holds to it, which helps where Parakeet drifts into English
    ///   (short phrases, strong accents). No word times: a piece of a
    ///   transcript is timed by where the speech started and stopped.
    pub transcribe_model: SpeechModel,
    /// The language spoken in recordings, as its two-letter code (`es`,
    /// `en`, `de`…; the 25 European languages both models know). Needed
    /// with `canary`; not allowed with `parakeet`, which can't be told.
    pub transcribe_language: Option<Language>,
}

/// What a recording's transcript is made with: the model, and the
/// language it is told (`None` for one that detects it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speech {
    pub model: SpeechModel,
    pub language: Option<Language>,
}

impl Speech {
    /// What the transcript's JSON says made it.
    #[must_use]
    pub fn label(self) -> String {
        match (self.model, self.language) {
            (SpeechModel::Canary, Some(lang)) => {
                format!("canary-1b-v2 int8, told {lang} (ramble-core)")
            }
            (SpeechModel::Canary, None) => "canary-1b-v2 int8 (ramble-core)".to_string(),
            _ => "parakeet-tdt-0.6b-v3 int8 (ramble-core)".to_string(),
        }
    }
}

impl RecordingSettings {
    /// What recordings are transcribed with; `None` when they aren't.
    #[must_use]
    pub fn speech(&self) -> Option<Speech> {
        self.transcribe.then_some(Speech {
            model: self.transcribe_model,
            language: self.transcribe_language,
        })
    }
}

impl Default for RecordingSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            sample_rate_hz: 48_000,
            max_minutes: 240,
            max_concurrent: 2,
            total_cap_gb: 10,
            retain_days: 30,
            transcribe: false,
            transcribe_model: SpeechModel::Parakeet,
            transcribe_language: None,
        }
    }
}

/// One voice channel (room). Designed to grow: every field except
/// `name` is `#[serde(default)]`, so future per-channel options (topic,
/// bitrate caps, ACLs…) can be added without breaking existing YAML.
///
/// `PartialEq` backs hot-reload: the watcher only re-applies when the
/// channel list actually changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelSettings {
    pub name: String,
    /// The channel new clients land in on connect. Exactly one channel
    /// must set this, and it may carry neither `password` nor
    /// `user_limit` — everyone must be able to land there.
    #[serde(default)]
    pub default: bool,
    /// Optional join password. Never sent to clients — they only learn
    /// that one is required.
    #[serde(default)]
    pub password: Option<String>,
    /// Maximum members; absent = unlimited.
    #[serde(default)]
    pub user_limit: Option<u16>,
}

/// Hard cap on configured channels: keeps the `Init` payload bounded
/// and the sidebar sane. (Wire ids are u16, so the format allows more;
/// this is policy, not protocol.)
pub const MAX_CHANNELS: usize = 256;

fn default_channels() -> Vec<ChannelSettings> {
    vec![ChannelSettings {
        name: "General".to_string(),
        default: false,
        password: None,
        user_limit: None,
    }]
}

/// The lobby's name on the wire. Empty: a config channel cannot be
/// empty-named, so it never collides, and a client that knows the
/// lobby (feature bit `LOBBY`) hides the row by this name.
pub const LOBBY_NAME: &str = "";

/// A channel list with the lobby appended (DECISIONS.md S15): the
/// room everyone connects into, announced to nobody, not in the
/// config. Always last, so config and UI channels keep their ids.
#[must_use]
pub fn with_lobby(channels: &[ChannelSettings]) -> Vec<ChannelSettings> {
    let mut all = channels.to_vec();
    all.push(ChannelSettings {
        name: LOBBY_NAME.to_string(),
        default: false,
        password: None,
        user_limit: None,
    });
    all
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerSettings {
    pub name: String,
    /// Address to bind the UDP socket on.
    pub host: String,
    pub port: u16,
    /// The address clients reach this server at (`"host:port"`). Only
    /// used to print the invite string (`host:port#SHA256:…`) at
    /// startup; the transport itself does not need it.
    pub public_address: Option<String>,
    pub greeting_message: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// Connections admitted at once; the transport refuses the rest
    /// during the handshake. (`bytes_per_tick` from the 0.5 line is
    /// gone: QUIC's congestion controller and the per-lane budgets
    /// replace it, and an old key is ignored.)
    pub max_clients: usize,
}

/// The most `limits.max_chat_bytes` may be: a quarter of a history
/// page's budget, so one message with its author and ids always fits a
/// page.
pub const MAX_CHAT_BYTES_LIMIT: usize = protocol::MAX_CHAT_TEXT_BYTES;

/// Admission control. These are the real bandwidth ceiling: worst-case
/// server egress ≈ `max_sharers × max_viewers_per_stream × stream bitrate`
/// (plus voice, which is negligible). Defaults: 8 × 16 × ~4 Mbit/s ≈
/// 512 Mbit/s at full tilt — a hosted relay's uplink; size these to
/// yours instead of discovering the limit live mid-movie-night. Admins
/// bypass them (`BYPASS_LIMITS`).
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LimitSettings {
    /// Concurrent screen shares allowed.
    pub max_sharers: usize,
    /// Viewers allowed per stream.
    pub max_viewers_per_stream: usize,
    /// Cameras on at once in one channel (1.5).
    pub max_cameras_per_channel: usize,
    /// Chat messages longer than this (bytes) are truncated. At most
    /// [`MAX_CHAT_BYTES_LIMIT`]: one message must fit a history page.
    /// 4000 by default, which the apps know: they send up to 2,000
    /// characters and stop at 4,000 bytes.
    pub max_chat_bytes: usize,
    /// Per-client *transfer* budget: KiB of accepted uploads — files,
    /// pictures, and the legacy chat-image relay — per sliding minute.
    /// Bytes are the resource: a 4 MiB picture costs as much as forty
    /// 100 KiB ones. Uploads that would cross the budget are refused
    /// outright; `0` disables uploads entirely. (Was
    /// `max_image_kb_per_minute`; the old name still reads.)
    #[serde(alias = "max_image_kb_per_minute")]
    pub max_transfer_kb_per_minute: usize,
    /// Server-wide transfer budget, KiB per sliding minute, over all
    /// clients; `0` disables uploads entirely. Chat pictures and stored
    /// files are counted apart, and the files' never under the file cap
    /// (50 MB), or the largest file could never be sent. (Was
    /// `max_image_kb_per_minute_global`.)
    #[serde(alias = "max_image_kb_per_minute_global")]
    pub max_transfer_kb_per_minute_global: usize,
    /// Relay pacing for chat images, KiB per second *per receiver*.
    /// Images are re-chunked and trickled out at this rate so a big
    /// image never floods a receiver's downlink queue — that queue is
    /// shared with voice, and flooding it is what made calls stutter
    /// during uploads. Values below 64 are treated as 64. At the
    /// default 1024, a 2.5 MB image takes ~2.5 s per receiver.
    pub media_relay_kb_per_sec: usize,
    /// Per-user chat rate limit: at most `burst` messages in any
    /// `per_secs` window. A person typing fast fits; a paste loop
    /// does not.
    pub chat: ChatLimit,
}

/// Sliding-window chat rate limit (spec §1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatLimit {
    pub burst: u32,
    pub per_secs: u64,
}

impl Default for ChatLimit {
    fn default() -> Self {
        Self {
            burst: 5,
            per_secs: 5,
        }
    }
}

/// Where the server keeps its Ed25519 identity key and certificate.
#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct IdentitySettings {
    /// Directory for `identity.key`, `identity.pem`, `retired/` and
    /// uploaded client logs (`logs/`). Created on first start. Keep it
    /// on persistent storage: the key *is* the server's identity, and
    /// every client pins it.
    pub dir: String,
}

/// The `SQLite` store (spec §1). `enabled: false` keeps everything in
/// memory for the session: roles, invites, bans and channels still
/// work until the process exits, and history, DMs, files and the
/// admin CLI do not exist.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistenceSettings {
    pub enabled: bool,
    /// The database file. Blobs live in a `blobs/` directory next to
    /// it. Keep both with the identity key: `server backup` archives
    /// them together.
    pub path: String,
    pub history: HistorySettings,
    pub files: FileSettings,
    pub avatars: AvatarSettings,
    pub telemetry: TelemetryRetention,
    /// Depth of the write queue between the relay tick and the
    /// persistence thread. Writes past it are dropped and counted
    /// rather than ever blocking the tick. Not written to the config
    /// file: tests lower it to provoke drops; leave the default.
    #[serde(skip_serializing)]
    pub write_queue: usize,
    /// `recording.retain_days`, handed to the persistence thread's
    /// retention pass (1.5). Set from the `recording:` section, never
    /// read from this one.
    #[serde(skip)]
    pub recording_retain_days: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct HistorySettings {
    /// General-chat messages replayed to a joining client.
    pub replay: u16,
    /// Messages older than this are pruned hourly.
    pub retain_days: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct FileSettings {
    /// Per-file size cap.
    pub max_mb: u32,
    /// Per-user upload volume per day.
    pub per_user_daily_mb: u32,
    /// Total blob storage; oldest unreferenced blobs are evicted
    /// first, then uploads are refused.
    pub total_cap_gb: u32,
    /// Unreferenced blobs older than this are deleted.
    pub retain_days: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct AvatarSettings {
    pub max_kb: u32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct TelemetryRetention {
    /// Telemetry rows older than this are pruned hourly.
    pub retain_days: u32,
}

/// Policy for channels created from the client (spec §5). The base
/// list stays in `channels:` and hot-reloads as before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserChannelSettings {
    /// UI-created channels one organizer may own at a time (admins are
    /// exempt).
    pub max_per_user: u16,
    /// A UI-created channel empty for this long is deleted unless its
    /// creator marked it permanent.
    pub temporary_after_min: u32,
    /// The config channel idle users are moved to. Omit to disable
    /// auto-AFK; when set, it must name a channel in `channels:`.
    pub afk_channel: Option<String>,
    /// Default idle timeout before the move; a channel may set its own.
    pub afk_after_min: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct LoggingSettings {
    /// `error`, `warn`, `info` (the default), `debug` or `trace`; or
    /// env_logger's directives, for one module more than the rest:
    /// `info,server::recorder::transcribe=debug` logs each stretch the
    /// transcriber heard.
    pub level: String,
    /// The statistics block every this many seconds (0 = off).
    pub stats_interval_secs: u64,
    /// One `link:` line per connected client every this many seconds
    /// (0 = off): the relay's view of that client's link — QUIC path
    /// RTT, congestion window, transport-level loss, bytes in/out, video
    /// groups abandoned because that client fell behind (with the cause:
    /// superseded by the next keyframe, deadline, unacknowledged finish —
    /// `upstream` resets mirror the sharer's own and are not the
    /// client's fault), and the voice packets received vs. the
    /// sender's sequence numbers (what listeners actually miss). Meant
    /// to be lined up by timestamp against the client's own `link:`
    /// lines and its `telemetry:` samples. ~9 clients at 2 s is a few
    /// hundred lines a minute; raise it or set 0 outside diagnosis.
    pub link_stats_interval_secs: u64,
    /// Log the periodic `telemetry:` samples clients send (§9.1). Off
    /// still accepts the messages; they are just not written out.
    pub telemetry: bool,
    /// Log file, rotated at 5 MiB, in addition to stderr. Empty
    /// disables it — the right setting in a container, where the
    /// runtime captures stderr and the working directory need not be
    /// writable. An unwritable path is a warning, never a failure.
    pub file: String,
}

/// The top-level keys of a config file the server does not read. Serde
/// skips them without a word, so a misspelt section, or one a version
/// dropped (1.0's `authentication`), would
/// go unnoticed.
fn unknown_sections(contents: &str) -> Vec<String> {
    let Ok(serde_yaml::Value::Mapping(file)) = serde_yaml::from_str(contents) else {
        return Vec::new();
    };
    let Ok(serde_yaml::Value::Mapping(known)) = serde_yaml::to_value(Config::default()) else {
        return Vec::new();
    };
    file.keys()
        .filter_map(serde_yaml::Value::as_str)
        .filter(|key| !known.contains_key(*key))
        .map(str::to_owned)
        .collect()
}

impl Config {
    /// The config in `path`, and a line for the log about each section
    /// of it this server does not read. Returned and not logged: at
    /// startup the file is read before the logger exists, since it says
    /// where the log goes.
    ///
    /// # Errors
    /// Unreadable file or invalid YAML.
    pub fn from_file<P: AsRef<Path>>(
        path: P,
    ) -> Result<(Self, Vec<String>), Box<dyn std::error::Error>> {
        let path = path.as_ref();
        let contents = fs::read_to_string(path)?;
        let config = serde_yaml::from_str(&contents)?;
        let ignored = unknown_sections(&contents)
            .into_iter()
            .map(|key| {
                let file = path.display();
                if key == "authentication" {
                    format!(
                        "{file} has an `authentication:` section; since 1.1 it is ignored — \
                         invites are the only door"
                    )
                } else {
                    format!("{file}: `{key}:` is not a section this server reads; ignored")
                }
            })
            .collect();
        Ok((config, ignored))
    }

    /// Write this config to a YAML file.
    ///
    /// # Errors
    /// Serialization or write failure.
    pub fn save_to_file<P: AsRef<Path>>(&self, path: P) -> Result<(), Box<dyn std::error::Error>> {
        let contents = serde_yaml::to_string(self)?;
        fs::write(path, contents)?;
        Ok(())
    }

    /// # Errors
    /// `server.host` is not an IP address.
    pub fn socket_addr(&self) -> Result<SocketAddr, std::net::AddrParseError> {
        format!("{}:{}", self.server.host, self.server.port).parse()
    }

    /// Check the limits and user-channel policy for values that would
    /// silently disable a feature or divide by zero.
    ///
    /// # Errors
    /// A human-readable description of the first problem found.
    pub fn validate_policy(&self) -> Result<(), String> {
        let chat = self.limits.chat;
        if chat.burst == 0 || chat.per_secs == 0 {
            return Err(format!(
                "limits.chat: burst {} per {} s would refuse every message — \
                 both must be at least 1",
                chat.burst, chat.per_secs
            ));
        }
        if self.user_channels.afk_after_min == 0 {
            return Err("user_channels.afk_after_min must be at least 1".to_string());
        }
        if self.user_channels.temporary_after_min == 0 {
            return Err("user_channels.temporary_after_min must be at least 1".to_string());
        }
        if let Some(afk) = self.user_channels.afk_channel.as_deref() {
            let afk = afk.trim();
            if !self.channels.iter().any(|ch| ch.name.trim() == afk) {
                return Err(format!(
                    "user_channels.afk_channel '{afk}' is not in the channels list — \
                     add it there, or omit the key to disable auto-AFK"
                ));
            }
        }
        if self.persistence.enabled && self.persistence.path.trim().is_empty() {
            return Err("persistence.path is empty".to_string());
        }
        let rec = self.recording;
        if ![48_000, 24_000, 16_000].contains(&rec.sample_rate_hz) {
            return Err(format!(
                "recording.sample_rate_hz: {} — use 48000, 24000 or 16000",
                rec.sample_rate_hz
            ));
        }
        if rec.max_minutes == 0 || rec.max_minutes > protocol::recording::MAX_RECORDING_MINUTES {
            return Err(format!(
                "recording.max_minutes: {} — between 1 and {} (a WAV holds 4 GiB)",
                rec.max_minutes,
                protocol::recording::MAX_RECORDING_MINUTES
            ));
        }
        // Checked whether or not `transcribe` is on, so turning it on
        // later never meets a setting that was wrong all along.
        match (
            rec.transcribe_model.takes_language(),
            rec.transcribe_language,
        ) {
            (true, None) => {
                return Err(format!(
                    "recording.transcribe_language is missing — {} is told the language \
                     spoken: add its two-letter code (es, en, de…)",
                    rec.transcribe_model
                ));
            }
            (false, Some(lang)) => {
                return Err(format!(
                    "recording.transcribe_language: {lang} — {} detects the language and \
                     can't be told it: remove the key, or set transcribe_model: canary",
                    rec.transcribe_model
                ));
            }
            _ => {}
        }
        if self.persistence.write_queue == 0 {
            return Err("persistence.write_queue must be at least 1".to_string());
        }
        Ok(())
    }

    /// The `host:port` clients should dial, for the invite string.
    #[must_use]
    pub fn public_endpoint(&self) -> String {
        self.server.public_address.clone().unwrap_or_else(|| {
            let host = if self.server.host == "0.0.0.0" || self.server.host == "::" {
                "<public-ip>".to_string()
            } else {
                self.server.host.clone()
            };
            format!("{host}:{}", self.server.port)
        })
    }

    /// Validate the channel list and return the lobby's index (the
    /// entry [`with_lobby`] appends).
    ///
    /// Enforced here (at startup, loudly) rather than tolerated at join
    /// time: empty/duplicate names, `user_limit: 0`, and more than
    /// [`MAX_CHANNELS`] channels are all config mistakes the operator
    /// should fix, not states the server should limp through.
    ///
    /// # Errors
    /// A human-readable description of the first problem found.
    pub fn validate_channels(&self) -> Result<u16, String> {
        validate_channel_list(&self.channels)
    }

    /// The channel list as announced to clients, lobby included
    /// (passwords reduced to a `has_password` flag; they never cross
    /// the wire).
    #[must_use]
    pub fn channel_infos(&self) -> Vec<protocol::ChannelInfo> {
        channel_infos_of(&with_lobby(&self.channels))
    }
}

/// The wire form of a channel list: ids are positions.
#[must_use]
pub fn channel_infos_of(channels: &[ChannelSettings]) -> Vec<protocol::ChannelInfo> {
    channels
        .iter()
        .enumerate()
        .map(|(i, ch)| protocol::ChannelInfo {
            id: i as u16,
            name: ch.name.trim().to_string(),
            has_password: ch.password.is_some(),
            user_limit: ch.user_limit,
        })
        .collect()
}

/// Validate a candidate channel list (config and UI channels, without
/// the lobby) and return the lobby's index, i.e. where [`with_lobby`]
/// puts it. Shared by startup ([`Config::validate_channels`]) and hot
/// reload, which must vet a new list *before* swapping it in — a bad
/// edit to a running server is rejected here and never applied.
/// `default: true` is accepted and ignored (pre-1.1.5 files carry
/// it): connecting lands in the lobby, whatever the file says.
///
/// # Errors
/// A human-readable description of the first problem found.
pub fn validate_channel_list(channels: &[ChannelSettings]) -> Result<u16, String> {
    if channels.is_empty() {
        return Err(
            "channels: list is empty — omit the key entirely for a single 'General'".to_string(),
        );
    }
    if channels.len() > MAX_CHANNELS {
        return Err(format!(
            "channels: {} channels configured, maximum is {MAX_CHANNELS}",
            channels.len()
        ));
    }
    let mut seen = std::collections::HashSet::new();
    let mut flagged_default = false;
    for (i, ch) in channels.iter().enumerate() {
        let name = ch.name.trim();
        if name.is_empty() {
            return Err(format!("channels[{i}]: name must not be empty"));
        }
        if !seen.insert(name.to_string()) {
            return Err(format!("channels[{i}]: duplicate channel name '{name}'"));
        }
        if ch.user_limit == Some(0) {
            return Err(format!(
                "channels[{i}] '{name}': user_limit 0 makes the channel unjoinable — \
                     omit the key for unlimited"
            ));
        }
        if ch.default && !flagged_default {
            flagged_default = true;
            log::warn!(
                "channels[{i}] '{name}': 'default: true' is ignored since 1.1.5 — everyone \
                 connects into the lobby and picks a channel; drop the key"
            );
        }
    }
    Ok(channels.len() as u16)
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server: ServerSettings::default(),
            network: NetworkSettings::default(),
            limits: LimitSettings::default(),
            identity: IdentitySettings::default(),
            persistence: PersistenceSettings::default(),
            logging: LoggingSettings::default(),
            channels: default_channels(),
            user_channels: UserChannelSettings::default(),
            recording: RecordingSettings::default(),
        }
    }
}

impl Default for ServerSettings {
    fn default() -> Self {
        Self {
            name: "Baucord Server".to_string(),
            host: "0.0.0.0".to_string(),
            // 51000 since 1.1.5: some ISP gateways classify UDP/5000
            // into a policed class (the Movistar case in the session
            // guide); the 50000+ range is where voice apps live.
            port: 51000,
            public_address: None,
            greeting_message: "Welcome to the server!".to_string(),
        }
    }
}

impl Default for NetworkSettings {
    fn default() -> Self {
        Self { max_clients: 64 }
    }
}

impl Default for LimitSettings {
    fn default() -> Self {
        Self {
            max_sharers: 8,
            max_viewers_per_stream: 16,
            max_cameras_per_channel: 12,
            max_chat_bytes: 4000,
            // 4 MiB/min per client (four full-size images or a pile of
            // stickers), 16 MiB/min for the room — bursty enough for a
            // meme volley, bounded enough that a handful of spammers
            // can't multiply into hundreds of MB/min of relay egress.
            max_transfer_kb_per_minute: 4096,
            max_transfer_kb_per_minute_global: 16_384,
            media_relay_kb_per_sec: 1024,
            chat: ChatLimit::default(),
        }
    }
}

impl Default for PersistenceSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            path: "data/baucord/baucord.db".to_string(),
            history: HistorySettings::default(),
            files: FileSettings::default(),
            avatars: AvatarSettings::default(),
            telemetry: TelemetryRetention::default(),
            write_queue: 4096,
            recording_retain_days: 0,
        }
    }
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            replay: 50,
            retain_days: 90,
        }
    }
}

impl Default for FileSettings {
    fn default() -> Self {
        Self {
            max_mb: 50,
            per_user_daily_mb: 500,
            total_cap_gb: 20,
            retain_days: 30,
        }
    }
}

impl Default for AvatarSettings {
    fn default() -> Self {
        Self { max_kb: 256 }
    }
}

impl Default for TelemetryRetention {
    fn default() -> Self {
        Self { retain_days: 30 }
    }
}

impl Default for UserChannelSettings {
    fn default() -> Self {
        Self {
            max_per_user: 2,
            temporary_after_min: 30,
            afk_channel: None,
            afk_after_min: 30,
        }
    }
}

impl Default for IdentitySettings {
    fn default() -> Self {
        Self {
            dir: "data/baucord".to_string(),
        }
    }
}

impl Default for LoggingSettings {
    fn default() -> Self {
        Self {
            level: "info".to_string(),
            stats_interval_secs: 30,
            link_stats_interval_secs: 2,
            telemetry: true,
            file: "server.log".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_pass_policy_validation() {
        Config::default()
            .validate_policy()
            .expect("defaults are valid");
    }

    #[test]
    fn afk_channel_must_exist_in_the_channel_list() {
        let mut config = Config::default();
        config.user_channels.afk_channel = Some("AFK".to_string());
        let err = config.validate_policy().expect_err("missing AFK channel");
        assert!(err.contains("afk_channel"), "{err}");
        config.channels.push(ChannelSettings {
            name: "AFK".to_string(),
            default: false,
            password: None,
            user_limit: None,
        });
        config.validate_policy().expect("AFK channel present");
    }

    fn with_speech(model: SpeechModel, language: Option<Language>) -> Config {
        let mut config = Config::default();
        config.recording.transcribe_model = model;
        config.recording.transcribe_language = language;
        config
    }

    #[test]
    fn canary_without_a_language_is_rejected() {
        let err = with_speech(SpeechModel::Canary, None)
            .validate_policy()
            .expect_err("canary is told the language");
        assert!(err.contains("transcribe_language is missing"), "{err}");
    }

    #[test]
    fn a_language_for_parakeet_is_rejected() {
        let err = with_speech(SpeechModel::Parakeet, Some(Language::Es))
            .validate_policy()
            .expect_err("parakeet can't be told");
        assert!(err.contains("detects the language"), "{err}");
    }

    #[test]
    fn canary_with_a_language_passes() {
        with_speech(SpeechModel::Canary, Some(Language::Es))
            .validate_policy()
            .expect("canary told spanish is valid");
    }

    #[test]
    fn the_speech_choice_reads_from_yaml() {
        let config: Config = serde_yaml::from_str(
            "recording:\n  transcribe: true\n  transcribe_model: canary\n  transcribe_language: es\n",
        )
        .expect("parse");
        assert_eq!(
            config.recording.speech(),
            Some(Speech {
                model: SpeechModel::Canary,
                language: Some(Language::Es),
            })
        );
    }

    #[test]
    fn a_language_the_models_do_not_know_fails_to_parse() {
        let parsed: Result<Config, _> = serde_yaml::from_str(
            "recording:\n  transcribe_model: canary\n  transcribe_language: ja\n",
        );
        assert!(parsed.is_err(), "ja is not one of the 25");
    }

    #[test]
    fn recordings_without_transcripts_have_no_speech() {
        assert_eq!(Config::default().recording.speech(), None);
    }

    #[test]
    fn the_transcript_names_the_model_and_the_language_it_was_told() {
        let speech = Speech {
            model: SpeechModel::Canary,
            language: Some(Language::Es),
        };
        assert_eq!(speech.label(), "canary-1b-v2 int8, told es (ramble-core)");
    }

    #[test]
    fn a_zero_chat_limit_is_rejected() {
        let mut config = Config::default();
        config.limits.chat.burst = 0;
        assert!(config.validate_policy().is_err());
    }

    #[test]
    fn new_sections_round_trip_through_yaml() {
        let mut config = Config::default();
        config.persistence.enabled = false;
        config.persistence.history.replay = 25;
        config.user_channels.max_per_user = 3;
        config.limits.chat.burst = 9;
        let yaml = serde_yaml::to_string(&config).expect("serialize");
        assert!(
            !yaml.contains("write_queue"),
            "tuning knob must stay out of the file"
        );
        let back: Config = serde_yaml::from_str(&yaml).expect("parse");
        assert!(!back.persistence.enabled);
        assert_eq!(back.persistence.history.replay, 25);
        assert_eq!(back.persistence.write_queue, 4096);
        assert_eq!(back.user_channels.max_per_user, 3);
        assert_eq!(back.limits.chat.burst, 9);
    }

    /// The template a new Docker host starts from (the website's
    /// deployment guide): it must load, pass the checks the server
    /// runs at startup, and say what its comments say. Serde ignores
    /// unknown keys, so a misspelt one would otherwise go unnoticed.
    #[test]
    fn the_example_config_loads_as_documented() {
        let yaml = include_str!("../../../config/baucord.example.yaml");
        let config: Config = serde_yaml::from_str(yaml).expect("parse");
        config.validate_policy().expect("policy");
        config.validate_channels().expect("channels");
        assert_eq!(config.server.port, 51000);
        assert_eq!(config.public_endpoint(), "203.0.113.5:51000");
        assert_eq!(config.logging.file, "");
        assert_eq!(config.logging.link_stats_interval_secs, 0);
        assert_eq!(config.identity.dir, "/app/data");
        assert!(config.persistence.enabled);
        // Where the relative default put it in the container (WORKDIR
        // /app), now independent of it.
        assert_eq!(config.persistence.path, "/app/data/baucord/baucord.db");
        assert_eq!(config.persistence.history.retain_days, 90);
        assert_eq!(config.persistence.files.retain_days, 30);
        assert_eq!(config.persistence.telemetry.retain_days, 30);
        let names: Vec<&str> = config.channels.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["General", "Gaming"]);
    }

    #[test]
    fn sections_the_server_does_not_read_are_named() {
        let yaml = "server:\n  port: 1\nauthentication:\n  secure: true\nchanels: []\n";
        assert_eq!(unknown_sections(yaml), ["authentication", "chanels"]);
        let example = include_str!("../../../config/baucord.example.yaml");
        assert!(unknown_sections(example).is_empty());
        assert!(unknown_sections("not: [valid").is_empty());
    }

    #[test]
    fn a_pre_1_1_config_loads_with_the_new_defaults() {
        let yaml = "server:\n  name: old\nchannels:\n  - name: Lobby\n    default: true\n";
        let config: Config = serde_yaml::from_str(yaml).expect("parse");
        assert!(config.persistence.enabled);
        assert_eq!(config.user_channels.max_per_user, 2);
        assert_eq!(config.limits.chat.per_secs, 5);
        assert_eq!(config.limits.max_sharers, 8);
    }
}
