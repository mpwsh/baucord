# baucord — the road to production

What is left, in one list, with ids. Written 2026-10-07 from a review
of the whole repository; brought up to 2.0.0 on 2026-12-29.

## 0. How to use this file

- Every item has an id (`SEC-3`), a priority, an effort, the evidence
  (file:line **as of 2026-10-07** — grep the symbol if lines moved), a
  fix sketch and what "done" means. P0 = must be fixed before the
  service is opened to strangers or a store; P1 = soon after; P2 = worth
  doing, or worth knowing.
- Effort: S = an afternoon, M = a few days, L = a week or more.
- When an item is done, take it out of its list and add one line, with
  the date, at the end of `docs/history/production-plan-done.md`. When
  one of the decisions in §6 is taken, write it there and give it a row
  in `docs/DECISIONS.md`.
- A "review P1-5" in an item is a finding of an earlier review:
  `docs/history/` says which (production-plan-done.md, §2a). A new
  finding that stays open gets an id of this file.
- Items marked *(review)* were found by reading code and not reproduced;
  confirm the failure before a large fix.

## 1. The verdict

The core is good: a sans-IO transport tested on a simulated network,
bounded media paths, a relay that never decodes media, a persistence
thread the tick never waits on, honest platform audio (echo
cancellation verified on the stream actually opened), and careful
mobile work.

What stands between this and "production for strangers":

1. **Any client — some even before logging in — can exhaust the
   server's memory, disk or connection slots** (SEC-2…SEC-5). Today the
   defence is that only friends hold invites.
2. **The desktop self-updater checks a file's SHA-256, not a
   signature** (UPD-1). The sums come from the same bucket as the files:
   whoever gets the bucket key, the domain or a CI action still gets code
   execution on every desktop that clicks Update.
3. **Releases wait for the tests**: one workflow checks, builds and
   publishes everything together (REL-1 has what is left).
4. **Crashes in the field are invisible** (OPS-2).
5. **Malicious content from other users** can exhaust a client's audio
   buffers (CLI-3). Pictures and video are bounded.
6. **Phones in the stores.** Google Play is mostly Play Console work
   (PLAY-STORE.md) plus MOB-16 and MOB-17. The App Store is not decided;
   it would need MOB-19.

## 2. Milestone A — safe to expose (do first)

### Server, protocol, transport

