# Decisions

One row per decision: what was decided, whether it still stands, and
what implements it. The reasoning, as written on the day, is in
`docs/history/` (`decisions-android.md`, `-ios`, `-aec`,
`-persistence`).

- **Ids.** `ANDROID D53` here is what a comment calls "ANDROID-SPEC.md
  D53", and so on: the Android and iPhone lists share numbers, so the
  family is part of the id. `AEC` has D and E numbers. The server's log
  numbered only S1 and S2; S3 to S29 are given here, in the log's order.
  S and V numbers are unique, so a comment cites them alone
  ("DECISIONS.md S15").
- **Status.** *standing*; *amended by X* (it holds, but for what X
  changed); *reversed by X*; *history* (done once, or no longer
  applies). When a new decision changes an old one, change both rows.
- **A new decision** is a row in its family with the next number. If it
  needs more than a sentence of reasoning, add that to the family's file
  in `docs/history/`.

## 2.0.0

Ids `V1` on. Decided with the owner on 29 December 2026; the design is
`docs/history/2.0.0-spec.md`.

| id | decided | status | where |
|---|---|---|---|
| V1 | Settings apply at once. There is no Save; Undo brings back what a press took away | standing; reverses ANDROID D72 and D73 (IOS D62, D63) | `save_soon`, `settingsui.rs` |
| V2 | Clear log undoes instead of asking for a second click | standing; reverses P3-47 of the October review | `clear_log`, `logfile::set_aside` |
| V3 | A recording holds the people in the channel when it started, and only they see it and get the file | standing; amends SERVER S28 | `ActiveRecording`, `may_fetch` |
| V4 | A message is up to 2,000 characters and 4,000 bytes | standing | `MAX_MESSAGE_CHARS`, `MAX_CHAT_TEXT_BYTES` |
| V5 | The desktop opens its microphone in a voice room only | standing; reverses the desktop half of the lobby decision of 2026-10-07 (PRODUCTION-PLAN §6, 5); amends ANDROID D53 | `VoiceChat::capture_wanted` |
| V6 | A version floor at 1.5: an older app or server is told to update | standing; amends SERVER S11 | `features::FLOOR` |
| V7 | The phones send their own camera: Camera2 through the NDK, AVFoundation on iPhone, 640x480 and upright | standing; IOS-SPEC's "no camera" is no longer true | `video::camera2`, `video::avcapture`, `video::upright` |
| V8 | The window draws its own title bar on Windows and Linux, and runs its content under the system's on macOS. `BAUCORD_SYSTEM_TITLEBAR=1` brings the system's back | standing | `titlebar.rs` |
| V9 | `transcribe` is off by default for a server built by hand, and on in the Docker image | standing | `crates/server/Cargo.toml`, `Dockerfile` |
| V10 | The updater checks a download's SHA-256 against `baucord-v<version>-SHA256SUMS`. `https://baucord.com/version` stays a bare version string for ever | standing | `checksum_of`, `checksums_url` |
| V11 | A release is one workflow; phone build numbers are minutes since 1970 | standing; amends ANDROID D21 and D54, IOS D37 and D67 | `release-train.yml` |
| V12 | Database migrations 1 to 10 all stay, so a 1.5.2 database opens | standing | `MIGRATIONS` |
| V13 | A server that keeps V3 says so with a bit of its own. Against one without it the app shows the older notice, that whoever joins is recorded too | standing | `features::FIXED_RECORDINGS` |
| V14 | Admin opens for whoever holds a permission one of its sections needs, and lists those sections | standing | `adminui::SECTIONS` |
| V15 | `/grant` adds a role and `/revoke` takes one away; neither touches the others | standing | `role_change` |
| V16 | A call too big for the window shows the people heard last. A tile keeps its place; only the one quiet the longest gives theirs up, and not within three seconds of speaking | standing; replaces cameras first and speakers for three seconds | `app_core::stage` |
| V17 | A stream's window has our microphone and headphones and nothing else of the call | standing; amends IOS D43 | `viewer.slint` |
| V18 | Record is on the channel's row, where REC then is | standing | `RecordBtn` |
| V19 | Cobalt is the highlight to begin with, for a new install and for a settings file from before 2.0 | standing | `Highlight` |
| V20 | In a window the fill button stretches the picture; a phone's still cuts its edges. Zooming in is the wheel's and the pinch's | standing; amends ANDROID D41, IOS D33 for the desktop | `viewer.slint`, `stretched` |

