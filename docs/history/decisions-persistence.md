# Accounts, history, files and the server's rules: the decision log to December 2026

> Moved word for word from PERSISTENCE-SPEC.md §11 and §12. It is a record: nothing here is kept up to date.
> One row per decision, with what still holds, is `docs/DECISIONS.md`.
> `§n` below is a section of PERSISTENCE-SPEC.md, and §11 and §12 are here.

## 12. Decisions taken

- **Profile is its own variant (1.1.2, in use).** §10's
  `UserDetails { …, profile }` predates 1.1.0 shipping `UserDetails`
  with four positional fields, and the protocol crate forbids a
  fifth. The look travels as `UserProfile { client_id, profile }`
  right after each `UserDetails` (batch after `Init`), changes as
  `ProfileUpdated { user_id, profile }`, refusals as `ProfileDenied {
  ReservedColor | LowContrast | RateLimited | Locked | BadAvatar }`;
  all behind `PROFILES`. A live rename is `SetNickname { name }` →
  `UserRenamed { client_id, name }` / `RenameDenied { Taken |
  Invalid | RateLimited }` under the same bit, checked with the
  `Hello` name rules. The avatar rides §7's blob messages
  (`UploadBegin/Accept/Chunk/Done/Rejected`, `FetchBlob`,
  `BlobChunk`, `BlobMissing`, bit `BLOBS`), which for now admit only
  avatar-sized images (`avatars.max_kb`); files as cards, daily
  quotas and eviction land on the same messages later. The lock is
  the `profile` restriction; `profile_locked` on the user row stayed
  unused, and migration 7 dropped it. Chat rows carry names only, by choice — the tile lives in
  the roster and the hover card.
- **Kick forgets, ban blocks (1.1, in use).** A kick is not a
  restriction: it closes the session and deletes the person's device
  keys and roles, so they need a new invite and come back as whatever
  it grants. There is nothing to lift. A ban is the `server`
  restriction (user, key, address; optional `until`), lifted by
  `/unban` or the CLI. §4.1's "join revoked until an admin lifts it"
  is therefore the ban.
- **No invite links.** People are told an address, a port and a code;
  `baucord://` was dropped because a portable app registers no scheme
  and the link was unreadable when spoken. §3.1's link form is gone.
- **Admins edit admins.** `SetRoles` allows equal rank (the last admin
  still keeps `admin`); kick, ban and mute keep refusing an equal or
  higher rank.
- **`min_role` channels stay listed.** Wire ids are list positions, so
  a per-client list would let two clients disagree on what id 3 is.
  Everyone sees every channel; `ChannelDetails.min_role` tells the
  client what to hide, and `JoinChannel` is where it is enforced.
- **Config channels are not renamed from the UI.** The file is the
  source; a rename made in memory would not survive the next reload.
  `EditChannel` on a config channel answers `ConfigOwned`.
- **Progress accrues on the tick.** Once a minute over at most 64
  sessions is cheaper than the events it would take to move it to the
  persistence thread, and it works with persistence off.
- **Disconnect reaches anyone; kick and ban spare administrators
  (1.1.3, in use).** §4.1's rank rule stays for mutes, restrictions,
  roles and purges. A disconnect costs the target a reconnect, so
  anyone holding `DISCONNECT` may drop anyone but themself. A kick or
  a ban is refused only when the target holds `ADMIN`; equal or
  higher rank below that is fair game — the built-in admins are the
  people who can undo it, and they are the ones protected. The
  roster menu mirrors this (`menu::UserFacts::is_admin`).
- **A new wire variant gets a new feature bit.** Postcard is
  positional: a client that negotiated a bit and then meets a variant
  appended later under the same bit cannot decode it and the
  connection is lost. `UserProgress` therefore rides `PROGRESS_ALL`,
  not `PROGRESS` (a 1.1.0 client has the latter), and `RoleList`
  rides `ROLE_LIST`, not `ROLES`. The rule going forward: append the
  variant, allocate a bit, gate the send on it.