- [ ] **SEC-2 [P0][M] Connection slots can be exhausted from one
  address.** *In part, 2026-10-12 (review P3-5):* unadmitted
  connections have a budget of their own (a quarter of `max_clients`,
  16–64 seats), capped at eight per address (an IPv6 /64 counts as
  one), with a QUIC `Retry` once half the seats are taken;
  `one_address_cannot_fill_the_waiting_room` is the test asked for
  below. *2026-10-14:* a handshake that never finishes gives its seat
  back after 10 s (it held it for quinn's 30 s idle timeout), and a
  connection is counted under the address it arrived from, not one it
  migrated to before saying a word. *Left:* a rate per address, and
  the Hello deadline (still 10 s, for lossy links). The original finding: `peer_count() >= max_peers` refuses new connections and
  counts handshaking, Hello-pending and closing peers alike
  (`transport/src/driver.rs` ~687, ~817); a connection that never says
  Hello lives 10 s (`server.rs` ~90, ~913); the per-IP limit only
  counts failed invites. ~26 connections/s fill the 256 slots of the
  production config (`max_clients`; the default 64 fills at ~6/s). Fix: a
  separate small budget for unadmitted connections, a per-IP
  concurrent cap and rate, QUIC `Retry` above a threshold, a shorter
  Hello deadline. Done when a sim test with one hostile address
  opening connections in a loop leaves room for a legitimate client.
- [ ] **SEC-3 [P0][M] No output caps and few rate limits on control
  messages.** Outgoing control/signal queues have no byte or age bound
  (`driver.rs` ~954); `FetchHistory` (up to 200 messages per call,
  `history.rs` ~128), `FetchBlob` (no permission check, copies the
  whole blob per request, duplicate fetchers accumulate —
  `profiles.rs` ~581–668), `Speaking`/`AudioState`/`ScreenShareStop`
  (broadcast to everyone, `server.rs` ~2092) are unlimited. A client
  that stops reading its stream pins the replies in server memory.
  Fix: per-session token buckets per message class (drop and count,
  disconnect on sustained abuse); cap queued control bytes per peer
  (close past ~2 MB or 5 s); coalesce speaking/audio state per tick;
  `FetchBlob` behind a permission, one fetch per hash, frames encoded
  once and shared. Done when e2e tests prove each limit.
- [ ] **SEC-4 [P0][S] A stalled video stream grows server memory without
  bound.** Items for stream N+1 queue while stream N stays untagged
  (`driver.rs` ~1761–1800, ~1723) and reading continues, returning flow
  credit. Fix: cap bytes per stream and per peer, drop a stream untagged
  after ~1 s, or stop reading while blocked. Sim test.
- [ ] **SEC-5 [P0][M] Disk and memory fill through uploads, telemetry
  and logs.** Avatar-sized uploads skip permission, the `upload`
  restriction, quotas and transfer budgets and stay cached forever
  (`profiles.rs` ~326–348, ~505); `TelemetryEvent` has no rate limit
  and stores up to 64 KiB per row (`server.rs` ~2264); log uploads need
  no permission, their 10-minute limit is keyed by session and
  forgotten on reconnect, the folder has no cap and the write happens
  on the tick (`server.rs` ~1577–1625). Fix: avatars need `UPLOAD` and
  a per-user quota and rate, cache only referenced blobs; truncate and
  rate-limit telemetry per user; key log uploads by user, cap the
  folder, write off the tick.
- [ ] **SEC-6 [P1][S] No per-sender packet rate on the voice relay**
  (`relay.rs` ~123–163, guests can speak). A token bucket (~100
  packets/s) before fan-out, system audio too.
- [ ] **SEC-7 [P1][S] Chat images are copied once per recipient** in
  `send_media` (`driver.rs` ~1085): a 10 MiB image to 256 clients holds
  ~2.5 GiB. *In part, 2026-10-14:* the relay frames a picture once
  (`transport::frame_media`) and every receiver's stream queues the
  same bytes, which go to quinn by reference. *Left:* cap queued media
  bytes per peer.
- [ ] **SEC-8 [P1][S] Members can mint unlimited-use invites at will**
  (`server.rs` ~2167–2214; members hold `CREATE_INVITES`). Cap
  `max_uses` and live invites per member, rate-limit new users per
  address and globally, prune expired invites.
- [ ] **SEC-9 [P1][S] The persistence queue can be starved, and a dropped
  write logs its `Debug`** — a `StoreBlob` prints its bytes (up to
  50 MB → a ~200 MB log line on the tick), an `InsertInvite` prints a
  live code (`persistence/mod.rs` ~673–686). A priority lane for policy
  writes (bans, users, invites), a redacted `Debug`, a rate-limited
  warning; DM reads separated from history spam.
- [ ] **SEC-10 [P1][S] The logs hold private data and grow without
  bound.** Every General message verbatim at info (`server.rs` ~1985),
  DM sender/recipient, invite codes (server ~1162, ~2201; client
  `network.rs` ~1504 — and the client log can be uploaded), one `link:`
  line per client every 2 s by default, client-triggerable lines with
  no rate limit, newlines in chat that forge log lines; the logger
  writes synchronously on the tick.
  Stop logging content and codes, default `link_stats_interval_secs`
  to 0 (on when diagnosing), rate-limit per-client lines, escape
  newlines.
- [ ] **SEC-11 [P2] Smaller server items** *(review)*: channel passwords
  plain, compared in variable time, no attempt limit (`server.rs`
  ~2661); a moderator can lift their own mute/restriction
  (`moderation.rs` ~432); the telemetry prune scans without an index,
  audit rows and invites are never pruned; look-alike and
  zero-width names pass; creating a channel past the cap stores it
  before failing. (Done 2026-10-14: the wall clock catches up after a
  pause, `server restore` takes only plain relative blob paths, and
  the TLS key log needs `BAUCORD_TLS_KEYLOG=1` beside `SSLKEYLOGFILE`.)

### Client

- [ ] **CLI-3 [P1][S] The audio packet buffer has no slot cap** and its
  time cap trusts sender timestamps (`audio/src/transport/
  packet_buffer.rs` ~192–262), on the real-time output worker. Cap ~64
  slots per peer and refuse sequence numbers far ahead of the playhead.
- [ ] **CLI-5 [P1][S] Reconnect unmutes.** `teardown_connection` clears
  mute and deafen (`frontend/src/app/session.rs` ~196) and the
  automatic reconnect puts the user back in the room live. Keep both
  across reconnects and re-apply after `VoiceControl::Start`.
- [ ] **CLI-6 [P1][S] `settings.json` is written in place** *(done
  2026-10-12 but for showing the parse error in the UI: it is logged,
  the file is kept as `settings.json.corrupt`, and the `.bak` loads.)*
  (`client/src/config.rs` `Settings::save`) and a parse failure falls
  back to defaults silently, so a crash mid-write loses every server,
  password and pin (the next connect trusts on first use again). Write
  to a temporary file and rename, keep a `.bak`, log and show parse
  errors.
- [ ] **CLI-7 [P1][S–M] The identity key is easy to lose.** Release
  builds keep the config beside the executable when it is writable, so
  unpacking the next release elsewhere makes a new user; import
  overwrites the key without a backup and with default permissions.
  Use the platform folder unless a `portable` marker exists; back up
  before import; 0600. *2026-10-16 (review 2026-10, P2-17):* when the
  settings move to another folder, `identity.key` and `avatar.png` go
  with them (where the new folder has none); they were left behind and
  the user was silently someone new.
- [ ] **CLI-9 [P1][S] A device that will not come back should say
  so.** Since 2026-10-08 a side that failed to reopen is retried
  (`input_pending`, `output_pending`), so a lost device no longer
  silences the session for good — after 2 s, then backing off to a
  minute and starting over on any device event (2026-10-16, review
  2026-10 P2-38: every 2 s for hours was a thread and a warning each).
  Left: a `DeviceLost/Restored` event, and the mic button showing it.
- [ ] **CLI-11 [P0][S] Windows lowers other apps while baucord is in
  voice** (user reports, 1.1.7). The echo canceller's Communications
  streams trigger Windows' "reduce other sounds by 80 %" (AEC-SPEC
  §4.6). Since 2026-10-07 each voice stream asks Windows not to duck
  others (AEC-SPEC E11). Left: verify on Windows 11, speakers, Echo
  cancellation Auto: music playing, join voice — the music must keep
  its volume, and both `Native WASAPI capture/render:` lines read
  `do-not-duck=requested`. Windows 10 cannot be helped this way. If 11
  still ducks: the software canceller (AEC-SPEC §8) or Auto keeping
  speakers off the call path — decide then. Meanwhile users:
  `control mmsys.cpl,,3` → "Do nothing", or on headphones Echo
  cancellation → Off. 2026-10-12 (AEC-SPEC E14, §4.6 table): plain
  streams no longer open through the Communications role (1.2.1 would
  have ducked headphone users on "Default"), baucord's own sessions
  opt out of being lowered, and the render line logs the user's
  Windows setting — ask a reporter for their two `Native WASAPI`
  lines. Windows 10 on speakers, decided 2026-10-12: keep the
  platform canceller and say so (AEC-SPEC E15) — Settings → Audio
  shows a notice with a button to Windows' Sound dialog whenever the
  opt-out was not granted and Windows is set to lower, and a toast
  points there once per install. Not ducking at all on Windows 10
  takes our own canceller on plain streams (AEC-SPEC §8); not now.
  *2026-10-16 (review 2026-10, P1-5):* the call path is wanted in
  a voice room only, on every platform — connecting turned every
  other app down on Windows 10 speakers for the whole session, the
  lobby included; and in a room the call-path streams open their
  endpoint by id, not through the Communications role (AEC-SPEC E16),
  for the reports that watching a stream on Windows 11 still lowered
  other apps. Neither run on Windows yet: the `[10-16]` lines of
  `DEVICE-CHECKLIST.md` — lobby on speakers, other apps keep their
  volume; in a room, whether they are lowered (if not, E15's notice
  can go).