## Android

D1 to D9 are ANDROID-SPEC §1. "Shared" rows hold on every host.

| id | decided | status | where |
|---|---|---|---|
| ANDROID D1 | The UI is Slint, through its Android activity backend | standing | `crates/android/Cargo.toml` |
| ANDROID D2 | A `NativeActivity`, not a `GameActivity` | amended by ANDROID D30 | `BaucordActivity` |
| ANDROID D3 | Version one is voice and chat | history; grew with ANDROID D23, D30, D52 | no code |
| ANDROID D4 | An APK installed by hand, signed with our key | amended by ANDROID D62 | `android-release.yml` |
| ANDROID D5 | As little Java as possible, and no Kotlin | standing | `android/app/src/main/java/dev/baucord/` |
| ANDROID D6 | Android 10 at least (SDK 29); target and compile SDK 36 | standing | `android/app/build.gradle.kts` |
| ANDROID D7 | arm64 for phones, x86_64 for the emulator | standing | `cargoTargets` |
| ANDROID D8 | The engine lives once per process, not per Activity | not done; ANDROID D11 holds instead (MOB-8) | no code |
| ANDROID D9 | The desktop's Slint glue becomes a shared `frontend` crate | standing | `crates/frontend` |
| ANDROID D10 | The first milestone runs the real client; `hello` stays as a toolchain test | standing | `hello.rs` |
| ANDROID D11 | The process ends when the Activity is destroyed | standing | `android_main` |
| ANDROID D12 | The workspace's `slint` entry serves Android as it is | standing | `Cargo.toml` |
| ANDROID D13 | No Kotlin at first, then a Kotlin service | amended by ANDROID D30: the service is Java | `VoiceService.java` |
| ANDROID D14 | No separate mobile root in `ui` | standing | no code |
| ANDROID D15 | The microphone permission is asked for at startup, for now | standing | `request_missing_permissions` |
| ANDROID D16 | The other windows are refused on a phone, with a toast | reversed by ANDROID D22, D23, D71 | no code; the reason is `SINGLE_WINDOW_HOST` |
| ANDROID D17 | JNI lives in `java.rs` | standing | `crates/android/src/java.rs` |
| ANDROID D18 | Gradle 8.14.3, AGP 8.13.0 | standing | `android/build.gradle.kts` |
| ANDROID D19 | Streams are decoded with MediaCodec through the `ndk` crate | standing; done in ANDROID D23 | `MediaCodecDecoder` |
| ANDROID D20 | `Cargo.lock` carries the Android entries | standing | `Cargo.lock` |
| ANDROID D21 | CI builds Android on a published release only | amended by ANDROID D54, V11; pull requests also type-check it | `release-train.yml`, `pr-check.yaml` |
| ANDROID D22 | Settings is a page of the main window on Android | amended by ANDROID D71: on every host | `SettingsPanel` |
| ANDROID D23 | Stream viewing: MediaCodec into buffers, and a page instead of a window | standing | `MediaCodecDecoder`, `StreamViewerPanel` |
| ANDROID D24 | The playback cushion follows the device's callback size | standing | `output::Cushion` |
| ANDROID D25 | Echo cancellation through the voice-call streams | amended by ANDROID D31, D46 | `native/aaudio.rs` |
| ANDROID D26 | The narrow layout shows one page at a time | standing; the shell was redrawn in 2.0 | `narrow-chat-open`, `drill` in `main.slint` |
| ANDROID D27 | Scroll views pan under a finger only when told to | standing | `mouse-drag-pan-enabled` |
| ANDROID D28 | Narrow Settings is a list, then a section over it | standing; now `PageShell` | `settings-section-open` |
| ANDROID D29 | The manifest opts out of predictive back | standing | `enableOnBackInvokedCallback` |
| ANDROID D30 | One Java subclass of `NativeActivity`, for the file picker, links and saving | amended by ANDROID D69 | `BaucordActivity` |
| ANDROID D31 | The app picks where call audio plays | standing | `audio::route`, `setCommunicationDevice` |
| ANDROID D32 | The phone review: a question before Reset, no push-to-talk or screen sharing on a phone | standing | `Theme.touch`, `State.touch-host` |
| ANDROID D33 | Java calls go to the Activity, not to `ndk_context`'s object | standing | `java::with_activity` |
| ANDROID D34 | A foreground service keeps the session off screen | amended by ANDROID D63, D69 | `VoiceService` |
| ANDROID D35 | Pages keep clear of the system bars and the keyboard | standing | `safe-area-insets` in `main.slint` |
| ANDROID D36 | The launcher icon is rendered from the repository's picture | standing; the picture is `icon-dog.png` since 2.0 | `LauncherIconTask` |
| ANDROID D37 | `run.ps1` starts the app as its icon does | standing | `android/run.ps1` |
| ANDROID D38 | Slint 1.18.1 | history; 1.19.1 since 2.0 | `Cargo.toml` |
| ANDROID D39 | `versionName` is the crates' version | standing | `baucordCrateVersion` |
| ANDROID D40 | Open config folder is hidden on touch hosts | standing | `State.touch-host` |
| ANDROID D41 | The stream page fills the screen | standing | `State.watch-fill` |
| ANDROID D42 | A compact sidebar on a short screen | reversed in 2.0 by the call card | no code |
| ANDROID D43 | Workers sleep, and nothing is drawn in the background | amended by ANDROID D67, D68, D69, D74 | `set_host_visible`, `inbound_wake` |
| ANDROID D44 | The stream page has your own mute and deafen, and zoom | standing | `viewer.slint` |
| ANDROID D45 | The screen stays on while a stream is watched | standing | `keep_screen_on` |
| ANDROID D46 | The canceller is switched on and read back on our own session | standing | `AcousticEchoCanceler` |
| ANDROID D47 | Settings → Debug shows, sends and clears the log | standing; clearing is V2 | `MAX_LOG_UPLOAD_BYTES`, `DebugSection` |
| ANDROID D48 | A word the keyboard is composing counts as typed | standing | `commit-composition` |
| ANDROID D49 | The channel list's header is one row of actions | amended in 2.0: Admin is on the rail | `sidebar.slint` |
| ANDROID D50 | The stream can be turned while the phone's rotation is locked | standing | `State.watch-rotated` |
| ANDROID D51 | Voice waits for the call's route before it opens | standing | `getAudioDevicesForAttributes` |
| ANDROID D52 | Notifications for messages and for a call starting; a chime respects the ringer | amended by ANDROID D74 | `Notices`, `chime_route` |
| ANDROID D53 | A phone opens no microphone in the lobby or while muted | amended by ANDROID D67, D70, D74 and V5 | `RELEASES_MIC`, `set_presence` |
| ANDROID D54 | The release workflow uses maintained actions, and a release can be rebuilt by its tag | amended by V11 | `release-train.yml` |
| ANDROID D55 | The APK is on the website, named like the desktop's files | standing | `web/index.html`, `release-train.yml` |
| ANDROID D56 | A watched stream plays through the call's output | amended by ANDROID D61 | `stream::mix` |
| ANDROID D57 | Only the picture that will be shown is converted | standing | `yuv::to_rgba_into`, `present.rs` |
| ANDROID D58 | Settings → Debug has Copy log | standing | `copy_log` |
| ANDROID D59 | MediaCodec's pictures are paced, not dropped | standing | `video::held`, `emit_picture` |
| ANDROID D60 | A stream's stereo becomes mono without cancelling | standing | `stream::downmix` |
| ANDROID D61 | A stream's backlog drains by playing faster | amended by ANDROID D67: the levels live in `stream::pace` | `Source::mix_into` |
| ANDROID D62 | A Play bundle beside the APK, both signed after the build | standing | `android-release.yml` |
| ANDROID D63 | The service's type follows the room | standing | `sync_keep_alive`, `specialUse` |
| ANDROID D64 | Block, report, delete my account, and the terms, on the phones; long press opens a row's menu | amended by ANDROID D71; the long press is `Pressable`'s | `app/safety.rs`, `Pressable` |
| ANDROID D65 | Joins, leaves and notices go to Activity, not into Chat | standing, shared | `app/activity.rs` |
| ANDROID D66 | The chat keeps to the newest message by the reader's input, not by position | standing, shared | `ChatPane`, `tools/chat-scroll-sim` |
| ANDROID D67 | Every loop waits for an event or a named deadline; the AFK room counts as out of a room | amended by ANDROID D74, shared | `next_deadline`, `next_poll` |
| ANDROID D68 | The keep-alive is 5 s, and a quiet session gets no voice reports | amended by ANDROID D74, shared | `CLIENT_KEEP_ALIVE`, `QUIET_REPORTS` |
| ANDROID D69 | The wake lock lasts ten minutes at a time; a file is saved through a descriptor | standing | `WAKE_LOCK_MS`, `beginDownload` |
| ANDROID D70 | Settings → Audio opens the microphone for its meter | standing, shared; amends ANDROID D53 and V5 | `set_audio_tab_open` |
| ANDROID D71 | Settings and Admin are pages on every host | standing, shared; the shell is `PageShell` since 2.0 | `SettingsSurface`, `PageShell` |
| ANDROID D72 | Settings' Close puts back what the page changed; a person's actions are in one menu; pages keep to a column | Close reversed by V1; the menu stands; the column amended by ANDROID D75 | `admin_user_menu`, `PageScroll` |
| ANDROID D73 | Only Save and close keeps a change; a quit with changes asks; the section list scrolls | Save and the question reversed by V1; the scrolling list stands | `leave_app`, `PageShell` |
| ANDROID D74 | The server pings a quiet session every 20 s; a phone in the background stops watching; a mention has its own chime | standing, shared | `SERVER_KEEP_ALIVE`, `host_hidden`, `notice::Tone` |
| ANDROID D75 | The pages' footers span the window | reversed by V1: there is no footer | no code |
| ANDROID D76 | A role's editor is a page in place of the list | standing, shared | `RoleEditor` |