- **Everyone's xp is on the wire (1.1.1, in use).** §9.1's
  `UserDetails.level` alone cannot draw a bar, so `UserProgress {
  client_id, xp, level }` (behind `PROGRESS`) goes to a newcomer for
  the whole roster (itself included), to everyone for a newcomer, and
  to everyone once a minute for each user whose xp moved — at most
  64² small control messages a minute. The client derives the
  fraction with `progress::xp_for_level` / `cost_of_level`, so the
  curve stays a server-side formula.
- **Chat earns xp again (1.1.4).** The first cut gave none for a
  message, so there was nothing to spam for; 1.1.4 brought back
  §9.1's 1 xp per message, counted after the chat rate limit and added
  at the minute flush (`XP_MESSAGE`), which bounds what spam can earn.
- **The replay ring serves memory mode too.** With persistence off a
  joiner still gets the last `history.replay` of this run from the
  ring; only paging beyond it is empty. The "server forgets" notice
  stays.
- **The default channel is a lobby (1.1.5, decided 2026-09-16).**
  Connecting no longer exposes you. The lobby is not a config
  channel: the server appends one of its own (empty name, so it can
  collide with nothing; `config::with_lobby`) after the config and UI
  channels, and `default: true` in a file is ignored with a warning
  (decided 2026-09-17: a room named "Lobby" is a room). The lobby is
  a waiting room: from it you see the channel list with
  everyone in the channels your role can see, and you read General —
  but nobody sees you. The server leaves lobby members out of `Init`'s
  memberships, sends no `UserJoined`/`UserDetails` for them, reports
  them offline in DM presence, relays no voice from them (as the AFK
  channel already does), shows them no shares and accepts none from
  them, and grants them no xp. The moment a lobby user picks a
  channel, the server announces them (`UserJoined`, `UserDetails`,
  membership) and the client renders **"X joined <channel>"**
  (`chat-user-joined-channel`) instead of "X joined"; disconnecting
  from a channel renders "X left"; disconnecting from the lobby
  renders nothing, because nothing was ever announced. Admin moves and
  the auto-AFK keep their own lines. Posting in General from the
  lobby is allowed: a message carries the name, so posting is a
  choice to be seen, the same as joining. DMs work both ways. There
  is no "step out" action — leave a channel by disconnecting, or move
  to AFK; to be invisible again, disconnect and reconnect. The
  client's *automatic* reconnect (after a blackout) rejoins the
  channel it was in, remembered password included; a manual connect
  or a relaunch lands in the lobby. The client hides the lobby row
  and shows "not in a channel" at the top of the list, only when the
  server advertises feature bit `LOBBY` (bit 16) — against an older
  server nothing is hidden. Older clients on a new server simply
  never see lobby users, render their own lobby row empty, and —
  like everyone — must pick a channel to be heard; the greeting
  message is the operator's place to say so during the rollout. The
  admin panel lists lobby users with channel "lobby"; kick, ban and
  `MoveUser` reach them by name; `max_clients` counts them. `ChannelKick`
  sends its target to the lobby, which is what "out" now means.
- **No xp in the AFK channel either (1.1.5).** The presence minute
  accrues only in a channel that is neither the lobby nor AFK; the
  other sources already need company and cannot occur in either.
- **An image is a message with a blob (1.1.5).** Its menu is *Open
  image*, *Save image*, *Copy image*, then *Delete* under the same
  author-or-moderator rule as text, never *Edit*. The server always
  allowed this; only `app-core::menu` returned early for images.
- **Badges: gold is a colour, the band is the permission (1.1.5).**
  Gold joins the role-badge palette (admins assign badges, so a gold
  badge signifies what the admin says it does); the name *band* stays
  `GOLD_NAME`'s. The built-in admin badge turns green, as a theme
  token.