- [ ] **CLI-16 [P2][M] Desktop voice latency: what is left.** The
  2026-10-08 review: native WASAPI cost nothing (event-driven, MMCSS,
  20 ms render buffer). Our code adds ~74 ms one way; the estimate
  mouth to ear is 135–175 ms. First: measure (a clap test, and
  buffer depths in the voice summary). Then LAT-1 (late packets push
  playback 20 ms
  later) and LAT-3 (the 32 KiB datagram send buffer holds seconds, not
  ~200 ms). LAT-2 (share audio waited for the video tick) is done
  (1.2.1). Also seen:
  a sharer's own voice lost 45 % beside a collapsed video uplink
  (CLI-13's session) — voice and video share the congested
  window, and LAT-3 is part of the answer. Parked until the Play
  release is out.
- [ ] **CLI-10 [P2] Smaller client items** *(review)*: auto-reconnect
  gives up after ~60 s (5 tries) — phones on a train need longer;
  server addresses must be IP literals (no DNS — also an App Review
  problem on Apple's IPv6-only network); start-minimized plus an
  update prompt never connects; `with_app` is a
  plain `borrow_mut` that a synchronous Slint callback could re-enter;
  chat memory is bounded by rows, not bytes; release symbols are
  stripped so panic backtraces have no names.

### Updates

- [ ] **UPD-1 [P0][M] Sign what the updater installs.** Since 2.0 it
  checks the zip's SHA-256 against `baucord-v<version>-SHA256SUMS`
  (`fetch_checksum`), which catches a broken or mixed-up file but not
  someone who can write to the bucket. Left: sign that list with an
  offline ed25519/minisign key, embed the public key and verify before
  extracting; `https_only`; scope the bucket token to release objects;
  replace the unpinned upload action (`release-train.yml`, `web.yaml`)
  with a pinned `aws s3 cp`. `baucord.com/version` stays a bare version
  string (DECISIONS V10).
- [ ] **UPD-2 [P2][S] The update download does not resume.** A lost
  connection starts it over, with no retry. The companion binary is
  replaced after the main one, so a failure between them leaves half an
  update.
## 3. Milestone B — release integrity, licensing, operations

- [ ] **LEG-1 [P1][S] Pin the FFmpeg source.** Decided 2026-10-09
  (§6, 1): a desktop build as a whole is GPL-3.0, and its notices
  say so and name the exact sources (LEG-3); x264 is pinned
  (`X264_COMMIT`). *2026-10-16 (review 2026-10, P3-38):* every desktop
  ships FFmpeg 7.1.2 (Linux and macOS built 7.1.1, Windows vcpkg's
  7.1.2), the tarball is checked against `FFMPEG_SHA256` in
  `release.yml` — a digest computed from the HTTPS download that day,
  **not** checked against FFmpeg's PGP signature — and avfilter and
  swresample are configured out on Linux and macOS and linked nowhere
  (Windows' prebuilt zip still carries them, unused, until the next
  `build-ffmpeg-windows` run; readme.md's local command builds only what
  is linked). Left: `--disable-everything` plus only
  what is used (also less attack surface), and the signature.
- [ ] **LEG-4 [P1] H.264 patent licensing** for encoding/decoding on the
  desktop — a question for counsel, not code.
- [ ] **LEG-5 [P0 for stores][S] The stores' data forms.** The privacy
  policy, the terms and the account-deletion page are written, public
  and linked from the site's footer (`web/privacy.html`, `terms.html`,
  `delete-account.html`; signed 0x0 Studios, support@mpw.sh). They
  cover the apps and the official server; other servers' operators
  answer for their own. Left: Play's Data safety form from
  PLAY-STORE.md §6; the official server's retention and whether
  telemetry needs consent (§6, 3); LEG-6, which would let the policy
  promise less.
- [ ] **LEG-6 [P1][S] What the privacy policy has to admit today.**
  Found writing it (2026-10-08). Each fix shortens a paragraph of
  `web/privacy.html`:
  - The server log writes the text of every chat message
    (`server.rs` ~1985, `[{username}]: {text}`), the names of files
    posted (`files.rs` ~238), who sends DMs to whom and invite codes.
    That is SEC-10; doing it removes a paragraph of the policy.
  - Uploaded client logs (`<data>/logs/`) are never deleted. Prune them
    after 30 days (the purge already takes a deleted account's).
  - The in-app note (`privacy-note`) does not say that the server keeps
    messages, nor that the desktop asks baucord.com for updates and
    fetches pasted image links. Point it at the policy.
  - The deployed server writes its log to stderr; compose keeps
    5 × 10 MB of it, so its age depends on traffic. Keep it for a
    fixed time instead.
- [ ] **REL-1 [P2][S] Clippy does not deny warnings in CI**: the crates
  carry pedantic ones. The gate itself is done: `pr-check.yaml` runs on
  every pull request and push to `main`, and the release train builds
  nothing before it passes on the tagged commit.
- [ ] **REL-2 [P1][M] Code signing on Windows** (Azure Trusted Signing or
  an OV certificate). Unsigned self-replacing executables trip
  SmartScreen and antivirus heuristics. macOS is done: Developer ID and
  notarizing when the secrets are set (macos/README.md).
- [ ] **REL-3 [P1][M] Signing secrets are exposed to build scripts.**
  Android builds without the key in its environment and signs in later
  steps, but on the same runner, so a build script could tamper with the
  signing tools. iOS signs while it builds. Fix: build without secrets
  and sign in a separate job. (Only the train's `publish` job may write
  to the repository.)
- [ ] **REL-4 [P1][S] Pin and verify build inputs.** Actions by SHA
  (`dtolnay/rust-toolchain@stable` is a branch), top-level
  `permissions: {}`, SHA-256 for the FFmpeg, PipeWire and x264 sources
  and the Windows FFmpeg zip on R2. Skia's prebuilt download is
  unverified upstream — note it. *2026-10-16:* the FFmpeg tarball has
  its SHA-256 (LEG-1); the Windows zip's builder
  (`build-ffmpeg-windows.yml.disabled`, kept disabled — the owner's
  decision) now names the object `release.yml` downloads.
  *2026-10-27 (review 2026-10-27, P1-5):* the Windows zip is checked
  against `FFMPEG_WIN_SHA256` before it is unpacked; a push's build
  prints the digest and warns while the pin is empty, a release
  refuses. The zip's provenance is unrecorded (a past builder run or a
  hand upload): the first pin is the digest of what is in the bucket
  today, and the builder prints the digest to pin when it next runs.
- [ ] **REL-6 [P2] Supply chain and release hygiene**: no
  cargo-deny/audit; `serde_yaml` is deprecated; Dependabot PRs merge with no
  CI; no Gradle wrapper checksum; floating NDK, cargo-ndk and runner
  images; the site promises "about 40 MB of RAM" (100–200 MB on macOS and
  Linux); Google Fonts are loaded from Google (privacy).
- [ ] **OPS-1 [P1][S] Deployment leftovers.** The drift itself is
  fixed (2026-10-08). *2026-10-16 (review 2026-10, P3-60, P3-61):*
  `config/baucord.yaml` says port 51000 like the compose file, its 1.0
  room password is gone (the server warns about an `authentication:`
  section, or any section it does not read), and `persistence.path` is
  written out there and in the example (the same file as before, no
  longer relative to the container's working directory). Left: the
  file is still the official server's own, with its public IP: take it
  out of the repo once the host has its own copy (a pull that deletes
  it would break the bind mount, and a changed channel list applies
  live). Also: no `HEALTHCHECK`, no
  `read_only`/`cap_drop`/`no-new-privileges`, base images not pinned
  by digest, amd64 only.
- [ ] **OPS-2 [P1][M] Crash reporting.** Release builds abort on panic
  and write the hook's lines to a local log; native crashes (Skia,
  AAudio, JNI, FFmpeg) leave nothing a user can reach; Android symbols
  are not kept; iOS Ad Hoc builds never reach Xcode's Organizer. Either
  a minidump/Sentry-style reporter (opt-in), or at minimum: symbol
  archives per release, the build id and load address in every log,
  and the Debug tab's "Send log" after a crash.
- [ ] **OPS-3 [P2] Metrics, backups, keys.** A `metrics:` line or a
  Prometheus endpoint from `LinkStats` and the relay stats; a cheap
  health probe (`server --check`); scheduled `server backup`; how long
  a retired identity key keeps vouching (2 years today) and a
  rotation runbook beside `setup.sh`.

## 4. Milestone C — phones in the stores

**Google Play is the goal** (§6, 2): **PLAY-STORE.md** is the process —
account, signing, forms, the 14-day closed test. Left here: MOB-5's Play
side, MOB-16, MOB-17. iPhone builds go to TestFlight from CI. The App
Store is not decided yet.

- [ ] **MOB-5 [P0][S] Play's side of the store pipeline.** Give Play our
  release key as the app signing key, which is also the upload key
  (PLAY-STORE.md §4, the user), and set `PLAY_SERVICE_ACCOUNT_JSON`: the
  release then sends the bundle to the internal track by itself. TestFlight
  works from CI.
- [ ] **MOB-7 [P1][S] Android moves the identity key to a new phone**:
  `allowBackup="false"` no longer covers device-to-device transfer for
  apps targeting 31+. Add `dataExtractionRules` excluding everything
  from cloud backup and device transfer (ANDROID-SPEC §8's intent).
- [ ] **MOB-8 [P1][S] The Activity being destroyed ends the call**
  (`android/src/lib.rs` exits the process): `configChanges` lacks
  `fontScale`, `fontWeightAdjustment`, `navigation`, `colorMode`, …
  (changing the font size mid-call kills it); on Android 10–11 Back on
  the main list finishes the Activity (add `onBackPressed →
  moveTaskToBack(true)`). Keeping the engine alive across Activities
  (D8) is the larger fix.
- [ ] **MOB-9 [P1][M] Phone calls and audio focus.** Android has no
  audio-focus or call-state handling (ANDROID-SPEC §6.5 planned it):
  the room plays over a cellular call and sends silence. iOS reopens
  only on an interruption's *ended*, which does not always come
  (`audio/src/native/avsession.rs` ~240, IOS-SPEC D47). Both: a
  "paused — call" state in the UI, resume on regain.
- [ ] **MOB-10 [P1][M] Losing the network in the background.** On iOS
  the engine stops 900 ms after a loss and the app is suspended before
  the reconnect timer fires; neither phone watches connectivity (§7 in
  both phones' specs); QUIC migration covers small moves. Keep the audio unit
  running (silence) or a background task while reconnecting; a
  connectivity monitor that reconnects on a new network.
- [ ] **MOB-13 [P2] Smaller phone items**: the service notification
  says "Connected" during a reconnect and has no Leave/Mute actions;
  Android does not persist settings on `Stop` (iOS does); the
  predictive-back opt-out (D29) is one Google warns may
  misbehave "in a future release" (no date given; PRD-7);
  keys and settings are plain files (Keystore/Keychain later); the iOS
  log sits in `Documents` (visible in Files, backed up) and holds
  invite codes (SEC-10).
- [ ] **MOB-19 [P1][M] What the iPhone port left undone** (IOS-SPEC
  §4.3, §4.4, §6.2, §6.4, §7, from its first plan): the permission
  strings in Spanish and Portuguese (`InfoPlist.strings`); asking for
  the microphone at the first join (`AVAudioApplication
  requestRecordPermission`) with a link to Settings on a refusal, and
  a connect error that names a refused local-network permission;
  activating the audio session on joining a room and deactivating it
  with `notifyOthersOnDeactivation` on leaving (a podcast resumes);
  *2026-10-16, not built here (review 2026-10, P1-7, P3-14):* the
  permission strings are in the three languages
  (`ios/Resources/*.lproj/InfoPlist.strings`) and the bundle declares
  them; out of a call the session mixes with other apps, and ending a
  call deactivates it with `notifyOthersOnDeactivation`;
  the route control (Settings lists cpal's devices on iOS today; the
  plan maps `AVAudioSessionPort`s onto `audio::route`); DSCP through
  `SO_NET_SERVICE_TYPE` for both address families; dropping the
  image caches on a memory warning.
- [ ] **MOB-16 [P0][S] The Play listing.** Texts (title ≤ 30, short
  ≤ 80, full ≤ 4,000 characters) in en, es-AR, pt-BR; icon 512 × 512;
  feature graphic 1024 × 500; 4+ phone screenshots at 1080 × 1920
  rendered from the UI with demo data.
- [ ] **MOB-17 [P0][S] Reviewer access.** A long-lived `member` invite
  on the official server, a channel with history, written steps for
  Play's App access section; the server kept up through every review.

## 5. Milestone D — product

- [ ] **PRD-1 Push notifications** (FCM and APNs) — the only way to tell
  someone who is *not connected* that a DM arrived or a call started.
  Needs a gateway (the relay must not hold Apple/Google keys for every
  self-hosted server — likely an official push relay the servers call,
  opt-in per server), device-token registration over the protocol
  (new feature bit), per-user preferences, and the privacy text.
  Design doc first. Today's notifications work only while the app is
  connected.
- [ ] **PRD-2 Replies/threads and reactions** on messages (from
  `todos`): wire variants under new feature bits, persistence columns,
  UI.
- [ ] **PRD-3 A feedback tab** (from `todos`): a text box plus "attach
  logs" (Settings → Debug's upload exists), stored on the server, an
  admin-panel tab to read them.
- [ ] **PRD-4 Desktop notifications** for DMs and mentions when the
  window is not focused (the phones' `notify` hook has no desktop
  twin yet; DM unread also clears in a background window — no focus
  tracking).
- [ ] **PRD-5 Platform gaps**: Wayland screen capture is xcap's
  screenshot fallback (a few fps), no Wayland detection; macOS capture
  goes through xcap's deprecated `CGWindowList` API (ScreenCaptureKit is
  the replacement); system audio in a share is
  a stub on macOS/Linux; no AEC on macOS (the VPIO backend is the
  answer, AEC-SPEC §9) or Linux; macOS encodes with x264 on the CPU.
- [ ] **PRD-6 Carried over from the old lists**: identity-changed
  accept/reject dialog; connection-quality indicator; per-channel
  speaking indicators (today global); paste an invite string on the
  connect screen; `ServerLimits` on the wire (grey the `+` at the cap);
  scroll anchoring on "load earlier" (the view stays near the top
  but not on the message it showed); arrow keys in the context menu;
  `PreferredAddress` (move clients off an old port); the audio ladder
  holding 32 kbps under flat-RTT loss (RED ×3 instead of stepping
  down); quinn's ack-frequency for share viewers (~500 ACKs/s upstream
  today); the video group's finish-ack deadline (500 ms + 2·RTT),
  tuned once `sharing` lines show which cause abandons groups;
  timestamps on stream audio (real A/V sync); telemetry additions;
  memory retention on macOS/Linux (docs/history/session-guide-rules.md,
  "Memory on macOS/Linux"; mimalloc is not the answer — measured
  2026-10-16: it never sees Skia's copy of
  each frame, which goes through C `malloc`); simulcast or per-viewer
  rungs; a relay keyframe
  cache; hardware decode on the desktop; hot-reload beyond
  `channels`; channel topics, reserved names, an away toggle
  (PERSISTENCE-SPEC §11 "later").
- [ ] **CAM-1 [P1][S] Cameras, on real machines.** The desktops' (nokhwa's
  Media Foundation, AVFoundation and V4L2) and since 2.0 the phones'
  (Camera2 through the NDK and MediaCodec; AVFoundation and VideoToolbox)
  are written. Done = DEVICE-CHECKLIST's camera lines hold on each.
  Offer the vendored nokhwa fixes upstream and drop
  `third_party/nokhwa-bindings-*`.