## iPhone

D1 to D13 are IOS-SPEC §1.

| id | decided | status | where |
|---|---|---|---|
| IOS D1 | The UI is Slint, on winit with the Skia renderer | standing | `crates/ios/Cargo.toml` |
| IOS D2 | No Swift or Objective-C in the app; the platform is called through `objc2` | standing | `crates/ios/src/host.rs` |
| IOS D3 | Version one is voice, chat and viewing shares | history | no code |
| IOS D4 | iOS 17 at least | standing | `ios/project.yml` |
| IOS D5 | iPhone only, arm64 only | standing | `ios/project.yml` |
| IOS D6 | Slint 1.18.1 for the whole workspace | history; 1.19.1 since 2.0 | `Cargo.toml` |
| IOS D7 | The iOS host picks winit and Skia itself | standing | `render.rs` |
| IOS D8 | Echo cancellation is Apple's voice-processing unit | standing; built in IOS D47 | `native/vpio.rs` |
| IOS D9 | Streams are decoded with VideoToolbox | standing; built in IOS D30 | `VideoToolboxDecoder` |
| IOS D10 | Installs from Xcode, Ad Hoc builds, TestFlight for anyone else | amended by IOS D67 | `ios-release.yml` |
| IOS D11 | The app icon is rendered from the repository's picture | amended by IOS D67; the picture is `icon-master.png` since 2.0 | `render_icon.sh` |
| IOS D12 | The bundle id is `dev.baucord`, and a machine may set its own | standing | `Base.xcconfig` |
| IOS D13 | The `audio` background mode keeps a connected app alive | standing; App Review may refuse it in the lobby (PRODUCTION-PLAN §6, 2) | `ios/project.yml` |
| IOS D14 | Slint 1.18.1 on every platform | history; 1.19.1 since 2.0 | `Cargo.toml` |
| IOS D15 | iOS code is type-checked on Linux | standing; pull requests also check it on macOS | `pr-check.yaml` |
| IOS D16 | The audio callback's thread is not promoted on iOS | standing | `promote_current_thread` |
| IOS D17 | No DSCP mark on IPv6 on iOS | standing | `set_tclass_v6` |
| IOS D18 | The lifecycle comes from the scene's notifications | standing | `lifecycle.rs` |
| IOS D19 | Settings are written when the app goes to the background | standing | `persist_for_background` |
| IOS D20 | The first milestone runs the real client; `hello` stays | standing | `hello.rs` |
| IOS D21 | XcodeGen and one cargo build phase; signing in an uncommitted file | standing | `ios/project.yml` |
| IOS D22 | `run.sh` works under bash 3.2 | standing | `ios/run.sh` |
| IOS D23 | The iOS host was read by a second reviewer | history | no code |
| IOS D24 | Any simulator on iOS 17 or later | standing | `ios/run.sh` |
| IOS D25 | One version for every public crate | standing; nine crates, written once | `tests/versions.rs` |
| IOS D26 | `run.sh` says when the simulator's runtime is missing | standing | `ios/run.sh` |
| IOS D27 | No reader leaves a pipe early under `pipefail` | standing | `first_line` in `ios/run.sh` |
| IOS D28 | The smoke test ran in the simulator | history | no code |
| IOS D29 | No Quit on iOS | standing | `HOST_CAN_QUIT` |
| IOS D30 | Stream viewing through VideoToolbox | standing | `VideoToolboxDecoder` |
| IOS D31 | Files and links go through the system's pickers, in Rust | standing | `PHPickerViewController`, `host.rs` |
| IOS D32 | winit's log is kept to errors | standing | `crates/ios/src/logging.rs` |
| IOS D33 | The stream page fills the screen | standing; ANDROID D41 | `State.watch-fill` |
| IOS D34 | The safe area is read again after a rotation | standing | `insets.rs` |
| IOS D35 | A compact sidebar on a short screen | reversed in 2.0; ANDROID D42 | no code |
| IOS D36 | One delivery per pick | standing | `PickSlot::claim` |
| IOS D37 | CI builds an Ad Hoc app on a release | amended by IOS D67, V11 | `ios-release.yml` |
| IOS D38 | `run.sh --device` finds the signing team itself | standing | `ios/run.sh` |
| IOS D39 | The host measures the safe area too, as a floor | amended by IOS D46 | `set_host_insets` |
| IOS D40 | Half-drawn glyphs: a switch to find the cause, no workaround | standing, open | `BAUCORD_RENDERER` |
| IOS D41 | Worker threads sleep when there is nothing to do | amended by IOS D57, D64 | `inbound_wake` |
| IOS D42 | Nothing is drawn in the background | amended by IOS D57, D64 | `set_host_visible` |
| IOS D43 | Your own microphone and headphones on the stream page | amended by V17; ANDROID D44 | `set_self_audio` |
| IOS D44 | Pinch to zoom the stream | standing | `pinch-from-touch` |
| IOS D45 | The screen stays on while a stream is watched | standing | `keep_screen_on` |
| IOS D46 | The status bar is a floor for the top inset | standing | `insets.rs` |
| IOS D47 | The voice-processing unit carries the call | amended by IOS D51, D64; not confirmed on a phone | `vpio::prepare` |
| IOS D48 | Settings → Debug shows and sends the log | standing; ANDROID D47 | `MAX_LOG_UPLOAD_BYTES` |
| IOS D49 | The one-row header, Rotate and the composing word, shared | amended as ANDROID D49 | `State.watch-rotated` |
| IOS D50 | Notifications; the chime follows the ring switch | amended by IOS D64 | `notices.rs`, `chime_route` |
| IOS D51 | No microphone in the lobby or while muted; a plain output keeps the app alive | amended by IOS D57, D60, D64 | `set_mic_muted` |
| IOS D52 | A watched stream plays through the voice unit in a room | standing; ANDROID D56 | `stream::mix` |
| IOS D53 | Copy log | standing; ANDROID D58 | `copy_text` |
| IOS D54 | A stream's stereo becomes mono without cancelling | standing; ANDROID D60 | `stream::downmix` |
| IOS D55 | A stream's backlog drains by playing faster | amended by IOS D57; ANDROID D61 | `Source::mix_into` |
| IOS D56 | Block, report, delete my account, the terms | standing; ANDROID D64 | `app/safety.rs` |
| IOS D57 | Loops wait for events; the AFK room is out of a room | amended by IOS D64; ANDROID D67 | `next_deadline` |
| IOS D58 | The lobby's keep-alive and quiet reports | amended by IOS D64; ANDROID D68 | `CLIENT_KEEP_ALIVE` |
| IOS D59 | The decoded picture is copied once, and shared code moved to `app-core` | standing | `yuv::pack_rows`, `FileSink` |
| IOS D60 | Settings → Audio opens the microphone; the meters are eased | standing; ANDROID D70 | `set_audio_tab_open`, `app_core::meter` |
| IOS D61 | Settings and Admin are pages on every host | standing; ANDROID D71 | `PageShell` |
| IOS D62 | Settings' Close puts back | reversed by V1; ANDROID D72 | no code |
| IOS D63 | Only Save and close keeps a change; the section list scrolls | Save reversed by V1; ANDROID D73 | `PageShell` |
| IOS D64 | Other apps' sound goes on outside a room; the lobby uses long buffers; the background stops watching | standing; ANDROID D74 | `avsession::options`, `prefer_quiet_io` |
| IOS D65 | The pages' footers span the window | reversed by V1; ANDROID D75 | no code |
| IOS D66 | A role's editor is a page in place of the list | standing; ANDROID D76 | `RoleEditor` |
| IOS D67 | TestFlight from CI, a privacy manifest, an opaque icon | build numbers amended by V11 | `ios-release.yml`, `PrivacyInfo.xcprivacy` |
| IOS D68 | The encryption question is answered in the Info.plist; France stays out | standing | `ITSAppUsesNonExemptEncryption` |