- **Drag a user onto a channel (1.1.5).** A `DragArea` on the user
  row, a `DropArea` on each channel row, `AdminCommand::MoveUser` on
  drop; the drag exists only for sessions holding `MANAGE_CHANNELS`,
  which the server enforces regardless. Full or gated targets answer
  with the existing `ChannelDenied` reasons.
- **The LIVE chip opens the viewer (1.1.5).** Same path as the
  context menu's "Watch stream".
- **`delete-messages` is its own permission (1.1.5, decided
  2026-09-17).** Bit 23, name `delete-messages`, in the admin set and
  therefore available to custom roles; `AdminCommand::DeleteMessage`
  needs it and nothing else, and nothing implies it — `RESTRICT`
  included, so a custom role that could delete by restricting keeps
  restricting and loses deleting until the box is ticked. DMs stay
  undeletable for everyone. The panel lists it by name like the rest.
- **Log level in Settings → General (1.1.5).** `logging.level` in
  `settings.json` (`error`…`trace`, default `info`), applied live
  through `log::set_max_level` with env_logger's filter left open;
  `RUST_LOG` in the environment overrides the setting entirely. The
  echo-cancellation design is in `AEC-SPEC.md`.
- **S1. Blocks, reports, deleting one's account (1.2, bit `SAFETY`
  17; `protocol::safety`, migration 0004, `server/safety.rs`).** What
  the stores require of an app where people talk to each other
  (PRODUCTION-PLAN MOB-4, MOB-14).
  - *Block* is per account, on every device of it, until undone:
    `Block`/`Unblock { user }` → the whole list back as `Blocks`
    (also on join, after `RoleList`), at most 250 — what fits that
    one message at the longest names (it was 1,000, and past about
    270 the list stopped arriving; review 2026-10-14 SRV-4). The relay skips
    the blocked person's voice to the blocker's sessions
    (`blocked_pairs`, recomputed with the rest of enforcement); DMs
    and files between the two are refused both ways with
    `DmFailReason::Unavailable` ("You can't message this person",
    `NoPermission` for a client without the bit). Their General posts,
    pictures, files and edits are not sent to the blocker's sessions
    (`audience_of`). A `SAFETY` session gets General text as
    `ChatFrom { from, msg }` — the author's account, which a lobby
    poster's `UserDetails` would not give — and the client hides the
    rest by account: history pages, their DM conversation, a block
    made with their rows on screen (rows carry `Meta.author`), their
    stream, speaking ring and LIVE chip. The blocked person is not
    told. Unblocking shows new messages; the hidden ones come back on
    the next connect. Block changes: 30 a minute per account.
  - *Authors* (`ServerMessage::Authors`, `AuthorInfo`; `SAFETY`
    sessions): a session in the lobby is named to nobody, so its post
    used to arrive from "User…" with no picture, and a history row by
    someone offline had a name but no look. Now a name and a look go
    first: before a post, picture, file or DM from a session nobody
    was told about (in the lobby, or gone before a stored DM is
    delivered; with its `client_id`, which the client's name table
    takes), before every history page (its authors but the reader) and
    before the DM list (the other ends). Nothing about presence. The
    client keeps looks by account for the session (`author_looks`,
    everyone seen online included, so a picture outlives its owner's
    leaving); the pictures themselves were already on disk by hash
    (`avatar_cache_dir`), fetched once per picture.
  - *Report* a message (General, or a DM the reporter is in — checked
    against the stored conversation, so a guessed id does not expose
    someone else's) or a person, with a reason (`ReportReason`, eight,
    append-only) and a note ≤ 500 bytes; ten per ten minutes. The
    server copies the text as it was (≤ 2,000 bytes; a file's name),
    stores the report, sends the moderators online (`ADMIN_CHANNEL` and
    `RESTRICT`) an `AuditLine` with a 160-character excerpt, and keeps
    only the reason in the on-disk audit. `ReportAck` answers the
    reporter. The panel's Reports tab (`ListReports`, `ResolveReport`;
    `RESTRICT`) lists them, as many of the newest as fit one control
    message; `/reports` and `/resolve` are the same on a phone.
    Resolved reports go with the history window. A report whose store
    lookup lands after either account was deleted is dropped.
  - *Delete my account* (`DeleteAccount` → `AccountDeleted`, then the
    session ends; `AccountDeleteRefused::LastAdmin` for the only admin)
    is the purge, at once: the user, keys, roles, profile, progress,
    the messages they posted, their DM conversations whole (both sides,
    files included), read
    marks, telemetry, invites, blocks either way, reports about them,
    uploaded logs (named `<name>-<user id>-<session>-<time>.log` since
    1.2). Files are shared by content, so the purge counts references:
    what the account's posts, conversations and avatar held is
    released (`Notice::RefsReleased` to the running server), a file
    nothing points at any more goes, and their own upload that someone
    else's post or avatar is also using stays, without an uploader.
    Reports they filed stay without the reporter; audit lines they
    made stay without the actor; restrictions on them go with the
    account (FK cascade). Left as is: channels they created keep their
    id as owner, so the same key back with a new invite owns them
    again. A DM the store accepted after the
    purge is not delivered and the purge runs again. The client keeps
    the server entry (a new invite gets back in) and drops its channel
    passwords.
  - Terms of use are the app's, not a server's: connecting is
    agreeing, and the connect card says so under Settings/Quit with a
    link (`web/terms.html`; `terms-notice`, `terms-link`). Nothing is
    stored; a settings file with the test builds' `terms_version`
    still loads. A server's own rules go in its greeting.