- [ ] **BLOB-2 [P2][M] Resuming a streamed download** across a
  reconnect (the server takes `FetchBlobFrom { offset }`; the client
  starts over today and empties `downloads-partial/` at launch), and
  saving a recording on the phones straight to the share sheet without
  a second copy.
- [ ] **REC-2 [P2][S] Stereo or per-speaker tracks** — a recording is
  one mono mix today; a multi-track WAV (or a zip of one WAV per
  speaker) is the next ask from people who edit podcasts.
- [ ] **PRD-7 The Android 16 predictive-back API** and the mobile
  `.slint` root (ANDROID-SPEC §9) when the shared one stops fitting.
- [ ] **PRD-8 [P2] Rough edges**: the hover cursor over links is blocked
  under a `StyledText`, and a right-click on formatted text opens no
  menu.
- [ ] **PRD-9 [P2][M] Every watched stream decodes on one thread**
  (review P1-6). Two large streams and a grid of cameras share it. A
  thread per stream, or a small pool.
- [ ] **PRD-10 [P2][S] The voice mark never reaches the wire on Linux and
  Android** (review P2-15): `quinn-udp` sends its own byte with every
  packet for ECN, which replaces the socket's DSCP. It needs
  `(dscp << 2) | ecn` from quinn-udp. The log says so
  (`UdpIo::mark_voice`).