## Echo cancellation

D1 to D7 are AEC-SPEC §1.

| id | decided | status | where |
|---|---|---|---|
| AEC D1 | The platform's canceller first; our own only as a measured fallback | standing | `aec::wants_aec` |
| AEC D2 | One setting: Automatic, Always, Off. Automatic means only on speakers | standing | `AecMode` |
| AEC D3 | On Windows only the call path uses the Communications category | standing | `native/wasapi.rs` |
| AEC D4 | With cancellation, "Default" is the Communications device | amended by AEC E13 | `communications_default` |
| AEC D5 | What runs is verified and reported, not assumed | standing | `AecReport` |
| AEC D6 | RNNoise stays on beside the platform's own | standing; it is no longer a setting | `processor/denoise.rs` |
| AEC D7 | The fallback is chosen from users' reports | standing, not chosen | no code |
| AEC E1 | The contract is a module with no platform in it | standing | `aec.rs` |
| AEC E2 | The report names no vendor: Windows does not say | standing | `AecTier` |
| AEC E3 | The engine owns the plan, made with both streams closed | standing | `plan_aec` |
| AEC E4 | Android's streams go through `ndk`, only when cancelling | amended by AEC E9, ANDROID D31 | `native/aaudio.rs` |
| AEC E5 | Windows sets the category on every open and names the reference | amended by AEC E13, E16 | `native/wasapi.rs` |
| AEC E6 | A picker, a status line and a hint in Settings | standing | `audio-aec-hint` |
| AEC E7 | Still open: a probe, the telemetry column, macOS and Linux | amended by AEC E12 | no code |
| AEC E8 | One voice-unit backend for iPhone, then macOS | iPhone done (AEC E10); macOS open | `native/vpio.rs` |
| AEC E9 | Android's call streams avoid the low-latency path and read the canceller back | standing | `AudioPerformanceMode::None` |
| AEC E10 | The iPhone's voice unit, both sides or neither | standing | `vpio::prepare` |
| AEC E11 | Every call stream asks Windows not to lower other apps | amended by AEC E14: every stream asks | `ask_not_to_duck` |
| AEC E12 | On a phone a watched stream is part of the reference | standing | `stream::mix` |
| AEC E13 | "Default" is resolved once, and an output change moves both sides | amended by AEC E14, E16 | `set_output_device` |
| AEC E14 | A plain stream is opened by its id, and our own sound opts out of being lowered | standing | `stream_device`, `keep_own_volume` |
| AEC E15 | Windows 10 on speakers: keep the canceller, and tell the user | amended by AEC E16 | `tell_lowering_once` |
| AEC E16 | The call path is wanted in a voice room only, and opened by its id | standing | `call_path_wanted` |