- **S2. The 2026-10 review on the server (1.3.0, decided
  2026-10-16).** *Schema 7* (§2): the unused columns and the telemetry
  blobs dropped, one way — a backup taken before the upgrade is the
  way back (CHANGELOG). *Transfers* (§7): a bucket for pictures and one
  for files. *A stale policy snapshot is never taken*: one read before
  the tick's own latest writes is asked for again at once, then after a
  1 s pause, and after three such pauses every 4 s
  (`RELOAD_PATIENCE`), the policy in memory kept meanwhile, until a
  snapshot holds those writes — taking one dropped a ban made from the
  panel 3–4 s earlier from memory until the next reload (P1-12). *A file's count after a
  timeout*: a file DM whose store answer timed out keeps its reference
  (the row may have been written) and asks the store, behind every
  write already sent, how many rows point at the file
  (`Query::BlobRefs` → `Answer::Count`, `Persist::ask_behind_writes`);
  the count in memory becomes that, plus what changed in memory since
  (P2-24). *History pages*: `limits.max_chat_bytes` is capped at a
  quarter of a history page's budget (`MAX_CHAT_BYTES_LIMIT`, with a
  warning), and a stored row too long for a page alone goes cut short
  rather than as an empty page that said "more" (P2-26). *Roles*: the
  CLI's role creation keeps to the panel's 100 (`policy::MAX_ROLES`,
  `PersistError::TooManyRoles`), and a CLI restriction's reason is
  clipped as the panel's is (P3-65). *Config*: the Docker example
  writes `persistence.path` out (`/app/data/baucord/baucord.db`, where
  the relative default put it under `WORKDIR /app`), and a top-level
  section the server does not read is named in a warning at startup
  — 1.0's `authentication` among them, whose settings went with this
  batch.

The first draft's decisions, in short (the entries above refine them):

- Chat is general + DMs; no per-channel text (schema leaves the door open).
- Guests: icon + tooltip from `UserJoined { kind }`; the name is never altered.
- Files: 50 MB per file, 500 MB per user per day, 20 GB total.
- Identity is the device key, TS3-style: no registration, no passwords.
  Invites admit guests by default; admins can mint member codes and
  raise people from there. Channel creation is the `organizer` role,
  two channels per user.
- Invites are the only door, in both modes. No password anywhere:
  1.0 clients get "update baucord", 1.1 clients get "needs an invite".