- [ ] **PRD-11 [P2][M] The Windows screen capture polls in both
  directions** (review P2-49): the capture worker acquires again at once
  with its queue full, and the share thread ticks 30 to 60 times a second
  over a still screen to find it empty. A `Condvar` one way and a waker
  the other (`crates/video/src/dxgi.rs`).
- [ ] **PRD-12 [P3][S] Turning a camera on opens the device two or three
  times** (review P3-22): to list its formats, to choose, to start.
- [ ] **PRD-13 [P3][M] Recording a keybind names the key by the character
  typed** (review P3-29): the wrong physical key on macOS and Linux with a
  non-US layout. It needs each system's keyboard API.
- [ ] **PRD-14 [P3] On Wayland a minimized window still counts as shown**
  (review P1-1): the compositor reports nothing to winit 0.30. Nothing to
  do before a winit upgrade.
- [ ] **REF-1 [P2] What 2.0.0 left of the December review's
  simplifications** (`docs/history/reviews/2026-12.md`). Not started:
  system-audio capture as one thread (P1-41: Windows only, about 580
  lines fewer, wants a Windows machine to try it on); the picture relay
  of a memory-mode server (P2-100); the audio chain, the store and the
  policy split (P2-97, P2-98, P2-104, P2-112 to P2-115, P2-120, P2-125,
  P2-127, P2-130 to P2-132). None changes what a user sees.