## Server

S1 and S2 are the log's own numbers.

| id | decided | status | where |
|---|---|---|---|
| SERVER S1 | Block, report and delete my account, behind `SAFETY` | standing | `server/safety.rs` |
| SERVER S2 | A policy snapshot older than our own writes is never taken; schema 7 is one way; pages are cut to fit | standing | `RELOAD_PATIENCE`, `ask_behind_writes` |
| SERVER S3 | A profile is a message of its own, not a field of `UserDetails` | standing | `UserProfile` |
| SERVER S4 | A kick forgets keys and roles; a ban is a restriction | standing | `server/moderation.rs` |
| SERVER S5 | No invite links: an address, a port and a code | standing | `invite.rs` |
| SERVER S6 | Admins may edit admins; the last one keeps the role | amended by SERVER S10 | `set_roles` |
| SERVER S7 | A gated channel stays listed; joining is where it is refused | standing | `ChannelDetails` |
| SERVER S8 | A channel from the config file is not renamed from the UI | standing | `ConfigOwned` |
| SERVER S9 | Progress is added on the tick, once a minute | standing | `flush_progress` |
| SERVER S10 | Disconnect reaches anyone; kick and ban spare administrators | standing | `is_admin`, `server/moderation.rs` |
| SERVER S11 | A new variant gets a new feature bit | amended by V6: bits up to 1.5 are the floor | `features::ALL` |
| SERVER S12 | Everyone's xp is on the wire | standing | `UserProgress` |
| SERVER S13 | A chat message earns 1 xp | standing | `XP_MESSAGE` |
| SERVER S14 | The replay ring serves a server without persistence too | standing | `replay_history` |
| SERVER S15 | The default channel is a lobby: there you see and are not seen | standing | `with_lobby` |
| SERVER S16 | No xp in the AFK channel | standing | `flush_progress` |
| SERVER S17 | A picture is a message with a blob, with the same menu less Edit | standing | `app_core::menu` |
| SERVER S18 | A gold badge is a colour; the gold name is a permission | standing | `GOLD_NAME` |
| SERVER S19 | A person is dragged onto a channel to move them | standing | `MoveUser` |
| SERVER S20 | The Live mark opens the stream | amended in 2.0: the whole tile does | `tile-activated` |
| SERVER S21 | Deleting others' messages is a permission of its own | standing | `DELETE_MESSAGES` |
| SERVER S22 | The log level is a setting; `RUST_LOG` overrides it | standing; it is in Settings → Debug | `LoggingSettings` |
| SERVER S23 | Chat is general and direct messages; channels have no text | standing | `Conversation` |
| SERVER S24 | 50 MB a file, 500 MB a person a day, 20 GB in all, by default | standing | `FileSettings` |
| SERVER S25 | The device key is the identity, and an invite is the only door | standing | `Auth` |
| SERVER S26 | The first admin comes from an invite printed in the startup log | standing | `Bootstrap invite` in `crates/server/src/server.rs` |
| SERVER S27 | The server never changes the config file; it only writes a first one with defaults | standing | `crates/server/src/config.rs` |
| SERVER S28 | The server records, and delivers the file in the Server conversation | amended by V3 on who is recorded | `server/recording.rs` |
| SERVER S29 | A channel's timer is not kept over a restart | standing | `server/clocks.rs` |

What the owner decided about the product, and what waits on the owner,
is PRODUCTION-PLAN.md §6.
