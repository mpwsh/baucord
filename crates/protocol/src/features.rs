//! Capability bits exchanged in `Hello.features` / `Welcome.features`.
//!
//! `postcard` is positional and not self-describing: adding a field to a
//! struct, or sending an enum variant the peer does not know, breaks
//! decoding. So within one ALPN version every addition is a *new
//! message* that a peer sends only if the other side announced the bit.
//! Bits are allocated here and **never reused**.
//!
//! A peer's effective feature set is the intersection of what it
//! announced and what the other side announced ([`negotiate`]).

/// Client → server telemetry samples and events (§9.1).
pub const TELEMETRY: u64 = 1 << 0;
/// The server honors `Hello.client_key` and persists identities.
pub const IDENTITY: u64 = 1 << 1;
/// Profiles and avatars.
pub const PROFILES: u64 = 1 << 2;
/// Chat history replay.
pub const HISTORY: u64 = 1 << 3;
/// Roles and permissions.
pub const ROLES: u64 = 1 << 4;
/// Progress: xp and levels (`UserDetails.level`, `ProgressUpdate`).
/// Bit 5 was reserved for achievements, which no server ever
/// announced; progress replaces them.
pub const PROGRESS: u64 = 1 << 5;
/// Content-addressed blob fetches (files, avatars).
pub const BLOBS: u64 = 1 << 6;
/// Invite codes as the door: `Auth::Key` / `Auth::Invite`, the
/// `NeedInvite` / `InviteInvalid` / `Banned` refusals, `Session`.
pub const INVITES: u64 = 1 << 7;
/// Direct messages.
pub const DM: u64 = 1 << 8;
/// Channels created and managed from the client.
pub const CHANNELS_UI: u64 = 1 << 9;
/// Admin commands over the wire and the admin channel.
pub const ADMIN: u64 = 1 << 10;
/// Everyone's xp on the wire (`UserProgress`), for the card's bar.
/// Its own bit rather than [`PROGRESS`]: a 1.1.0 client negotiated
/// that one and cannot decode the variant appended in 1.1.2.
pub const PROGRESS_ALL: u64 = 1 << 11;
/// The role table on the wire (`RoleList`): custom roles by name.
pub const ROLE_LIST: u64 = 1 << 12;
/// Files in conversations (spec §7): `SendFile`, `FileMessage`,
/// `HistoryAttachments`, and the upload path open to any type.
pub const FILES: u64 = 1 << 13;
/// The admin panel's commands (spec §8): `AuditLog`, roles over the
/// wire, `ListBlobs`/`DeleteBlob`, `ServerStats`.
pub const ADMIN_PANEL: u64 = 1 << 14;
/// The audit as it happens (`AuditLine`), for the admin channel.
pub const ADMIN_FEED: u64 = 1 << 15;
/// The default channel is a lobby (DECISIONS.md S15): a session there
/// is announced to nobody until it joins a channel. The server
/// behaves this way for every session; the bit tells a client that
/// it may hide the lobby row and render "joined <channel>".
pub const LOBBY: u64 = 1 << 16;
/// Blocking, reporting and deleting one's own account (1.2,
/// [`crate::safety`]): `Block`/`Unblock`/`Report`/`DeleteAccount`,
/// `Blocks`/`ReportAck`/`AccountDeleted`/`AccountDeleteRefused`, the
/// Reports admin commands, and `DmFailReason::Unavailable`.
pub const SAFETY: u64 = 1 << 17;
/// The client needs no `VoiceReceiverReport` for an interval in which
/// the relay expected none of its voice (1.2.1). A server sends the
/// report every two seconds to everyone, the lobby included, and a
/// client without this bit reads a missing one as a stalled link; with
/// it, a session that says nothing is sent nothing on a clock — which
/// is what lets a phone's radio rest in the lobby.
pub const QUIET_REPORTS: u64 = 1 << 18;
/// An admin listing longer than one message (1.2.1): the rows that do
/// not fit `AdminResult` arrive before it, as `AdminRows` under the
/// same request id, and the client joins them. A session without this
/// bit is sent the first rows only — every shipped client dropped a
/// larger answer unread.
pub const ADMIN_PAGES: u64 = 1 << 19;
/// The channel timer (1.5): `ChannelClock`.
pub const CHANNEL_CLOCK: u64 = 1 << 20;
/// Voice channel recording (1.5, [`crate::recording`]): start, stop,
/// the REC label, recordings delivered by Server.
pub const RECORDING: u64 = 1 << 21;
/// Streamed downloads of files of any size (1.5): `FetchBlobFrom`,
/// `BlobPart`. A recording is larger than the 50 MiB a whole-blob
/// fetch carries.
pub const LARGE_BLOBS: u64 = 1 << 22;
/// Cameras (1.5): the camera messages and the second video track.
pub const CAMERA: u64 = 1 << 23;
/// The newest line of each DM with the conversation list (1.5):
/// `ConversationPreviews`, for the Messages inbox.
pub const DM_PREVIEW: u64 = 1 << 24;
/// A recording's transcript (1.7.0, [`crate::recording::TranscriptFile`]):
/// `RecordingTranscript`, its files delivered by Server after the WAV.
pub const TRANSCRIPTS: u64 = 1 << 25;
/// The server records the people who are in the channel when Record is
/// pressed, and nobody who joins later (2.0). Servers before it record
/// whoever is there, with the same messages: the app marks a newcomer as
/// not recorded only where this says so.
pub const FIXED_RECORDINGS: u64 = 1 << 26;