- [ ] **A11Y-1 [P1][S] Turn AccessKit on**: the gate is DEVICE-CHECKLIST
  §0.9.

### Testing debt

- [ ] **TST-1 [P1][M] Fuzzing**: `protocol::frame::Decoder`,
  `transport::der`, `audio` RED decode, `video::annexb::split`, the
  packet buffer, the video reassembler, the decoders.
- [ ] **TST-2 [P1][M] The untested middle**: `client/src/network.rs`
  (3.2k lines, one idle test) — loss classification, reassembly
  limits, session phases; `frontend` has no tests — reconnect and
  backoff, mute across reconnect, updater extraction, settings
  corruption. (The chat pane's scrolling has its harness,
  `tools/chat-scroll-sim`.) **Done of it, 2026-10-12:** `audio`
  device supervision against a stand-in machine — `audio/src/fake.rs`
  and the 51 scenarios of `supervision_tests.rs`, each run under the
  rules of the desktop, Windows, Android or iOS (review P2-55).
- [ ] **TST-3 [P2][M] A load scenario in the simulator**: 200 clients,
  5 sharers, mixed links; assert voice loss and RTT spread.
- [ ] **TST-4 [P1] Device passes the sandbox cannot do**, before each
  phone release: Android 10, 11, 14 and 16; an older and a current
  iPhone; Bluetooth headsets; a phone call mid-session; Wi-Fi ↔
  cellular; screen off for 10 minutes; the notifications. On
  the desktop: watched keybinds per OS, the single-instance guard, the
  tray, `server restore` on a real backup, an image over 10 MiB.
  The list is `DEVICE-CHECKLIST.md`.