- Policy (roles, invites, restrictions, channels) is always available
  in memory; persistence on also writes it to SQLite and switches on
  the data features. The config file is never written by the process.
- Bootstrap is a one-shot admin invite printed in the startup log, in
  both modes; "first key is admin" is gone (unsafe under auto-reconnect).
- A user never loses access on their own — only kick or ban; revoking
  a code only stops new joins.
- Everyone, guests included, can set a name color, a name style and an
  avatar; colors pass a contrast check. The gold band is reserved for
  the `GOLD_NAME` permission (the admin role's, grantable to custom
  roles) and enforced by the server; apart from that, colors never
  signify a role. Role badges are icons from the key's roles (1.1.3).
- Disconnect, kick and ban are three actions: disconnect keeps access
  (rejoin in one click), kick deletes the keys and roles (a new invite
  gets back in), ban also blocks the device and address. None of them
  auto-reconnects; all keep the user row.

- **Recordings are the server's, delivered by Server (1.5, in use).**
  Native, not a bot: the relay copies the voice it already forwards in
  a recording channel to a recorder thread, which mixes one WAV. Who
  counts as recorded: anyone in the channel at any moment while it
  runs. Each gets an access row and the file arrives as
  `RecordingReady` in a "Server" conversation in their DMs (the
  client's own, never in General); the bytes are served to those
  people alone, on `FetchBlob` and `FetchBlobFrom`. Removing it from
  one's list deletes only that person's access. A recording holds a
  file reference while its row exists, so the general file retention
  never takes it and no message's deletion touches it;
  `recording.retain_days` (default 30) prunes the rows and with them
  the files, and **0 keeps them forever**. A start is refused while
  anyone in the channel runs a client without `RECORDING`, and such a
  client cannot join a channel while it records — nobody is recorded
  without the REC label in front of them. The label reads "REC" in
  every language; "Recording" is translated. Start and stop are
  audit lines (`recording.start`, `recording.stop`, `recording.fail`)
  and activity lines for everyone. Bits `CHANNEL_CLOCK` 20,
  `RECORDING` 21, `LARGE_BLOBS` 22, `CAMERA` 23; permissions `RECORD`
  1<<24 (admins, the `recorder` role) and `CAMERA` 1<<25 (members).
- **The channel timer is not persisted (1.5).** A restart drops every
  session, so every room empties and every timer would restart anyway.
- Wire changes are new variants only (postcard is positional); 1.0
  clients are refused with "update baucord"; a legacy `authentication:`
  section is warned about and ignored.
- No CLI with persistence off; `Admin` commands on the wire from
  1.1.0. Progress (xp/levels) replaces achievements.

## 11. Delivery plan — status

All of it shipped, one release at a time, none touching the media
path: 1.1.0 the foundation (persistence, invites and keys, roles and
restrictions, history, channels from the UI, telemetry, the admin
CLI), 1.1.1 DMs, 1.1.2 profiles, 1.1.3 custom roles, files and the
admin panel, 1.1.4 the rest (retention, purge, restore, the admin
channel). SESSION-GUIDE.md §3 lists what each one carried.

**Later, if ever:** channel topics, reserved names, a manual away
toggle shown in the roster, animated avatars, anything built on
progress (a leaderboard, level-gated invites), `Auth::Account` only
if a server ever wants people rather than devices.

Deliberately not taken from TeamSpeak: nested channel trees and
spacers (a flat list is right at this scale), whisper lists, the
granular permission matrix (a bitset is enough), identity security
levels (invites gate entry), priority speaker (revisit with a
share-time use case).

Testing follows the existing pattern: every server behavior is an
`e2e.rs` scenario on the simulator with a real SQLite file in a temp
dir — "guest cannot DM", "ban takes effect mid-session", "files are
posted as cards and replayed", "persistence thread stalled for 10 s:
voice unaffected, writes counted as dropped".