/// Every bit, named, in the order they were added: the sets below and
/// the tests walk it. It was three hand-kept lists, and the test that
/// the bits are distinct had missed `TRANSCRIPTS`. A new bit
/// goes here, and joins both sets unless it is left out by name.
pub const ALL: &[(&str, u64)] = &[
    ("TELEMETRY", TELEMETRY),
    ("IDENTITY", IDENTITY),
    ("PROFILES", PROFILES),
    ("HISTORY", HISTORY),
    ("ROLES", ROLES),
    ("PROGRESS", PROGRESS),
    ("BLOBS", BLOBS),
    ("INVITES", INVITES),
    ("DM", DM),
    ("CHANNELS_UI", CHANNELS_UI),
    ("ADMIN", ADMIN),
    ("PROGRESS_ALL", PROGRESS_ALL),
    ("ROLE_LIST", ROLE_LIST),
    ("FILES", FILES),
    ("ADMIN_PANEL", ADMIN_PANEL),
    ("ADMIN_FEED", ADMIN_FEED),
    ("LOBBY", LOBBY),
    ("SAFETY", SAFETY),
    ("QUIET_REPORTS", QUIET_REPORTS),
    ("ADMIN_PAGES", ADMIN_PAGES),
    ("CHANNEL_CLOCK", CHANNEL_CLOCK),
    ("RECORDING", RECORDING),
    ("LARGE_BLOBS", LARGE_BLOBS),
    ("CAMERA", CAMERA),
    ("DM_PREVIEW", DM_PREVIEW),
    ("TRANSCRIPTS", TRANSCRIPTS),
    ("FIXED_RECORDINGS", FIXED_RECORDINGS),
];

/// Every bit in [`ALL`] but those in `except`.
const fn all_but(except: u64) -> u64 {
    let mut bits = 0;
    let mut i = 0;
    while i < ALL.len() {
        bits |= ALL[i].1;
        i += 1;
    }
    bits & !except
}

/// What a 1.1 client can do: it logs in by key, presents invites,
/// renders roles and restrictions, replays history, shows progress,
/// makes channels — and every bit since. Not [`ADMIN`], which no
/// shipped build announced.
pub const CLIENT_1_1: u64 = all_but(ADMIN);
/// What a 1.1 server offers: keys are the login, invites the door,
/// roles decide what a session may do, it keeps history — and every
/// bit since, as the client.
pub const SERVER_1_1: u64 = all_but(ADMIN);

/// What every peer must announce: the bits that the app and the bots'
/// gateway both do, all there since 1.5.0. A server refuses a `Hello`
/// that lacks one with `BadHello`, which every app since 1.0 shows as
/// "update baucord", and the app reads a `Welcome` that lacks one as an
/// outdated server. So none of these is asked about again.
///
/// The bits left out are capabilities: the gateway declines them on
/// purpose, and each is still a question (`has_feature`).
///
/// Listed one by one: a new bit must never join it by itself.
pub const FLOOR: u64 = IDENTITY
    | PROFILES
    | HISTORY
    | ROLES
    | PROGRESS
    | BLOBS
    | INVITES
    | DM
    | CHANNELS_UI
    | PROGRESS_ALL
    | ROLE_LIST
    | FILES
    | LOBBY
    | SAFETY
    | QUIET_REPORTS
    | CHANNEL_CLOCK
    | RECORDING;

/// Bits both sides announced.
#[must_use]
pub const fn negotiate(ours: u64, theirs: u64) -> u64 {
    ours & theirs
}

/// Whether `bit` is in `features`.
#[must_use]
pub const fn has(features: u64, bit: u64) -> bool {
    features & bit != 0
}

/// Whether every one of `bits` is in `features`.
#[must_use]
pub const fn has_all(features: u64, bits: u64) -> bool {
    features & bits == bits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negotiate_is_the_intersection() {
        let both = negotiate(TELEMETRY | IDENTITY, TELEMETRY | CAMERA);
        assert_eq!(both, TELEMETRY);
        assert!(has(both, TELEMETRY));
        assert!(!has(both, IDENTITY));
    }

    #[test]
    fn the_floor_is_in_what_the_app_announces() {
        assert_eq!(FLOOR.count_ones(), 17);
        assert_eq!(FLOOR & !CLIENT_1_1, 0);
        const { assert!(FLOOR < DM_PREVIEW, "nothing after 1.5.0") };
    }

    #[test]
    fn bits_are_distinct() {
        for (i, (name, a)) in ALL.iter().enumerate() {
            assert_eq!(a.count_ones(), 1, "{name} is not one bit");
            for (other, b) in &ALL[i + 1..] {
                assert_eq!(a & b, 0, "{name} and {other} share a bit");
            }
        }
    }
}
