# Done: finished items of the production plan

> Moved word for word from PRODUCTION-PLAN.md §2a, §7 and §8 in December 2026. A finished item of the plan gets one line at the end of "7. Done" here; the rest is a record and is not kept up to date.
> `§n` below is a section of PRODUCTION-PLAN.md, and §2a, §7 and §8 are here.

## 2a. The 2026-10-10 review

A staff-engineer review of the whole repository at `0516add`
([baucord — staff engineering review](https://claude.ai/code/artifact/8a013ff5-90c8-4a37-8e1f-fe9055a2aa2e)):
7 P0, 22 P1, 62 P2 and 52 P3 items, a wakeup audit and a dead-code list,
each with file:line evidence and a fix. Its ids (`P0-1` … `P3-52`, no
clash with this file's) are the work list for 1.2.1; a finished one gets
a line in §7 naming its id, an open one stays in the review. Where a
review item finished an item of this file, that item left its list.

The second review, of `ui/tray-improvements` at `d2a800d`
([baucord — staff engineering review, October 2026](https://claude.ai/code/artifact/3679c79a-0419-46f3-b4c1-f708bff49621)):
2 P0, 12 P1, 51 P2 and 66 P3 items and a dead-code list. Its ids start
at `P0-1` again, so this file and the code cite them as "review
2026-10, P1-5"; a bare "review P1-5" is the first review's. All of it
was fixed on 2026-10-16 (§7), with what only a device can confirm in
`DEVICE-CHECKLIST.md` **[10-16]**.

## 8. Facts this plan rests on

- **Tests, 2026-10-12, Linux sandbox**: protocol 91 + the versions
  test + 3 wire-pinning tests, transport 61, server 70 unit + 99 e2e,
  client 57, app-core 120, audio 164, video 77 + 6, i18n 2 — all
  green. Six more need a real machine:
  that sandbox does not signal UDP readiness, so the socket-wait tests
  (`transport` `udp::read_waiter_tests`, 3; `client` `inbound_wake`,
  `network_idle.rs`, `network_uploads.rs`) cannot pass there. The
  frontend type-checks for the phones and the desktop. The chat
  pane's scrolling checks (`tools/chat-scroll-sim`) passed again on
  2026-10-12, after the unread UI properties were removed, and once
  more the same day after the fourth batch's `chat.slint` changes.
  Windows-only code in `transport`, `audio`, `video`, `client` and
  `server` type-checks for `x86_64-pc-windows-gnu`, and Android-only
  code in `audio`, `video` and `client` for `aarch64-linux-android`
  (SESSION-GUIDE §1; first done 2026-10-12 — the WASAPI and socket-wait
  changes of the P1s had never been compiled before). Not covered: the
  frontend's Windows and macOS code, anything iOS, the `android` crate
  beyond its JNI module, Gradle and the Java. Nothing was run on a
  device.
- **The release pipeline** (every build first refreshes the
  third-party notices, `licenses.yml`):

  | platform | trigger | build | signing | users update by |
  |---|---|---|---|---|
  | desktop (win-x64, macOS arm64/intel, linux-x64) | release published | GitHub matrix, static FFmpeg 7.1, `--profile deploy --features tray`, link checks | none | in-app updater (unsigned zip from R2) |
  | server image | release published / manual (a tag) | buildx, amd64, distroless, uid 10000 | none | `docker compose pull` |
  | Android | release published / manual | cargo-ndk + Gradle `assembleRelease bundleRelease`, arm64, 16 KB check | the release key, after the build (APK and AAB) | sideloading the APK; Play once listed |
  | iOS | release published / manual | macos-26, Xcode, xcodegen, archive | Ad Hoc profile + certificate | reinstalling the `.ipa` |
  | website | `web/**` or the notices' inputs on main, or after any build | stamps the desktop version | — | — |

## 7. Done

One line each; the spec decision named holds the detail.

- **2026-10-07 — SEC-1**: quinn-proto 0.11.17 → 0.11.19, which fixes a
  remote panic. The old version's datagram workaround (`drop = false`)
  goes with LAT-3.
- **2026-10-07 — notifications on the phones** (ANDROID-SPEC D52,
  IOS-SPEC D50), only while the app stays connected (PRD-1).
- **2026-10-07 — MOB-1**: no microphone in the lobby or while muted,
  on the phones (ANDROID-SPEC D53, IOS-SPEC D51).
- **2026-10-07 — Android release CI** on maintained actions, able to
  rebuild a release by its tag (ANDROID-SPEC D54).
- **2026-10-07 — the documents**: START-HERE.md and this plan, which
  replaced `todo.md`, the `todos` note and SESSION-GUIDE's diary.
- **2026-10-08 — MOB-12**: a watched stream plays through the call
  path on the phones (ANDROID-SPEC D56, IOS-SPEC D52).
- **2026-10-08 — Settings → Debug → Copy log**, and a clipboard on the
  phones (ANDROID-SPEC D58, IOS-SPEC D53).
- **2026-10-08 — MOB-18**: the phones keep up with a 60 fps stream —
  only the shown picture is converted, over several cores (D57), and
  MediaCodec's pictures are paced (D59); the Galaxy A07 then showed
  ~60 fps at 1024x768 and ~58 at 1080p.
- **2026-10-08 — stream logs**: one `viewing …` / `sharing …` line per
  stream every 5 s (SESSION-GUIDE §4 reads them).
- **2026-10-08 — CLI-13**: the video ladder steps down on a collapsed
  uplink (`client/src/screen.rs` `LinkSample`).
- **2026-10-08 — CLI-12, and CLI-9's retries**: Windows asks cpal only
  when the native stream will not open; a side that is not open is
  retried every 2 s.
- **2026-10-08 — CLI-15**: a frame too large to send raises the
  encoder's quantizer floor for the next session; the next AMD log had
  one such frame and none after. If they come back: FFmpeg 8's amfenc
  forces IDRs without a new session, or a 2-byte chunk count (wire v4)
  lifts the 275 KB limit.
- **2026-10-08 — stream audio on the phones**: stereo to mono without
  cancelling (ANDROID-SPEC D60), a backlog drained by playing faster
  (D61).
- **2026-10-08 — MOB-5, Android**: the Play bundle beside the APK, both
  signed after the build (ANDROID-SPEC D62; REL-3 in part).
- **2026-10-08 — OPS-1's drift**: the hosting guide on the website
  (`web/deploy.html`), deploy files that match the readme,
  `config/baucord.example.yaml` with a test, `/deploy/` on the site.
- **2026-10-09 — 1.2.0, what the stores require**: MOB-4 report and
  block, MOB-14 delete my account (PERSISTENCE-SPEC §12 S1), MOB-15
  the terms on the connect card, MOB-11 the foreground service typed
  for Play (ANDROID-SPEC D63), LEG-5's pages (`web/privacy.html`,
  `terms.html`, `delete-account.html`).
- **2026-10-09 — licences**: LEG-1 decided (a GPL-3.0 desktop build,
  x264 pinned); LEG-2, Slint under its royalty-free licence with
  `AboutSlint` in Settings → About; LEG-3, third-party notices in
  Settings → Licenses and `web/licenses.html`, refreshed by CI before
  every build and deploy (`licenses.yml`); every crate declares
  `license = "Apache-2.0"`.
- **2026-10-09 — the server image**: no image had been published since
  1.1.7. The Dockerfile did not copy `third_party/`, where the
  workspace's `[patch.crates-io]` points since 1.1.8 (the vendored
  `wasapi`), so `cargo chef cook` failed on every release; it copies it
  now. Also in `docker.yaml`: *Run workflow* with a tag rebuilds a
  release's image with the current Dockerfile (it used to skip every
  manual run), a pre-release leaves `latest` alone, the tag must match
  the server crate's version; and the Dockerfile no longer fetches its
  syntax frontend from Docker Hub.
- **2026-10-09 — 1.2.0, the rest**: `Authors` (a lobby poster's name,
  offline authors' looks), the chat's stickiness by input with an
  "N new messages" pill (ANDROID-SPEC D66), General's Activity view
  (D65).

- **2026-10-10 — 1.2.1, the review's P0s** (§2a): control messages are
  17 KiB both ways, as every shipped peer already enforced — history
  pages, the DM list and admin answers are cut to fit one message
  (`protocol::keep_prefix_that_fits` and friends) instead of vanishing
  unread at the client (P0-1); refusing an upload names the upload
  restriction, not General's text (P0-2); deleting a role revokes its
  invites and opens its channels in one transaction (P0-3); the prune
  tells the tick which files it deleted, and someone else's file is
  sent once in full before it can be posted again (P0-4); the release
  builds only the desktop and the server (`default-members`, P0-5);
  teardown stops watching every stream (P0-6); links open only when
  they are `http`/`https`, on every host, and the linkifier stops a URL
  at `<`, `>` and `\` — CLI-4 (P0-7).
- **2026-10-10 — "Install and restart" relaunches.** The new process
  knocked on the single-instance socket of the one still exiting,
  heard "already running" and quit, so the app closed and never came
  back. The updater now passes `BAUCORD_RELAUNCH_AFTER_UPDATE` (and the
  same arguments, so a `--profile` comes back on its profile) and the
  child waits for the old instance to leave (`instance::wait_for_previous`).
  The socket name is now an FNV hash of the config path instead of
  std's `DefaultHasher`.
- **2026-10-10 — 1.2.1, the review's P1s** (§2a), mostly wakes nobody
  needed:
  - *Loops sleep until there is work.* Both network loops wait on the
    socket until `Driver::next_deadline()`; the server's idle main
    thread went from 50–1,000 wakes a second to a few (P1-2), and
    Windows has the socket wake too (`WSAPoll`, P1-1). Voice packets
    skip the voice thread, which wakes once a second (P1-5). The audio
    workers wait on their device latch; a stream's sound is read in its
    device callback (P1-4, which also closes CLI-14). The screen thread
    sleeps until a playout slot and no longer wakes the UI; a stream
    nobody can see is not decoded (P1-7, P1-8). Keybinds are watched
    only while connected, and only the bound keys — `device_query` is
    gone (P1-3). The roster is rebuilt once per pass and only on screen
    (P1-9); the phones' main screen is hidden under their pages (P1-10).
  - *Work nobody hears.* The desktop drops the microphone outside a
    voice room (lobby, AFK) instead of encoding what the relay throws
    away (P1-6).
  - *Latency.* A gap in a stream's frames is acted on at once (P1-12);
    NVENC and QSV open without a frame queue and a still screen's last
    change leaves at once (P1-13); capture and decode reuse pooled
    buffers (P1-11); share audio leaves as each packet is encoded
    (LAT-2) and the desktop holds a 60 ms cushion for it.
  - *Bugs.* GSO turning off no longer loses every batch (P1-14); the
    UI and the network thread can no longer deadlock (P1-16); two
    uploads at once keep separate state (P1-17); Windows reopens both
    sides when the output changes, and "Default" means one device
    (P1-18, AEC-SPEC E13); stream sound plays on the voice output
    picked in Settings (P1-19); pictures from the wire decode only as
    PNG, JPEG or GIF (P1-20).
  - *Server and scripts.* A retired key vouches for two years from its
    retirement, by the date in its name (P1-15); `monitor-net.sh`
    writes its rows again (P1-21); CLI listings change nothing, and a
    reload sends only what changed (P1-22).
- **2026-10-11 — 1.2.1, the review continued** (§2a). What the P1s
  had left open, and the first P2s and P3s:
  - *P1s finished.* Commands and state travel on unbounded channels
    both ways; our share's frames and sound go out on their own bounded
    `MediaOut` channel, so video can no longer queue in front of a
    command (P1-16). `UploadProgress` names its upload and each card
    moves its own ring (P1-17). A policy snapshot read before a write
    the tick queued afterwards is set aside and asked for again, so a
    ban is never dropped from memory by a reload (P1-22).
  - *Server.* Lobby sessions keep their speaking, audio state, renames
    and role changes to themselves (`audience_about`, P2-1). Voice the
    relay drops on purpose is still counted, so leaving a mute or the
    lobby no longer reads as loss (P2-2). A reload the next start would
    refuse is not applied (P2-4). Close frames leave before the
    database drain, which has one 6 s deadline (P2-5). Compose mounts
    the `config/` folder and names the file with `BAUCORD_CONFIG`
    (P2-6). Failed admissions are pruned and counted per IPv6 /64
    (P2-7). A CLI purge takes the messages off the live server (P2-8).
    A read that timed out in the queue is not run later (P2-9). A key
    or an address can only be banned, with `BAN`, and the fallout
    spares administrators and equal ranks at admission too (P2-10).
    The blob cache is bounded and proofs go with their blob (P2-12).
    The persistence thread sleeps until its next job and is not
    started without a database (P2-47).
  - *Server polish.* `link:` lines cover their whole interval (P3-7);
    a failed reopen after log rotation keeps writing to `.1` (P3-8);
    audit targets are compared as bytes (P3-10); `server key unlink`
    drops the live session (P3-11); message ids come from a counter
    that survives a prune, with indexes on `messages(user_id)` and
    `conversations(user_b)` — migration 5 (P3-12, part of P3-9).
  - *Client.* Slash commands split on any whitespace and one
    `protocol::parse_hex_id` serves client and server (P2-15). Transfer
    state ends with the session (P2-13). A failed retry keeps the room
    to rejoin, and a refused one releases the host's keep-alive
    (P2-14). The voice telemetry's "exercised" is measured on the
    right clock (P2-19); a failed microphone reopen clears the speaking
    flag (P2-20); a page loaded with "Load earlier" is kept while it is
    read, and paging continues from the oldest row shown (P2-23).
  - *Weight.* `zip` and `nnnoiseless` without their default features
    (P2-46); dependencies carry line tables only in dev, and the unused
    `debug-opt` profile is gone (P3-51).
  - *Still open of P0 and P1* (at the time; both done in the seventh
    batch, below): paging for the admin lists (P0-1, needs a feature
    bit) and the keybind watcher's event sources (P1-3 step 2, one
    test pass per OS).
- **2026-10-12 — 1.2.1, the review's second batch** (§2a).
  - *Protocol.* `lane()` names every variant, and so does the new
    `ServerMessage::required_feature()`; one codec serves both
    directions (P3-1). `protocol/tests/wire_golden.rs` pins every wire
    enum's variant order and every message's and struct's layout
    (P2-62). The video reassembler holds one in-order frame per sender
    (P2-56).
  - *Transport.* Sends queue and each peer is drained once per pass;
    `handle_timeouts` touches only peers that are due; `readable()`
    names the peers with something to read (P2-31). `Shared` payloads
    are put on the wire once and handed to quinn by reference (P2-32).
    The receive path sizes its buffers by the platform's batch, builds
    its slices on the stack and splits one buffer per GRO batch (P3-2).
    `ServerIdentity` and `rcgen` are behind a `server` feature (P3-3).
    The client keep-alive is 5 s (10 s at first; 5 s since
    2026-10-12), held through 40 % loss in the simulator, and a new
    bit, `QUIET_REPORTS`, stops the two-second `VoiceReceiverReport`
    to sessions that send no voice (P2-49); an idle client on a dead
    link now notices after up to 35 s, not 32.
  - *Server.* Stream health is per sharer and spans five reports
    (P2-3). File references: recounted from the rows at startup,
    released with the messages a retention pass removes (which also
    leave the replay ring), not released twice for a deleted post at a
    purge, given back when a file DM is not stored — migration 6 adds
    the index (P2-11). The transport keeps a waiting room for
    connections that have not said Hello — its own seats, eight per
    address, a QUIC Retry once half are taken — so `ServerFull` reaches
    the client and a returning user replaces their own session on a
    full server (P3-5; SEC-2 in part, below). Feature gates are one
    table checked in `send_msg` (P3-6). A first visit and every admin
    command are one transaction, and the hot statements are cached
    (P3-9). A purged account's uploaded logs are deleted off the tick
    (P3-13). Reads in flight are one `Waiting` table and their answers
    one channel (P2-52).
  - *Client.* Image and file reassembly is one type that hashes as it
    goes, and stalled transfers are dropped on the two-second tick
    (P3-14). Keyframe requests, decode errors and frames dropped before
    the screen thread are counts on the 5 s summary lines (P3-15); the
    share loop no longer allocates a preset name per tick or logs a
    line per frame (P3-16). `settings.json` is saved through a rename
    with a `.bak`, a corrupt file is set aside and never replaced by an
    older install's, and the pre-0.3 shadow struct and the unused room
    password are gone (P3-17, P3-18; CLI-6 but for showing the error
    in the UI). Volume and mute per person are filed under the user id
    (P2-24). The UI thread is woken once for however many messages are
    queued, and not at all for link stats while the app is off screen
    (P2-48). Two conditions that were always true are gone from
    `on_disconnected` (P3-20). Comfort noise is not decoded for a peer
    whose last frame was silence (P2-34). A heading with spaces around
    its text renders bold (P3-39).
  - *Build.* The product version, the edition and the licence live
    under `[workspace.package]`; the release workflows, Gradle and the
    iOS scripts read the version there (P2-61).
  - *Dead code and dead files* (the review's list, 2026-10-12). Files:
    `skills/` (69 files), `scripts/baucord_thread_audit.ps1`, six of
    the seven example programs (the audio `latency` one stays).
    Protocol, transport, server: `Carrier` and `Lane::carrier`,
    `Driver::is_server` / `is_connecting` / `has_transmits`,
    `frame::Decoder::buffered`, the reassembler's statistics, the
    relay's `group_open`, the on-connect stream announcement that could
    never fire, two one-line wrappers in `policy.rs`, `SERVER_1_0`.
    Client: the seven media-only messages are an internal enum, so the
    app's `NetworkMessage` has no arm that never runs (the first half
    of P2-53); four fields of `SharedScreenState`, two re-exports, two
    test-only `ServerEntry` helpers. Audio: the endpoint-loopback
    fallback and the macOS and Linux stand-ins of system-audio capture
    (Windows process loopback is the one backend; an older Windows 10
    shares without sound), its unused mute and volume, the microphone
    level meter nothing read (computed per sample in every capture
    callback), six setters and five getters of `VoiceChat`, three
    stats; late packets and device restarts are now on the stats line.
    Video: the `return_buffer` and `quality` trait methods, three size
    helpers, the stub decoder and the stub capturer. App: unreachable
    admin-result arms, a duplicated set of sharer ids, `ureq` out of
    the phone builds. UI: 33 messages in each of the three catalogs, 12
    `Tr` properties, 11 `State` properties, two callbacks, three struct
    fields, five functions — and `i18n/tests/catalog.rs` now fails on a
    message nothing shows or a language missing one. Android: the
    `ndk-context` and `requestPermissions` fallbacks,
    `ACCESS_NETWORK_STATE`, two Gradle flags. *Left on purpose:* the
    stored telemetry blob with its two decoders and the six unused
    database columns (dropping them deletes stored data: a migration to
    decide on), `Config.authentication` (until OPS-1),
    `DecodedFrame.timestamp_ms` (its writers include the iOS decoder,
    which cannot be compiled here), and the two `.disabled` workflows
    (to fix and enable, not to delete). *2026-10-16:* the blob, its
    decoders, the columns, `Config.authentication` and
    `DecodedFrame.timestamp_ms` are gone (§7); the one `.disabled`
    workflow left names the right object and stays disabled, the
    owner's decision.
- **2026-10-12 — 1.2.1, the review's third batch** (§2a): what costs
  while nothing happens, and the audio leftovers.
  - *Timers.* The share's stats timer, the update's progress poll, the
    device poll and the resource sampler are fields that stop with what
    they serve; the list nobody could stop is gone (P2-38). The GIF
    ticker stops while the window is in the tray, minimized or a phone
    app in the background, and restarts when it is back; only the two
    newest GIFs of a page autoplay (P2-39). The Settings timer runs at
    8 Hz on the Audio tab only (2 s elsewhere and out of sight), and
    the meters no longer animate their width (P2-40).
  - *Sharing.* A still picture's once-a-second refresh stays out of
    the encoder's keyframe cadence (`encode_repeat`: a still share sent
    an IDR every 2 s, and on AMF reopened its session every 4); a
    screenshot identical to the last is not encoded (macOS, Linux, the
    GDI fallback); the GDI liveness probe runs every 30 s on a still
    screen, every 2 s only while it is the picture (P2-41). Our own
    share and the streams we watch run on a thread each behind one
    routed sender, `ScreenTx` (P2-44, out of PRD-5). `video::pool`
    takes the best fit and is freed when nothing is shared or watched
    (P2-43; VideoToolbox's per-frame zero-fill is left, iOS).
  - *Audio.* The callbacks wake their workers through `audio::latch`
    (an atomic and an unpark) and no longer through a channel that
    locks while the worker sleeps (P2-33). RED sends and receives
    without a list per packet and does not copy a redundant block it
    already holds; `adapt()` reuses its list; the peer-settings lock is
    not held across the decodes (P3-21). The stats line counts
    clock-drift windows and how many switched the correction on, to
    decide after a release whether it stays (P3-22). Out of the voice
    rooms the encoder thread looks every 5 s, not every 250 ms (P3-23).
    `VoiceChat::new` cannot fail and `start` returns a `StartOutcome`
    (P3-24). A plan check lists Android's call devices once and asks
    nothing out of a room (P3-25). The stream output's callback thread
    is promoted (P3-26). WASAPI device loss is matched on the error
    code (P3-27; the loops still do not share `pump.rs` — real-time
    Windows code, not changed unrun).
  - *Icons.* The window and the tray load a 256 px icon (6 MiB decoded
    twice before); the `.ico` and the website's favicon are 106 KB, were
    727 (`scripts/desktop-icons.py`, P2-45).
  - *Windows ducking* (CLI-11, AEC-SPEC E14): see there.
  - *Windows.* A stream whose device stopped signalling (a headset
    unplugged) asks the engine on the next event timeout and reopens
    (P2-21). A share's system-audio capture that gave up is started
    again, and a capture that restarted is no longer four billion
    skipped frames in the viewer's summary (P2-22). DXGI capture opens
    on the adapter that drives the monitor, not always the default one
    (P2-26), and with two frames queued hands out the newer when the
    screen is faster than the share (P3-28). The 1 ms system timer is
    held in a voice room and while a stream is shared or watched, not
    for the whole connection (P2-35). The capture pump no longer writes
    a log line per discontinuity, and the `wasapi` crate is capped at
    info (P2-37). **All of it type-checked for Windows, none of it
    run.** Left: the mouse pointer in a share (P2-25) — it has to be
    looked at on a Windows screen.
  - *CI.* The release build warms its caches from `main` (it named a
    branch that is gone, so no release ever restored one), installs
    the toolchain `rust-toolchain.toml` pins and no other, and no
    longer wraps rustc in sccache and its Windows shim (P2-50, part of
    P3-48); `pr-check.yaml` is back (REL-1) and **ran green on GitHub
    on `0b8c374`** (the user, 2026-10-12) — with the six socket-wait
    tests the sandbox cannot pass, so those are the sandbox's. The
    release workflow's changes have not run yet. Left: one release
    workflow instead of four (P2-60), the package lists and `cargo-ndk`
    (P3-48) — each needs a release run to prove.
- **2026-10-12 — 1.2.1, the review's fourth batch** (§2a): what the
  user sees. From here on Slint changes are *looked at* in the sandbox
  (guide §1, "The loop": the aarch64 viewer), not only compiled.
  - *Windows 10 ducking, decided* (CLI-11, AEC-SPEC E15): keep the
    canceller, say what Windows is doing, and put the way out one
    click away.
  - *Bugs.* A connect, a reconnect or a lost connection no longer
    brings the window forward or takes the focus; it is shown at
    launch (unless that starts in the tray) and when the user asks
    (P2-17). The composer menu's Cut and Copy work: the selection
    travels with the right-click and the edit is done host-side, and
    they are greyed without one (P2-16); a callback that re-enters the
    app state is dropped with a log line in a release build instead of
    aborting it. Pasting a picture works on Linux and from
    bitmap-only sources (PrintScreen, a paint program) elsewhere:
    with no text on the clipboard, its pixels are taken through
    arboard (P2-18). A saved picture is named for what its bytes are,
    not always `.png`; a phone's menu has no "Copy image" (P3-31).
    A device plugged in with Settings open no longer shifts what a
    pick means, and the pickers refresh as devices come and go
    (P3-35's second half). The profile card waits its dwell again on
    the same row and stays away under a menu (P3-37). The connect and
    startup cards fit a 360–375 pt phone, the terms line wrapping onto
    a second line there (P3-40). Share denied, can't watch, upload
    refused, channel join refused and the time units ("3 d", "5 min
    ago") are in the three catalogs (P3-30; an admin's command output
    — flags of `/channel list`, the restriction list — is still
    English).
  - *A GIF's loop length was misread* — the delay one byte early, so
    a 40 ms frame counted as ten seconds and nearly every GIF got the
    30 s autoplay cap instead of "about three loops". Found by a test
    written for P2-59. **GIFs now freeze after ~3 loops**, as
    `gif.rs` always said they did; hovering replays them as before.
  - *Simpler.* One GIF player: the gallery and the send preview loop
    the streaming player; the up-front decoder (240 frames, 48 MB) is
    gone (P2-59). A menu action is described once (P2-57). The emoji
    palette builds only the rows in view (P3-38). One bounded-encode
    loop, no copy of the picture before it, no second full decode of a
    pass-through picture to read its size (P3-41, P3-42). The phones'
    hooks lose `notifies` (both said yes) and a repeated
    `target_exists`; the chime's WAV is borrowed, not cloned (P3-47 —
    **the two-line deletions in `crates/android` and `crates/ios` are
    not compiled here**).
  - Left of the UI list then: see the fifth batch.
- **2026-10-12 — 1.2.1, the review's fifth batch** (§2a): the UI
  list's simplifications. Checked with a scratch harness that drives
  the real `MainWindow` headless (Slint's software renderer, real key
  and pointer events) against the tree before and after: 131 observed
  facts and 51 screenshots, identical.
  - *One dialog, one row frame, one ring* (P2-58). `Modal` in
    `widgets.slint` is the scrim, the centred card, the click outside,
    Escape and Android's Back; eight dialogs in `main.slint` are its
    content (`Theme.scrim`). `RowFrame` in `chat.slint` is a person's
    row: hover tint, right-click and long-press menu, gutter picture,
    name line; the text, code, picture and file rows inherit it.
    `ProgressRing` is the two copies of the transfer ring.
    `main.slint` 1345 → 1210 lines, `chat.slint` 1801 → 1661. The
    harness caught the one thing a render cannot: a field that
    focused itself in its own `init` lost the keyboard to the shared
    dialog, so typing and Enter went nowhere in three dialogs — they
    now take it in `Modal`'s `opened`.
  - *One host module* (P3-33): `frontend/src/host.rs` for every host;
    the desktop's answers are its `DesktopHooks`, a phone installs its
    own. `stubs/host.rs` is gone. The `Hooks` trait asks nothing new
    of the phones (three defaulted methods were added).
  - *The session is one value* (P2-51, the frontend half). The 53
    fields that belong to a connection moved from `AppState` into
    `Session` (with `Safety`, `Transfers`, `ChatFlow` inside it);
    `teardown_connection` replaces it whole, where three hand-kept
    lists reset it a line per field. **Not done: the server's half.**
    Its teardown is already one function, and the relays read several
    of its per-session maps on every packet; folding them into one
    struct changes hot-path signatures for little gain — to decide.
  - *Smaller.* A decoded frame's figures travel as one `FrameMeta`
    (P3-36). The admin panel keeps the `AdminCommand` it will send,
    not a second enum describing it (P3-34). Settings' thirteen plain
    switches are one table that `populate` and `wire` both expand
    (P3-35).
  - Left of the list then: one audio `reconcile()` (P2-55); see the
    next entry.
- **2026-10-12 — 1.2.1, the audio engine's device handling in one
  place** (review P2-55, and TST-2's audio part), in two steps so the
  second could be held to the first.
  - *A machine that is not there.* The rules that differ by platform
    (`PLATFORM_VOICE_PATH`, `RELEASES_MIC`, `SHARED_VOICE_UNIT`, and
    what were `cfg` branches for Android's routes and Windows'
    reference and two defaults) are a `Traits` value the engine
    carries — the build's, or in a test any platform's. The platform
    is asked through four small functions (`survey`,
    `engage_call_path`, `open_playback`, `open_capture`) which
    `audio/src/fake.rs` answers in tests, with sides that hold no
    stream and a log of every plan, open and close. 43 scenarios were
    written against the engine *as it was* (42 as predicted from
    reading it; the one surprise was the reading), then eight more.
  - *One `reconcile`.* `start`, the presence, the two device picks,
    the setting and `service` each decided what to close and open,
    with their own copies of doing it. Now each records what it was
    told and calls `VoiceChat::reconcile(cause)`: `decide` holds every
    rule side by side and returns keep / re-plan both / these sides;
    `plan_and_open`, `apply_sides`, `open_output` and `open_input`
    are the only places a stream is opened or closed. All 43 traces
    came out identical on the first run, and the old engine still
    passes 50 of the final 51.
  - *The one difference, on purpose:* a microphone pick that fails to
    open now clears the echo-cancellation report (Settings showed "the
    canceller is running" for a microphone that was closed); every
    other failed reopen already did.
  - **Not run on any real device.** The Windows- and Android-only
    lines type-check; the eight iOS-only blocks were compared with
    the old ones text for text (identical) but are not compiled. What
    the tests hold is the *decisions*; the streams themselves
    (`input.rs`, `output.rs`, `native/`) were not touched.

- **2026-10-12 — 1.2.1, the review's sixth batch** (§2a): what could
  still be done in the sandbox, and `DEVICE-CHECKLIST.md` for what
  could not.
  - *Smaller.* `NetworkControl::Send(ClientMessage)` replaces the 17
    variants that restated a wire message field for field, and their
    17 arms (`network.rs` −201 lines; the rest of P2-53). The
    encoder's twelve methods live in its `VideoEncoder`
    implementation, without an inherent copy each and a forwarder
    (P3-29). The microphone's chain is a struct with nine fields, not
    a `Vec<Box<dyn AudioProcessor>>` built by `add` calls, and the
    stages' unused names are gone (P2-54).
  - *One of each.* SHA-256 is `transport::sha256` on `ring`; `sha2`
    and what it brought are out of the tree (standard vectors tested;
    stored hashes and pinned fingerprints are the same bytes). One
    `pollster`. winit through `slint/unstable-winit-030`, not Slint's
    internal backend crate (P3-50). `chrono`, `serde_json`,
    `env_logger` and the `windows` version are
    `[workspace.dependencies]`; Slint is `~1.18.1` (P3-49). *Left:*
    `sysinfo` on the phones (the resource line and `/mem` use it
    there), and `audio`/`video` on edition 2021 — the migration has to
    be compiled for iOS and macOS, which the sandbox cannot.
  - *Words.* The send preview is decoded at the size it is drawn
    (P3-41). `/channel list`'s flags, the admin lists' "no roles",
    "key …", "uses …", "(revoked)", and the nine fixed reasons an
    admin command is refused are in the three catalogs (P3-30). Left
    in English on purpose: the restriction kinds (`voice`, `text`, …),
    which are what an admin types, and a reason the server wrote
    itself.
  - *Tests.* `tools/chat-scroll-sim` covers the row cap: appends at
    500 rows at the bottom, the one trim above a reader who has just
    scrolled up, the held list to 2,000 rows and past it, and 1,502
    rows leaving at once after the jump back — the view never moves
    (P3-43; no bug found). The transport simulator runs the four
    things it never had: a session the server forgot is reset at the
    client's next packet, a refused stream (STOP_SENDING) costs one
    group, voice into a stalled link is dropped, counted and reported
    once, two tracks over a reordering link each arrive whole and in
    order (P3-4). `a_report_reaches_the_moderators…` no longer waits
    500 ms of *simulated* time for a write the database thread does in
    real time (it failed about one run in five on a busy disk).
  - *The host script.* `setup.sh` no longer sets `net.core.*_default`
    (every socket on the box; the server sizes its own) or mentions
    0.5's `netcode.key`. The operator's guide is `web/deploy.html`
    alone — the readme's copy is a pointer, and the two details it
    had over the page moved there (P3-52). *Left:* the cloud-init
    hotplug switch, which is a decision about the host, not a trim.
- **2026-10-12 — 1.2.1, the review's seventh batch** (§2a): what was
  left, as far as it can go without the machines. `DEVICE-CHECKLIST.md`
  marks its lines **[7]** and has a macOS section now.
  - *Admin lists of any length* (P0-1, the rest). Feature bit
    `ADMIN_PAGES` (19) and one new message, `AdminRows`: a listing
    longer than one 17 KiB message goes out as pages — the rows ahead
    as `AdminRows`, then the `AdminResult` that closes the answer —
    and the client joins them before the app sees one list
    (`network::AdminPages`). A session without the bit gets the first
    page, as before. At most 64 messages an answer. Reports go through
    the same path (200 of them at their longest are 34 messages; they
    were cut to six). A typed `/users`, `/bans`, `/invites` or
    `/reports` prints 150 rows and says how many more the panel has.
  - *Keybinds without a clock* (P1-3 step 2, P2-30). The watcher is a
    crate of its own, `keywatch`: it sleeps until a key a binding
    names changes — Windows Raw Input, a listen-only event tap on
    macOS, XInput2 raw events on X11 — and reads the key state then,
    a few times more, and every 12 ms only while a binding is held.
    Measured on X11 (a virtual display, keys from `xdotool`): 0 wakes
    with the keyboard at rest, where it was about 166 a second; one
    per event for keys nobody bound. The events are trusted only once
    three presses have arrived with one; until then a 250 ms heartbeat
    also reads, and a press it finds that no event announced sends the
    watcher back to the 12 ms clock for good, with a log line.
    **The Windows and macOS halves were type-checked and linted for
    their targets and never run.** On macOS the Accessibility prompt
    comes only from a button in Settings → Keyboard, which shows only
    while the permission is missing.
  - *The phones' shared parts* (P3-44, P3-45, P3-50). One log writer
    for both (`app_core::logfile::FileSink`), which rolls the log over
    at 5 MB as it is written — it was at launch only; one panic hook
    for the desktop and both phones; one safe-file-name and
    never-overwrite pair (the desktop's Downloads uses it too) and one
    pick slot (`app_core::files`). A phone build no longer carries
    `sysinfo`: its CPU and memory figures are `getrusage` and
    `/proc/self/statm` or `task_info` (`app_core::usage`, tested on
    Linux and type-checked for both phones). iOS's memory figure is
    the footprint now.
  - *Android, unbuilt* (P2-27, P2-28, P3-46). A saved file is written
    by Rust to a descriptor `MediaStore` hands over, on a thread of
    its own (every platform's save left the UI thread) — it crossed
    into the Java heap whole. The room's wake lock lasts 10 minutes a
    time and is taken again when a reconnect starts. A release build
    is arm64-v8a unless told otherwise (`gradle.properties` said both
    ABIs for every build). The host's Rust was type-checked in a
    scratch crate and the Java compiles against API 34's
    `android.jar`; **Gradle has not built it and no phone has run it —
    the wake lock is the line to check first.**
  - *Video on Apple hardware* (P2-42, P2-43). `h264_videotoolbox` is
    tried before libx264 (hardware only, `realtime`); a Mac that
    cannot open it gets libx264 as before. iOS's decoder hands its
    picture on as BGRA (`PictureFormat::Bgra`) and the display swaps
    two bytes a pixel as it writes its own buffer: one pass and no
    cleared buffer per frame, where there were two and one. The iOS
    half is type-checked for iOS; neither was run.
  - *Edition 2024 for `audio` and `video`* (P3-49, the rest).
    Type-checked on Linux, for Windows and Android, and `video` for
    iOS; `audio`'s iOS code was read for what the edition rejects.
    Sixteen nested `if`s became let-chains (clippy denies them there).
  - *The workflows* (P2-60 and P3-48, in part). The release checks its
    tag against the workspace version in a first job, not the last;
    the `version` file goes to R2 in a step of its own after the zips.
    The Linux package lists lost what no crate links (`libopus`,
    `libdbus`, and for the release Xinerama, Xft, Xrender, pango,
    cairo); `cargo-ndk` is a pinned prebuilt. All four workflows pass
    `actionlint`; none has run.
  - *The host script* (P3-52, the rest). The cloud-init hotplug switch
    is written only where there is a cloud-init, said in the script's
    output, and left alone (or taken back) with
    `KEEP_CLOUD_INIT_HOTPLUG=1`.
  - *Not done, and why.* The pointer in a share (P2-25; §6, 9). The
    WASAPI loops still do not share `pump.rs` (P3-27): a refactor of
    real-time Windows code with nothing to gain but lines, not done
    unrun. One release workflow in place of four (P2-60): merging
    them makes one platform's failure everyone's — the website's
    deploy waits for the release workflow to succeed — so it wants a
    decision on that and a dry run, not a guess. The server half of
    P2-51 (decided against: its teardown is one function already).
    The migration that drops unused telemetry columns (it deletes
    data). App Store questions (§6, 2).
- **2026-10-12 — 1.2.1, after the first iPhone look.** Two things
  the phone showed, both the same on every platform.
  - *Settings → Audio opens the microphone.* The capture bar was dead
    unless in a room (and on the desktop unless connected), so there
    was no setting a microphone up before a call. While the tab is on
    screen the microphone is open: not connected, on an engine with
    no session, whose packets are never sent and which mute and
    push-to-talk do not close (`VoiceControl::Start` without a client
    id, `VoiceLink::local_only`); in the lobby or the AFK room, on the
    session's engine with the packets and the speaking light kept
    here. It ends with the tab, with Settings, and with a phone app
    leaving the screen. A microphone test not connected with
    push-to-talk chosen was silent for the same reason, and is not
    now. On Windows 10 the tab's streams are a room's, so other apps
    may get quieter while it shows.
  - *The meters are eased.* 20 readings a second while the Audio tab
    shows, a rise taken at once and a fall over 300 ms
    (`app_core::meter`, 6 tests), a bar set only when it moved, and
    the bar gliding to each value over 80 ms (`animate width` is back,
    now that it only draws while a bar moves on that one tab); 8
    readings a second drawn as read stepped. The first cut of this
    (30 readings, 150 ms, no glide) was reported from the phone as
    jumping, and a bar seen to step. The echo-cancellation line beside
    them is looked at 4 times a second.
  - *A phone's microphone test plays back a second late*
    (`audio::LOOPBACK_DELAY`, 4 tests on the delay line). Live through
    the loudspeaker it sounded about to feed back: the canceller was
    taking the user's voice out of the microphone while they were
    still saying it. The desktop's is live as it was.
  - *Open from the phone*: the report was also that the Test button,
    not the tab, opened the microphone. Both reach the engine through
    the same function with the same commands. A second look with this
    build gave one log line — the tab and a test both on, not
    connected, an engine already running — which rules out an old
    build and a tab that is never noticed, and does not say whether
    the bar moved before the test. Read again from the tab to the
    bar (the page's `changed` handlers, the timer's pace, the engine's
    start, the voice unit, the capture pump, the level, the network
    thread's unbounded queue): no fault found. What is left is the
    voice unit's start-up, a second or so in which the bar is dead
    and a test gets pressed — a guess until measured. The line logged
    when the tab leaves now measures it (`app_core::meter::Run`, 2
    tests): when an engine stood behind the meters, when the
    microphone was first heard with no test running, and the peaks
    with and without one. The `microphone:` lines name which engine
    they are about; the one sent back said "the session's engine" of
    an engine with no session. An engine is counted as the session's
    from `Init`, not `Connected`, so a tab opened between the two is
    not left without one.
  - *Checked*: Linux type-check and lint of all of it; the ease and
    the engine's mute rule by unit test; the client and `app-core`
    type-checked for Windows and Android. **Not run**: there is no
    audio device in the sandbox and the app's own tests do not fit on
    its disk. `DEVICE-CHECKLIST.md` marks the lines **[8]**.
- **2026-10-12 — 1.2.1, the check before a release.** Every id of the
  review (§2a) read against the code again, by four separate readers
  told to judge the code and not this file; the documents against the
  review's list of 24; and the whole tree built, linted and tested.
  - *The numbers.* After what was fixed here, 127 of the 143 ids are
    fixed as the review asked; 14 are fixed in part (below); P2-25 is
    open; P2-29 is a decision (§6, 2). 802 tests pass in the sandbox
    and the same six that need a real UDP socket do not; lint is where
    it was; Windows, Android, macOS (`keywatch`) and iOS (`video`)
    type-check.
  - *Found, and fixed here.*
    - **Two files dropped together lost the first** (P1-17, which
      this file called done). The server holds one announced upload a
      session; the client announced both at once, and the first was
      refused. The client now takes turns (`client/src/upload_turns.rs`,
      3 tests): one blob with the server, the rest waiting unannounced
      — against every server shipped. The integration test's stand-in
      server accepted every announcement, which is why it passed; it
      keeps the real rule now, and fails without the queue (run here
      with the loop forced onto its polling fallback).
    - **A ban of an equal left them in the room** (as old as 1.1). The
      ban command may name anyone short of an administrator; the rank
      rule that spares whoever else shares the key or address spared
      the person named too. They leave at once now (e2e test).
    - **A `server` restriction takes the ban permission by any
      command** (the rest of P2-10): `Restrict` asked for it only when
      the target was a key or an address (e2e test).
    - **The lobby's progress stays in the lobby** (the rest of P2-1):
      the once-a-minute `UserProgress` and a level-up's `UserDetails`
      go through `audience_about` like the rest.
    - **No Copy in the image viewer on a phone** (the rest of P3-31).
    - **The site is deployed after a release's build only**
      (`web.yaml`): since P2-50 "Build and Release" also runs on every
      push to `main`, and each of those runs deployed the site again.
    - *Documents*: the readme's edition line, START-HERE's decision
      ranges, IOS-SPEC's D57–D60 in order, three comments naming
      toolkits long gone. P2-36, P3-19 and P3-32 were done in earlier
      batches and had no line here; they are named now.
  - *In part, and left so.* By decision: P2-40 (the glide is back, the
    timer idles at 2 s off the Audio tab), P2-49 (5 s), P2-51 (the
    server half), P2-60, P3-27, P3-52 (the hotplug switch is said and
    can be kept). Not finished, and no user would see it: P2-11 (file
    references are recounted at startup, not after a prune), P2-27
    (a saved picture and an exported key are still written from the UI
    thread on Android), P2-32 (about twenty broadcasts still encode per
    recipient), P2-54 (three switches nothing turns are still read
    every frame), P2-58 (the admin confirmation is its own dialog, and
    does not hear Android's Back), P3-23 (the lobby's two threads tick
    slowly where the review asked them to block), P3-48 (macOS still
    installs opus; two `rustup` calls without `--profile minimal`),
    P3-49 (the `objc2` family is declared per crate).
  - *Seen, and not touched.* A DM store already running when its 2 s
    deadline passes is stored after the sender was told it failed (a
    second copy if they try again; it takes something holding the
    database for 2 s). A share's sound that fails to restart once
    stays off until the device changes or the share is restarted.
    `limits.max_chat_bytes` above about 16 KiB makes "Load earlier"
    ask for the same page for ever (the default is 2000). The release
    builds `-p desktop -p server` together, so the server's
    certificate code is compiled into the desktop (P3-3's saving is
    the phones'). `LATENCY-SPEC.md` was named by START-HERE and CLI-16
    and was not in the repository: old, and dropped the same day; what
    CLI-16 still means to do is in its own lines.
  - *What a release still needs — none of it is code.* (1) `pr-check`
    green on the branch: it runs the app's own tests and the six this
    sandbox cannot. (2) A build on Windows and on a Mac: no workflow
    compiles either before the release does, and the Windows and macOS
    halves of the app itself were never type-checked here. (3)
    `DEVICE-CHECKLIST.md`: 133 lines, none ticked — the voice,
    ducking and keybind sections on Windows first. (4) The dry runs
    the phone and Docker workflows have (`workflow_dispatch`). (5)
    Merge and publish in one sitting: a push to `main` that changes
    `Cargo.lock` or `web/` deploys the site with the new version's
    download links at once, and they lead nowhere until the release's
    builds have uploaded; the APK's a little longer, its workflow
    being its own (P2-60).
- **2026-10-12 — 1.2.1, the last asks before the release.** The user
  has built and run the branch on Windows, macOS, Linux and an iPhone
  ("works well"; Android and the server still to try), which is what
  the entry above said a release was waiting for.
  - *The mouse pointer in a Windows share* (P2-25, the last open id).
    Desktop Duplication gives the desktop without it and describes it
    beside each frame; `dxgi.rs` keeps the description and draws the
    pointer into the copy (`video/src/pointer.rs`: the three kinds
    Windows has — colour with alpha, masked colour, the two-mask
    monochrome one of the text caret — clipped at the edges; 6 tests,
    which run on Linux). A move with nothing else changing is a frame
    of its own, read again from the staging texture, and one that
    found the queue full is retried every 8 ms, so the pointer does
    not stop a frame behind where it stopped. The silence probe
    compares everything but the pointer's rectangle: a screenshot has
    no pointer, and compared whole it would have replaced the picture
    with one two seconds after every stop. Known edges: a share of a
    screen where nothing at all changes shows the pointer from the
    first change (the first picture is a screenshot); the screenshot
    fallback (an HDR desktop) still has none. Type-checked and linted
    for Windows; **never run**.
  - *A phone's microphone test plays back half a second late* (it was
    a second; `audio::LOOPBACK_DELAY`). The hint says so in the three
    languages.
  - *No "Done." in the chat.* A kick, a mute or a move from a menu
    printed it into whatever conversation was open. A menu pick now
    says nothing when it works (what it did shows where it was
    picked); a typed command, which has no other answer, gets a line
    in the activity log — `/unban bob: done`. Lists and refusals land
    in the chat as before.
  - *The image viewer is full screen on a phone* (and in any window
    under 600 px): no margins, the picture edge to edge under the
    title row, the two arrows on the picture's own edges and only
    where there is a step to take, clear of the notch. It was under
    two thirds of the width: 16 px each side and a 40 px arrow column
    each side. Rendered at 375 × 812 and 1100 × 700; the wide layout
    is as it was.
  - *`LATENCY-SPEC.md`* is no longer named anywhere (old, the user).
  - *Checked*: the tree builds, lints where it was and passes its
    tests on Linux; `video` and `client` type-check for Windows and
    Android. The pointer, the viewer on a real phone and the delay by
    ear are the user's to look at; `DEVICE-CHECKLIST.md` has the
    lines.

- **2026-10-14 — the second review's first two areas** (server core
  `SRV-n`, protocol and transport `PT-n`; [baucord — staff engineering
  review, October 2026](https://claude.ai/code/artifact/3679c79a-0419-46f3-b4c1-f708bff49621),
  the "Interim" section; the other twelve areas are not reviewed yet).
  - *Bugs users could hit.* A file larger than the per-minute transfer
    budget (4 MiB by default, 20 MiB on the official server) was
    refused for good, as "today's allowance": an empty minute now takes
    any one upload whole, the budget refuses as `Refused`, and it is
    checked before the store evicts anything (SRV-1, e2e test). A
    stalled file upload held up to 50 MB until its sender left: files
    are pruned like pictures, by the last chunk's time, and capped at
    the announced size (SRV-2). A block list past about 270 never
    arrived: at most 250 now, the part that fits for anyone over, and
    roles at most 100 so `RoleList` always fits (SRV-4, tests). An
    admin reason is cut to 500 bytes on both sides, and an answer
    whose last page cannot be sent still closes (SRV-5). `server
    restore` takes only plain relative blob paths (SRV-6, test). A CLI
    mute and its lift are told to the person, and a reload that changed
    the UI channels rebuilds the list (SRV-12, e2e test). The lobby
    cannot watch a share, and a stop with no share behind it is
    ignored (SRV-11, e2e test).
  - *The policy set-aside* (P1-22, SRV-8): only writes to tables
    `load_policy` reads count (`Command::changes_policy`); after four
    stale snapshots the tick keeps its policy and asks again a second
    later, three times, before taking one.
  - *Work on the tick.* Uploads are hashed as their chunks arrive, not
    whole at the end (SRV-3: 50 MB was 60–125 ms with voice waiting).
    Voice is offered to the speaker's room only (`room_members`,
    SRV-7). Twenty broadcast loops are one `send_to` each (SRV-9,
    PT-3), and a relayed picture is framed once for every receiver,
    handed to quinn by reference (PT-2; SEC-7 in part). Blocked pairs
    are found per blocked person, not per pair of sessions (SRV-10);
    the panel's user list builds its maps once (SRV-14); the waiting
    room counts in one pass (PT-5).
  - *Transport.* A handshake that never finishes leaves the waiting
    room after 10 s, not quinn's 30 s (PT-7, simulator test); a
    connection counts under the address it arrived from (PT-6). The
    client holds at most eight admin answers open (PT-12, test).
    Fit-to-size helpers count bytes without encoding (PT-14).
  - *Small.* The wall clock catches up after a pause (SRV-13, test);
    the TLS key log needs `BAUCORD_TLS_KEYLOG=1` (PT-17); `protocol`
    drops `log`; `ChatServer::fingerprint`, `AdminOutcome::fit_to`,
    `PinnedVerifier::pin` and `SimNet::addr` are gone,
    `ServerIdentity::cert_der` is test-only; the quinn 0.11.17 comment
    is now the decision it is (PT-20: drop-oldest waits for LAT-3).
  - *Not done, and why.* PT-1 (a deadline heap in the driver) and PT-8
    (a copy-free frame decoder): M each, on the hot path, and their
    gain is unmeasured — measure the server at 100+ peers first. PT-9
    needs a NIC that refuses segmentation offload to test. PT-10,
    PT-15: small allocations. PT-16 and the rest of SRV-15: test
    scenarios, not fixes. The `BlobChunk` length check (PT-13): only
    the comment was corrected, since tightening a decode check could
    refuse a shipped peer's chunks. SEC-7's per-peer media cap and
    SEC-3's coalescing of speaking edges stay where they are.
  - *Checked*: protocol, transport, server, client and frontend lint
    where they were (no new warning kinds), and the phones' build of
    `frontend` type-checks; every test of protocol (98), transport
    (65), server (74 + 105 e2e) and client (65 + 2) passes in the
    sandbox, the socket-wait ones included this time. Nothing was run
    against a real client or a real deployment: `DEVICE-CHECKLIST.md`
    §5 has the lines, marked **[10-14]**.
- **2026-10-14 — the client asks after the review** (the user's list:
  pictures and memory, tooltips, long press, the tray, a sound for
  mute).
  - *Pictures* (PRD-6 in part). A chat row held its decoded preview for
    its whole life — up to 2 MB of RGBA a picture at 2×, every picture
    in every conversation — and each one was decoded on the UI thread
    as it arrived, a history page's worth at once. Now a row holds no
    pixels (`ChatRow.image` is only a playing GIF's frame): the pane
    asks `Logic.chat-picture(row-id, image-rev)` for the rows its
    `ListView` built, which are the ones on screen; `pictures.rs`
    keeps the wire bytes per row and an LRU of previews (16 MB of
    RGBA, the rows on screen included), decodes a missing one on one
    worker thread (newest request first), and bumps the row's
    `image-rev` when it is ready; it fades in over the empty frame.
    Rows are laid out from the header's size (`received_dimensions`),
    so "Load earlier" decodes nothing. Clear chat now drops only the
    shown conversation's pictures (it dropped every DM's bytes too).
    `/mem` reports pictures, decoded previews and their bytes. The
    wire bytes themselves stay in memory (0.2–2 MB a picture, 10 MB at
    most): spilling them to disk would cut that too, but would write
    DM pictures to disk — a decision for §6, not taken here.
    *(Corrected 2026-10-16: every received picture still went through
    the avatar path as well — decoded on the UI thread as it arrived,
    kept for the session, written to `avatars/` for good — until
    review 2026-10 P0-1; and Skia copies each picture and each stream
    frame it draws into a buffer of its own, so the saving is smaller
    than this reads, review 2026-10 P2-36.)*
  - *Tooltips* are drawn by one layer per window (`Tip` global,
    `TipLayer` in `widgets.slint`, last child of each window): a
    tooltip that was a child of its button was drawn under whatever
    came later in the tree — the chat's under the sidebar, the
    sidebar's under the channel names. 400 ms to show, then quick
    while moving between buttons; kept inside the window, flipped
    above or below; off on the phones (no hover).
  - *Long press* (phones): the release of a hold is never also a tap.
    A held person shows their card and opens nothing on release; a
    held channel opens its menu instead of joining; a picture opens
    the viewer on a tap and the menu on a hold; a hold on an avatar
    in chat is the author's card, not the row's menu. `LongPress`
    moved to `widgets.slint`; every tap target inside a chat row is
    guarded by `held`.
  - *The tray*: a flat 64 px icon that reads at 16 px
    (`scripts/tray-icons.py`), red while nobody hears us (muted,
    deafened or muted by the server). Connected, the menu has Mute /
    Unmute and Deafen / Undeafen, and the voice room's people, each to
    mute or unmute for us alone; blocked people are left out. Labels
    say the state: the native menus draw no check marks.
  - *A sound for mute and deafen*: one soft note, G4 going quiet and
    B♭4 coming back (the join chime's two notes, quieter and shorter);
    Settings → Sounds → "Mute and deafen", on by default.
  - *The hover card* wraps a long name instead of cutting it: the rows
    elide it, and the card is where it is read in full.
  - *Checked*: the tooltip and long-press behaviour on the real
    `MainWindow` in a headless harness (Slint's software renderer, a
    mocked clock, touch and mouse); desktop and phone renders;
    `tools/chat-scroll-sim`; lint, the phones' type-check and tests as
    the commit says. Not run on a device: `DEVICE-CHECKLIST.md` lines
    marked **[10-14c]**.

- **2026-10-15 — Settings and the admin panel are pages; the admin
  panel on the phones** (ANDROID-SPEC D71, IOS-SPEC D61; the user's
  ask). On the desktop both were windows of their own; they now cover
  the main window as Settings already did on the phones, their tab
  list where the sidebar was, Escape stepping back as Back does (after
  a keybind being recorded or a confirmation has had it). The phones
  get the admin panel — the Admin chip, a list of its nine tabs, one
  tab as a page — with every tab laid out for 360 dp: rows stack under
  600 px of content (a desktop window that narrow too), the badge
  pickers wrap, a restriction's reason and a report's message are no
  longer cut. `SettingsWindow`, `AdminWindow` and the
  `host-single-window` toast are gone; the stream viewer stays a
  window on the desktop. Driven headless at three sizes in the three
  languages; lint and both `frontend` builds type-check; not run on a
  device or a desktop OS: `DEVICE-CHECKLIST.md` lines **[10-15]**.
- **2026-10-15 — the tray's people in the menu itself**: the voice
  room's people are items of the tray menu, not of a submenu named
  after the room (still only our room's); read back from Slint's Linux
  tray over D-Bus.
- **2026-10-15 — Settings' Close; Actions; the pages' column**
  (ANDROID-SPEC D72, IOS-SPEC D62; the user's asks). Settings' footer
  has Close beside Save and close: it puts back what the page changed,
  in the running app too, and keeps nothing (Escape and Back still
  save); on a phone Reset to defaults moved to the end of the section
  list. The admin panel's Users tab has one "Actions ▾" per person (the
  app's menu: Disconnect, Kick, Ban, Reset profile, Purge, each still
  confirmed) instead of five buttons. On a wide window both pages keep
  their content and buttons in one column beside the tabs. Reset to
  defaults now also re-applies the echo canceller's mode, the log level
  and the name's colour. `DEVICE-CHECKLIST.md` **[10-15]**.
- **2026-10-15 — no squares for symbols on Windows and Android**: the
  dropdowns' "▾" (a square on both) is a Lucide chevron; the status
  dot is drawn and the transfer rates' "↑"/"↓" are icons; `/users`
  says "now" instead of "●"/"○", `/reports` "handled" instead of "✓",
  and the device warning drops its "⚠". The app ships no font and
  Slint does not fall back for a character Segoe UI or Roboto lacks
  (SESSION-GUIDE §4 has the rule and how to see it here).
  User-typed symbols in chat can still show as squares on a phone: a
  bundled fallback font would cover them, not done.
- **2026-10-15 — the windows' icon is the tray's glyph**: the main
  window loads `tray.png` (it shrank the painted icon, a grey blur at
  a title bar's 16 px) and the stream viewer, which had no icon, too;
  on Windows that is also their taskbar button and Alt-Tab (the
  user's choice), while the exe keeps `icon.ico`. `icon-256.png` had
  no other reader and is gone (`scripts/desktop-icons.py` no longer
  writes it; its `.ico` is byte for byte the same). Read back from a
  real X11 window: 64×64, the glyph.
- **2026-10-16 — chat pictures are no longer avatars** (review
  2026-10, P0-1). Every blob that arrived without being a download was
  taken as an avatar: each chat picture — General on a server that
  keeps history, every DM, every history page — was decoded on the UI
  thread, kept as a 128² copy for the session, and its bytes written to
  `avatars/` beside the settings for good. Only a blob a look asked
  for is an avatar now (`Session::avatar_fetches`); the cache is
  `avatar-cache/`, the old folder (with the chat pictures in it) is
  deleted at startup on a thread of its own, and the decoded avatars
  go with the session. `DEVICE-CHECKLIST.md` **[10-16]**.
- **2026-10-16 — received pictures decode within what a sender can
  reach** (review P0-2; CLI-1 in part). `received_dimensions` and
  `decode_received` refuse a picture over 4096 px, or a progressive
  JPEG over 8 MP (its decoder keeps every coefficient outside the
  image crate's count), before decoding: it stays a file card to
  save. They decode within 4096² and 64 MiB (were 16384² and 512 MB);
  an animated GIF plays within a 1024 px canvas and 16 MiB, which also
  stops a frame larger than its canvas (a 1×1 canvas with an 11000²
  frame took 484 MB a frame). No sender makes more than 1280 px, so
  nothing a shipped client sends as a picture is refused; a photo over
  4096 px attached as a file now shows as a card. Also CLI-10's
  `percent_decode`, which aborted the app on a pasted `file:///%aé`.
  Tested in `app-core` (147 tests).
- **2026-10-16 — leaving Settings keeps nothing but through Save and
  close; the tab lists scroll** (ANDROID-SPEC D73, IOS-SPEC D63; the
  user's ask, review P2-20). Escape, Back and the top bar's arrow do
  what Close does; Back first takes down the Reset question. The
  Settings and admin tab lists scroll and pan, so an iPhone SE keeps
  Close and Save and close on screen. `DEVICE-CHECKLIST.md`
  **[10-16]**.
- **2026-10-16 — the tray's icons are hand-made**: the user drew
  `tray.png` and `tray-quiet.png` from the app icon's dog on a disc
  (`c597173`) and keeps them; `scripts/tray-icons.py`, which drew the
  flat glyph and would have overwritten them, is gone, and START-HERE,
  SESSION-GUIDE and the comments say so (review P3-57).
- **2026-10-16 — the 2026-10 review, fixed whole** (§2a; the user:
  "fix all, even the outside the code ones"). Every item of the second
  review — 2 P0, 12 P1, 51 P2, 66 P3 and the dead-code list — and the
  follow-ups asked for alongside. Each id's note is in the review's
  working list; by area:
  - *Pictures and memory* (CLI-1 done). After P0-1 and P0-2 (above):
    GIF frames, avatars, the gallery, the send preview of a pasted or
    linked picture and dropped or picked files are read and decoded on
    threads of their own (`gif-decode`, `avatar-decode`,
    `gallery-decode`, `picture-load`, `file-read`); an avatar over
    512 px is refused (its initial shows). The picture decoder keeps
    the newest 12 requests and shares each picture's bytes instead of
    copying them (P1-4); a closed DM's, a blocked person's and an
    ended session's pictures leave the store (P2-31); received bytes
    carry no growth slack (P2-42). Photos turn by their EXIF
    orientation, and EXIF and GPS no longer leave with a JPEG sent
    as-is (P2-18). The relay drops a live chat picture over 4096 px a
    side, which no client would show (stored pictures are files to the
    server; clients refuse them on arrival, P0-2). "Load earlier" stops
    where the held list would trim what is being read (P3-51).
  - *Work nobody sees.* A share nobody watches for 3 s takes the still
    screen's pace (P1-1). A stream nobody can see is not downloaded:
    a phone in the background stops watching and resumes by itself on
    return; a minimized desktop viewer keeps the sound and drops the
    video before decoding (P1-2, P2-44). The chat's follow timer, the
    device poll, the resource timer and GIFs wait while nothing is
    drawn, Settings and the admin page included (P1-3, P2-30, P2-33).
    The voice thread waits for events instead of a 1 s tick, and logs
    its stats line in a room only, when something moved (P2-41); the
    inbound watcher's backstop is 30 s (P2-40); a silenced capture and
    an idle encoder wait (P3-24); no voice is encoded for nobody — a
    mic test, the meter, an empty room (P2-37); a muted stream is not
    decoded (P3-27); quiet telemetry goes once a minute (P3-40).
    `keywatch` trusts proven key events for the whole process and
    backs its check-up beat off to 4 s, and on Windows only a beat
    that ran out counts as a missed press (P2-34). Stream audio goes
    from the network thread to the player (P2-45). X11 screen capture
    reads only what changed (DAMAGE, one connection, tested on Xvfb);
    the other screenshot backends rest on a still screen (P2-43).
    Android's colour conversion keeps its threads (P2-35); Windows
    halves a 1440p/4K desktop on the GPU (P2-46) and redraws only the
    pointer when only the pointer moved (P3-35).
  - *Windows audio* (CLI-11). The call path only in a voice room
    (P1-5) and call-path streams opened by endpoint id (AEC-SPEC E16):
    see CLI-11. Device picks are kept while unplugged, the default
    standing in (P2-9); a device that will not open is retried with a
    back-off to 60 s (P2-38); the device-removed callback no longer
    reopens every stream (P3-32); cpal's error callbacks count instead
    of logging on the real-time thread (P3-33).
  - *Network and server.* The server sends a keep-alive every 20 s
    (P1-6, ANDROID-SPEC D74), so an Android phone in the lobby with
    the screen off keeps its session — and a vanished client is now
    noticed after up to ~50 s (30 s idle + 20 s), was ~30 s. A full
    server is retried in 5–60 s and every reconnect is spread ±50 %
    (P2-16). Pictures and files have budgets of their own (P1-11); a
    ban made in the panel cannot drop out of memory (P1-12); a DM
    store that timed out keeps its file's reference and recounts it (P2-24);
    `max_chat_bytes` is capped at what a history page holds (P2-26);
    a cancelled download stops the server's stream (P3-44); the CLI
    keeps the panel's role and reason caps (P3-65). Database schema 7
    (`0007_drop_unused.sql`) drops the six unused columns and the
    stored telemetry blobs: **one way** — a 1.2.1 server refuses the
    database, so rolling back means restoring a backup.
  - *The client.* The identity key moves with the settings (P2-17);
    the desktop log lives in the config folder and rolls at 5 MB
    (P2-47, CLI-10 in part); a person's menu acts on that person, not
    on the row (P1-8); a received program gets the Mark of the Web or
    macOS's quarantine and opens its folder instead of running, and
    names lose bidi controls and what Windows refuses (P1-9, P2-19:
    CLI-8 done); an upload is hashed and framed off the network
    thread (P2-39); settings saves are synced and skip identical
    writes, and a missing key no longer sets a section aside (P3-43);
    created invites are logged by their first 4 characters (P3-45).
  - *Settings and quitting* (the user's ask, after D73). Only Save and
    close keeps changes; a quit the user starts — the tray's Quit,
    `/quit`, closing the window without a tray, an update's restart —
    with unsaved changes brings the window up and asks: Save and quit,
    Quit without saving, Cancel (stacked on a phone). The system
    ending the app saves nothing.
  - *Phones.* A mention has its own chime, a DM burst one sound
    (P3-12, P3-15); the AFK room is out of a room for Android's
    service (P3-13); the iOS bundle declares its three languages
    (P3-14); the iPhone mixes with other apps out of a call (P1-7); a
    phone decoder that loses its session asks for a keyframe (P1-10);
    the small-screen fixes of P2-20 to P2-23 and P3-17 to P3-19.
  - *Build and release.* Docker's `latest`, the `version` file and the
    site move only for the newest stable tag (P2-27, REL-5); the image
    builds on Debian 12 and starts once before the push (P2-28);
    `--locked` everywhere (P2-29); release runs no longer save caches
    nobody reads, and Docker's cache is in the registry (P2-48); FFmpeg
    7.1.2 checksummed on every desktop (P3-38, LEG-1); the notices
    leave our own crates out (all of `crates/`) and the site lists
    Alpine.js (P3-56); the release scripts' quoting and pipes (P3-58);
    CI cancels superseded pushes, skips docs-only ones, runs clippy
    once on a pinned nightly's rustfmt, and runs `chat-scroll-sim` and
    a Windows type-check (P3-59, REL-1); signed APKs and bundles only
    from release tags, kept 7 days (P3-62); one list of workspace
    dependencies (P3-63); the Play graphic without alpha (P3-64);
    OPS-1 in part (P3-60, P3-61).
  - *Dead code.* The 2026-10-12 list's leftovers (the telemetry blob
    and its decoders, the columns, `Config.authentication`,
    `DecodedFrame.timestamp_ms`) and the review's: `sysinfo` (one
    sampler, `app_core::usage`, Windows included), unused `VoiceChat`,
    capturer and buffer methods and fields, the `audio` crate's
    `serde` feature, app-core items narrowed to the crate, unused Slint
    properties, callbacks and imports, a translation key. The FFmpeg
    builder workflow names the object `release.yml` downloads and stays
    disabled (the owner's decision).
  - *Decided.* Windows' 1 ms timer stays held in a voice room
    (P3-30): dropping it needs a measurement of the voice path's waits
    on Windows, and latency is what must not get worse. Skia's copy of
    every drawn frame (P2-36) was measured on the pattern (1080p
    frames from two decoder threads, copied on the UI thread through C
    `malloc`): glibc keeps about three frames (26 MB) after a stop;
    mimalloc as Rust's allocator changes nothing, since the copy is
    Skia's; a fixed mmap threshold gives it back at 8× the CPU —
    neither landed. These frames do not explain the ~150 MB
    SESSION-GUIDE §4 reports after a viewed stream: measure it there
    (`/mem`, `smaps_rollup`) first.
    The desktop keeps its capture open in the lobby (§6, 5): P1-5's
    second step, closing it there, is not done.
  - *Checked*: 860 tests of the nine CI crates pass, the six
    socket-wait ones failing as in every sandbox run (§8); clippy and
    the nightly `fmt` CI pins; Windows (MinGW) clippy of eight crates,
    Android's audio, video, client and app-core with the host crate's
    Rust and Java, iOS's video, app-core and keywatch, macOS's
    app-core and keywatch; the desktop with the tray and the phones'
    `frontend`; Settings and the admin pages in the three languages at
    five sizes and the quit question at two (headless, keys and taps);
    `chat-scroll-sim`; the workflows with actionlint and shellcheck.
    **Not run anywhere real:** Windows DXGI halving and the pointer
    redraw, E16's streams, everything on iOS, the server against a
    live deployment — `DEVICE-CHECKLIST.md` **[10-16]**.
- **2026-10-23 — MOB-2, MOB-3, MOB-5 (iOS)**: the privacy manifest,
  checked in CI against the binary's imports; the app icon opaque in
  every build; `ios-release.yml` uploads to TestFlight with an App Store
  profile and an App Store Connect API key (IOS-SPEC D67). Not yet run
  on a Mac (DEVICE-CHECKLIST §3.5); the encryption answer is MOB-6.
- **2026-10-24 — MOB-6**: the first TestFlight build (run #11) went
  through; the encryption question is answered in the Info.plist
  (`ITSAppUsesNonExemptEncryption` = NO: standard algorithms, not on
  the App Store in France — France needs a French encryption
  declaration first; IOS-SPEC D68).
- **2026-10-24 — the Mac app**: `baucord.app`, universal, in a disk
  image (`baucord-v<v>-macos.dmg`) with an Applications shortcut, built
  from the two release binaries by `macos/package.sh` in `release.yml`'s
  `macos-app` job; signed with a Developer ID and notarized on releases
  when the secrets are there, ad hoc otherwise (macos/README.md). An
  installed bundle updates whole from `baucord-v<v>-macos.zip`
  (`frontend/src/bundle.rs`); bare binaries keep their per-architecture
  zips. Settings never live inside the bundle (`client::config`,
  `inside_app_bundle`: a writable `/Applications` made the bundle a
  "portable" config folder, which the swap would have thrown away);
  moving from a zip install is by hand (macos/README.md §1) — an
  importer that offers to bring a zip install's settings over is the
  natural follow-up. The website offers the disk image. Considered and set aside: a
  Mac App Store build — its sandbox is mandatory, and the desktop's
  video (FFmpeg + x264, GPL-3.0, LEG-1) and keybinds (Accessibility)
  would need VideoToolbox encoding and Input Monitoring first. Not yet
  run on a Mac (DEVICE-CHECKLIST §4.4).

- **2026-11-12 — 1.5: recordings, the channel timer, the places.**
  REC-1: native server-side recording of a voice channel (permission
  `record`, the `recorder` role, `/record` and the channel menu, the
  REC label, `recording.*` settings), one mixed WAV delivered by
  "Server" to the people in it and nobody else, start and stop in the
  activity and the audit; CLK-1: the channel timer from first join to
  last leave; BLOB-1: streamed downloads of any size; NAV-1: the
  rail (the channel list or Channel view, Chat, Messages) at every width,
  replacing the Messages section — joining a call opens Channel view,
  Messages is an inbox with previews (`DM_PREVIEW`) and the
  conversation, Leave call keeps the connection — "General" renamed
  Chat, the admin logs moved to the admin panel; CAM-0/CAM-2: cameras on the wire, received on Channel view's
  tiles and sent from the desktops with a mirrored self-view (checked
  on devices as CAM-1; the phones are CAM-3). Decisions in PERSISTENCE-SPEC §12.

- **2026-12-29 — brought up to 2.0.0.** Finished, or no longer true:
  CLI-2 (a decoder refuses a picture that is too large, review 2026-12
  P0-4), REL-1's gate, REL-2 on macOS, REL-5 (one release train
  publishes everything, the version file last), UPD-2's 30 s limit,
  UPD-3 for the version file, CAM-3 (the phones' cameras are written;
  seeing them on devices is CAM-1), PRD-8's unused names, SEC-10's log
  rotation, SEC-11's admin pages and blob references, MOB-13's two build
  counters. The entries as they stood:

- [ ] **CLI-2 [P0][S] Oversized video from a malicious sharer.** The
  FFmpeg decoder has no `max_pixels` and builds a scaler and an RGBA
  frame at whatever size the SPS says (`video/src/codec.rs` ~620–746).
  Set `max_pixels` (3840×2160), reject frames above it or above twice
  the announced size. Same check for MediaCodec/VideoToolbox outputs.

- [ ] **UPD-1 [P0][M] Sign what the updater installs.** It fetches
  `baucord.com/version` and the zip and installs it with no hash or
  signature check (`frontend/src/updater.rs` ~168–325); the release
  job uploads with a bucket-wide key through an unpinned third-party
  action (`release.yml` ~443, `web.yaml` ~26). Sign a manifest
  (version + SHA-256 per zip) with an offline ed25519/minisign key,
  embed the public key, verify before extracting, `https_only` (the
  macOS bundle zip too, `baucord-v<v>-macos.zip`, 2026-10-24);
  scope the bucket token to release objects; replace the action with
  a pinned `aws s3 cp`.

- [ ] **UPD-2 [P1][S] Downloads longer than 30 s always fail**
  (`timeout_global(30 s)` covers the body, `updater.rs` ~185; the zips
  are tens of MB). Connect and idle timeouts instead, retry/resume,
  temp file + rename; the companion binary is replaced after the main
  one, so a failure leaves a half-update. *2026-12-03 (1.7.0):* a
  15 s connect and a 30 s per-read timeout replace the total; the
  download is a `.part` renamed when whole (since 2026-10). Left:
  retry/resume, and the companion's half-update.

- [ ] **UPD-3 [P1][S] Pre-releases reach every user**: every workflow
  fires on `release: published`, which includes pre-releases, and the
  R2 `version` file moves too (the Docker image no longer moves
  `latest` for one, §7). Guard on `github.event.release.prerelease`.
  *2026-10-16 (review 2026-10, P2-27):* the `version` file and the
  site no longer move for a pre-release or an older tag. Left: the
  phone workflows.

- [ ] **REL-1 [P0][S–M] A CI gate.** *In part, 2026-10-12:*
  `pr-check.yaml` is enabled again and rewritten — nightly
  `fmt --check`, `cargo check --locked` of the desktop build and the
  phones' shared code, clippy, and the tests of the nine crates that
  need no display (the versions test among them), in a Debian 13
  container, on pull requests and on pushes to `main`. It **ran green
  on GitHub on `0b8c374`** (2026-10-12, §7), the six socket-wait tests
  (§8) included: they fail only in the sandbox. *2026-10-16 (review
  2026-10, P2-29, P3-59, T6):* `--locked` in `release.yml`'s build, the
  Android release build and the iOS Release script too; one clippy
  pass instead of a check and a clippy; the nightly pinned
  (`nightly-2026-10-10`); `tools/chat-scroll-sim` and a Windows
  type-check from Linux (MinGW, eight crates) as jobs of their own.
  The release guard reads the workspace version every shipped crate
  inherits. *2026-10-27 (review 2026-10-27, P1-4):* `pr-check.yaml`
  is callable (`workflow_call`, with a `ref`), and every release
  workflow runs it on the tagged commit as a `check` job that the
  publishing jobs `needs:` — `release`, the Android `publish` job,
  the iOS build, the image push. Left: clippy does not yet deny
  warnings (the crates carry pedantic ones).
- [ ] **REL-2 [P1][M] Code signing**: Windows (Azure Trusted Signing or an
  OV certificate) and macOS (Developer ID, a real `.app` with an
  `Info.plist` — which is also how macOS attributes the microphone and
  screen-recording prompts — and notarization). Unsigned self-replacing
  executables trip SmartScreen, Gatekeeper and antivirus heuristics.
- [ ] **REL-3 [P1][M] Signing secrets are exposed to build scripts.**
  Android, since D62 (§7): builds without the key in its environment,
  signs in later steps, no persisted token — but on the same runner,
  so a build script could tamper with the signing tools, and
  `contents: write` is still workflow-wide. iOS (`ios-release.yml`) is
  unchanged. Fix: build without secrets, sign in a separate job,
  `contents: read`, `persist-credentials: false`, upload from a
  separate job.

- [ ] **REL-5 [P1][S] The website can advertise versions that do not
  exist yet**: `web.yaml` runs after any successful "Build and
  Release", including the cache-seeding pushes to `chunk`, and stamps
  that branch's version. Run only for releases, or read the version
  from the published `version` file. Since D55 the page also links the
  APK, which `android-release.yml` uploads on its own schedule: until
  it lands, the Android link 404s (minutes). Deploying the page after
  both workflows, or hiding a row whose HEAD fails, closes it.
  *Since:* the page deploys after a release run only (1.2.1, review
  P2-50), and only for the newest stable tag (2026-10-16, review
  2026-10 P2-27: a rebuilt older tag or a backport moved it, the
  `version` file and Docker's `latest` backwards). *2026-10-27 (review
  2026-10-27, P1-3):* a push's deploy (the `web/` path, and
  `Cargo.lock`, which a version bump rewrites) stamps the version the
  `version` file names — what is downloadable — or the newest stable
  tag, never `main`'s `Cargo.toml`; and the page hides a download row
  whose `HEAD` answers 404, which also covers the APK's minutes.

- [ ] **MOB-5 [P0][M] Store pipelines.** Android is done (§7;
  ANDROID-SPEC D62). Left: on Play's side, give it our release key as
  the app signing key, which is also the upload key (PLAY-STORE.md §4,
  the user); later, upload from CI through the Play Developer API. iOS
  is done (TestFlight upload with the dSYMs, 2026-10-23, §7).

- [ ] **CAM-1 [P1][S] Desktop cameras, on real machines.** Sending is
  written (`video::camera` over nokhwa's Media Foundation,
  `AVFoundation` and V4L2 backends; the client's `camera` thread;
  ARCHITECTURE §5) and compiled on Linux only: the Windows and macOS
  backends have not met a compiler in this repository, and no camera
  has been opened. Done = DEVICE-CHECKLIST §5a's camera lines hold on
  each desktop. (The camera picker is in Settings → Camera since 1.5.) Upstream the two nokhwa macOS fixes (the
  vendored `set_all`, the inverted format listing) and drop
  `third_party/nokhwa-bindings-macos`.
- [ ] **CAM-3 [P1][L] Cameras on the phones.** Per the spec's webcam
  plan: Camera2 into MediaCodec's input surface on Android,
  `AVCaptureSession` into a VideoToolbox compression session on the
  iPhone — both encoders are new (the phones only decode today) — a
  `video::camera::Camera` backend each, and the rotation in the chunk
  flags' two reserved bits. Done = a phone's camera seen on a desktop
  tile and the other way round.

- [ ] **PRD-8 [P2] Rough edges** (from SESSION-GUIDE's old §6): dialog
  `Field`s have no explicit select-all; the hover cursor over links is
  blocked under a `StyledText`; `profile_locked` on the user row is
  unused (the lock is the restriction); the string `chat-dm-received`
  and the `Tr` properties `ptt-tooltip`,
  `audio-devices-header`, `audio-system-default`, `keybinds-header`,
  `keybind-record` are unused (the first two messages are read with
  `t!`, the properties are not). The chat's horizontal scrollbar stays
  `as-needed` on purpose: a 2 px thumb above the composer means a row
  inflated the list again (SESSION-GUIDE §4).