## 6. Decisions only you can take

1. **Licences** (LEG-1, LEG-2) — *decided 2026-10-09*: baucord stays
   Apache-2.0; a desktop build as a whole is GPL-3.0 (FFmpeg and x264);
   Slint under its royalty-free licence.
2. **Stores** — *Google Play decided 2026-10-07*: yes, PLAY-STORE.md
   (its §2 holds the decisions it needs). The App Store: still open,
   and it comes with two questions of its own. Push (4, below). And
   the lobby's keep-alive: iOS keeps a connected app alive in the
   background with a silent audio output (`audio/src/lib.rs`, the
   `audio` background mode in `ios/project.yml`; IOS-SPEC D47), which
   App Review knows and rejects under guideline 2.5.4 when no audio
   the user can hear is playing (review P2-29). In a room that mode is
   honest; in the lobby it is not. For the App Store the lobby either
   drops the connection in the background (and PRD-1's push brings the
   user back), or the app is offered outside the store only.
3. **Privacy** (LEG-5): what the official server keeps and for how
   long, telemetry consent, who answers for self-hosted servers.
4. **Push** (PRD-1): run an official push relay, or live with
   "notifications only while connected".
5. **The lobby** (MOB-1) — *decided 2026-10-07* for the phones and
   *2026-12-29* for the desktop: the microphone opens in a voice room
   only (DECISIONS V5). A phone also closes it while muted. The AFK room
   counts as out of a room.
6. **Mute across reconnects and restarts** (CLI-5): assumed yes.
7. **The default branch**: `main` — *taken as decided 2026-10-12*:
   it is what the repository's remote names (`origin/HEAD`), and
   `chunk` no longer exists there. `release.yml` warms its caches from
   it now. Say so if it should be another.
8. **A kick or a ban with the window in the tray** — *decided
   2026-10-12*: the window stays where it is (what review P2-17 left
   it doing).
9. **The sharer's mouse pointer** (review P2-25) — *decided
   2026-10-12*: drawn into a Windows share, on by default. Settings →
   Stream has the switch.
10. **Chat pictures' bytes on disk** (2026-10-14, open). Decoded
   pictures are now kept within 16 MB, those on screen included, but each
   picture's wire bytes stay in memory for as long as its row (0.2–2
   MB, up to 10 MB a GIF): General's 500 rows of a picture-heavy
   evening can still hold tens of MB. Spilling the older ones to a
   cache folder (emptied at start) would bound that — but DM pictures
   would then sit on disk, unencrypted, until the next start. Assumed
   no until you say. (The avatars' cache beside it is kept across
   starts, and holds profile pictures only since 2026-10-16: until
   then every received chat picture, DM ones too, went into it for
   good.)

## 7. Done

`docs/history/production-plan-done.md`, one line per finished item from
here on. What users got is in CHANGELOG.md.
