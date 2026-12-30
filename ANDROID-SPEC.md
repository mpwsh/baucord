# baucord — Android technical spec

> The Android client as it is. The decisions behind it (D1 on) are rows
> in `docs/DECISIONS.md`, `ANDROID D1` to `D76`. Where it stands is
> START-HERE §5; what is left, the MOB items of `PRODUCTION-PLAN.md`.

## 0. Purpose and scope

An Android client for the baucord server, running the **same Rust
engine** and the **same Slint UI** as the desktop: voice with the
platform's echo cancellation, chat and direct messages, files, viewing
screen shares, cameras both ways, Settings and Admin, notifications
while connected. It is distributed as a **sideloaded APK** (and, next,
through Google Play), for arm64 phones on Android 10 or later.

Not on Android, by choice or not yet: sharing the phone's screen (the
button is hidden), keybinds and push-to-talk, an updater (an APK installs over the last one; Play
will update it), push notifications (PRODUCTION-PLAN PRD-1), tablet
layouts, 32-bit ARM.

## 1. Decisions of the first draft

| # | decision | why |
|---|---|---|
| D1 | UI in Slint via `backend-android-activity-06` | one UI codebase; `frontend` glue shared with desktop; the team's toolkit |
| D2 | `NativeActivity` (Slint's `native-activity` feature), not `GameActivity` — subclassed since D30 (`BaucordActivity`) | no Kotlin Activity at all; the platform supplies the Activity class |
| D3 | v1 = voice + chat — since grown: stream viewing (D23), files (D30), notifications (D52) | as agreed |
| D4 | Sideloaded APK, signed with our own key — the same key signs the Play bundle (D62) | no Play review; Play's API-36 / 16 KB rules still followed so a store build is a config change later |
| D5 | The platform language kept to the irreducible minimum: three Java classes (§10.1), the manifest, Gradle — Java, not Kotlin (D13, D30) | everything else is Rust calling the platform over JNI |
| D6 | `minSdk 29` (Android 10), `targetSdk 36`, `compileSdk 36` | AAudio's floor is 26; 29 is where permissions and audio behave consistently; 36 is current |
| D7 | Only `arm64-v8a` on devices, `x86_64` for the emulator | 64-bit phones since Android 10; halves build time |
| D8 | The Rust engine lives once per process, not per Activity — *not done*: the process ends with the Activity (D11), so whatever destroys the Activity ends the call (MOB-8) | Android recreates Activities; the connection must not follow them |
| D9 | The desktop's Slint glue is extracted into a shared `frontend` crate before any Android code depends on it — done in 1.1.6 (§5) | the only way to get parity without a second 8k-line host |

Open: whether RNNoise stays on under the platform's own noise
suppression (§6.4). It is on, as on the desktop.

## 2. Where things live

```
baucord/
  crates/
    android/                  the cdylib: lib.rs (android_main), java.rs (every
                              JNI call), host.rs (the frontend's Hooks), logging.rs
                              (logcat + baucord.log), hello.rs (the smoke test)
    frontend/                 the UI logic every host runs (§5)
    audio/src/native/         aaudio.rs, android.rs, pump.rs: the call path (§6)
    video/src/                mediacodec.rs, stream decoding (D23, D57, D59);
                              camera2.rs and mediacodec_encoder.rs, the phone's camera
  android/                    the Gradle project (no Rust in here)
    settings.gradle.kts, build.gradle.kts   AGP 8.13.0
    gradle.properties         cargoTargets / cargoFeatures knobs
    gradle/ gradlew gradlew.bat              Gradle 8.14.3 wrapper
    app/build.gradle.kts      runs cargo-ndk before pre<Variant>Build; renders the
                              launcher icon (D36)
    app/src/main/AndroidManifest.xml
    app/src/main/java/dev/baucord/   BaucordActivity, VoiceService, Notices (§10.1)
    app/src/main/res/         theme, strings, the status-bar icon (D52)
    app/src/main/jniLibs/     written by cargo-ndk, git-ignored
    run.ps1, run.cmd          build, install, launch, logcat (§11)
    notification-icon.py      cuts the status-bar silhouette from the icon (D52)
  .github/workflows/android-release.yml   the signed APK and AAB, called by release-train.yml (D62)
```

The Rust side of Android is a normal workspace member (`crates/android`)
so `cargo ndk … build -p android` and the rules in `docs/rules/` apply
to it unchanged. The Gradle project sits beside `crates/` because
it is not Rust and Cargo must not see it; it consumes what cargo-ndk
drops into `jniLibs`.

### 2.1 Workspace Cargo.toml

- `members = ["crates/*"]` picks the crate up; `resolver = "2"` is
  set (a virtual workspace without it falls back to resolver 1, which
  activates features for dependencies of every target at once).
- The `[workspace.dependencies] slint` entry (`default-features =
  false`, `std`, `backend-winit`, `renderer-skia`, `renderer-software`,
  `compat-1-2`) serves Android as it is. `i-slint-backend-winit` and
  `i-slint-renderer-femtovg` are `cfg(not(target_os = "android"))`
  dependencies of the selector and of `slint` itself, so they resolve
  to nothing on the Android target (`cargo tree -p android --target
  aarch64-linux-android` shows no winit, femtovg, softbuffer or wgpu;
  D12, D38). The Android backend brings the Skia renderer itself;
  `android` only adds `backend-android-activity-06`.
- **Always build the Android crate with `-p android`.** Its `frontend`
  dependency has `default-features = false`; a workspace-wide build
  (`--workspace`, or `-p desktop -p android`) would unify
  `frontend/desktop` back in and pull arboard, global-hotkey, rfd and
  the rest for the phone.

### 2.2 The library name

The crate is called `android` but the library must not be
`libandroid.so` — that is the NDK's own library and the loader would
pick the system one. `crates/android/Cargo.toml`:

```toml
[lib]
name = "baucord_android"
crate-type = ["cdylib"]
```

and the manifest's `android.app.lib_name` meta-data is
`baucord_android`.

## 3. Toolchain: what to install, from where

android/README.md §1 is the list: the SDK and NDK, CMake with Ninja, a
JDK 21, `cargo-ndk`, the Rust targets of the pinned toolchain, and the
environment variables. Slint draws with Skia, which `skia-bindings`
downloads prebuilt on the first build. If it ever builds Skia from
source instead (30 minutes and more), pin `SKIA_BINARIES_URL`.

## 4. Runtime architecture on Android

### 4.1 Process, activity, service

- The APK loads `libbaucord_android.so`; `android_main` (in
  `crates/android/src/lib.rs`) runs on the Activity's native thread and
  is the Slint event loop. It sets up the log and the panic hook (once
  per process), points `client::config` at the app's private folder,
  asks for the runtime permissions (§4.4), then runs
  `frontend::app::run()` — and ends the process when that returns
  (D11): the engine lives as long as the Activity, not beyond it (D8,
  MOB-8). The manifest's `configChanges` list keeps rotation, the
  keyboard, density, locale and the UI mode from recreating it.
- **Off screen** the process and the connection are kept by
  `VoiceService`, a foreground service started while connected (D34):
  of type `microphone` in a voice room and `specialUse` in the lobby
  (D63), with a partial wake lock in a room only, and a notification
  that says so. A reconnect pending in the background keeps it.
- What only feeds the screen — stats lines, GIFs, stream frames, the
  device poll — stops while the app is off screen and comes back with
  it (`set_host_visible`, D43).

### 4.2 Threads

Same as desktop (`ARCHITECTURE.md`): Slint on the main thread, the
network thread, the voice worker, the screen thread while a stream is
watched (decoding only), plus AAudio's own callback threads for
capture and render. The network thread sleeps until a datagram, a
command or the transport's next timer (a `poll(2)` watcher on the
socket, D43) — no idle polling. The audio workers run at Android's
`THREAD_PRIORITY_AUDIO` (D24).

### 4.3 Lifecycle events

`slint::android::init_with_event_listener` receives the
`android-activity` poll events; `lib.rs` handles:

- `Start` / `Stop` — `frontend::app::set_host_visible(true/false)`
  (§4.1).
- `Resume` — re-checks the runtime permissions and logs any still
  missing.
- `Destroy` — logged; the process ends after `run()` returns (D11).
- `Pause`, `LowMemory`, focus and configuration changes — logged.

### 4.4 Permissions

Runtime: `RECORD_AUDIO`, and `POST_NOTIFICATIONS` from Android 13,
asked for together at startup (D15) through
`BaucordActivity.askPermissions` (D33) and re-checked on every
`Resume`. `CAMERA` is asked for the first time the camera button is
pressed (`Hooks::ask_camera`). A grant while connected restarts the service so its type
and notification apply (D34). Install-time (the manifest): `INTERNET`,
`MODIFY_AUDIO_SETTINGS`, `WAKE_LOCK`, `FOREGROUND_SERVICE`,
`FOREGROUND_SERVICE_MICROPHONE`, `FOREGROUND_SERVICE_SPECIAL_USE`.
(`ACCESS_NETWORK_STATE` was declared and never used; it comes back
with the network-change callback of MOB-10, if that needs it.)

## 5. The crate split

Done in 1.1.6. `crates/frontend` holds the client's whole UI logic
(`AppState`, the event pump, the models, Settings, the stream viewer,
`fill_tr`), shared by every host. What only a desktop has — the tray,
global hotkeys, the updater, native dialogs, the system clipboard, the
single instance — is behind its `desktop` feature, with same-API
twins under `src/stubs/` for the phones; `cargo check -p frontend
--no-default-features` builds the phones' version. `crates/desktop` is
`main.rs` alone (ARCHITECTURE §7.1).

Where a phone needs the platform, the first draft's `Platform` trait
became `frontend::host::Hooks` (`host.rs`), which each phone
host installs at startup: pick a file, save a download, open a file
or a link, keep alive (the service), keep the screen on, copy text,
post and cancel notifications, play a chime, ask for the camera, say
whether the system wants less motion. Android's implementation
is `crates/android/src/host.rs` over `java.rs` (§10).

The draft's separate mobile `.slint` root (a `mobile` feature in `ui`)
was not needed: the one `main.slint` has a narrow layout and in-window
pages (§9).

## 6. Audio on Android

### 6.1 Backend

Two paths, chosen per session by the echo-cancellation plan
(AEC-SPEC E3):

- **The call path** — `audio/src/native/aaudio.rs` on `ndk::audio`,
  when echo cancellation is wanted (the loudspeaker or the earpiece
  under Automatic, or Always): both streams `Usage::VoiceCommunication`,
  capture with `InputPreset::VoiceCommunication`, **performance mode
  None** and an allocated audio session (D46: a low-latency stream
  without a session takes AAudio's MMAP path, which skips the
  platform's effects), 48 kHz mono `f32` asked for and read back.
  Capture and render feed the same rings as every backend
  (`native/pump.rs`).
- **The media path** — cpal's own AAudio host, as on the first builds,
  for headphones under Automatic and for Off.

The playout cushion follows the device's callback size (D24), seeded
from the render stream's `framesPerBurst` before the first callback
(D51). In the lobby nothing is open at all, and a muted microphone is
closed (D53).

### 6.2 Echo cancellation and the communication mode

On the call path `native/android.rs` (JNI) sets
`MODE_IN_COMMUNICATION`, waits until the call is routed to the chosen
device (D51), and creates an `AcousticEchoCanceler` on the capture
session, switches it on and reads it back: that, not the device's
claims, is what Settings → Audio and the log report (D46, AEC-SPEC
E9). Leaving restores `MODE_NORMAL`.

### 6.3 Routes and device changes

Done (D31): Settings → Audio → *Play sound on* lists the routes
(Automatic, Speaker, Phone earpiece, headsets by name); `audio::route`
decides, `native::android` applies it with `setCommunicationDevice`
(API 31+) or `setSpeakerphoneOn` plus `startBluetoothSco` (29–30). A
route change re-plans and reopens both streams on the worker thread;
a failed reopen is retried.

### 6.4 Processing chain

The desktop chain (`crates/audio/src/processor/`, Opus, the bitrate
ladder, RED/FEC, the jitter buffer) runs unchanged. Open: with the platform already
suppressing noise on the call path, RNNoise on top is double
processing and CPU; it stays on until a recording says otherwise
(AEC-SPEC D6 makes the same call on Windows).

### 6.5 Focus

**Not done** (MOB-9): no audio focus and no call-state handling, so a
cellular call plays over the room and the room hears silence. Planned:
`AUDIOFOCUS_GAIN_TRANSIENT` (usage `VoiceCommunication`) on join,
abandoned on leave; losing it mutes capture and the UI says "paused —
call"; regaining it resumes.

## 7. Networking on Android

The transport is the transport. `UdpIo` binds `[::]:0`/`0.0.0.0:0`,
marks EF through `socket2` (carriers strip it, harmless), probes
GSO/GRO and falls back. Nothing in `transport` is `cfg`'d for Android.
Servers listen on 51000 by default (docs/rules/diagnosis.md has why).

**Network change** (Wi-Fi ↔ cellular) changes the client's address:
QUIC migration covers small moves, and otherwise the existing
loss/timeout path reconnects with backoff. Not done (MOB-10): noticing
the change itself — rebinding on `Resume` when the default route
moved, or a `ConnectivityManager` callback. The keep-alive (5 s since
1.2.1, D68) holds NAT bindings on cellular; with the screen off it is
the server's PING every 20 s that does (D74).

## 8. Config, identity, logs

- `client::config::set_config_dir` points at
  `AndroidApp::internal_data_path()`: `settings.json` and the device
  identity key live there, app-private.
- `android:allowBackup="false"`: the device key is a credential and
  must not travel through cloud backup to another device (the server
  would see two devices with one key). Device-to-device transfer is
  not covered by it for apps targeting 31+; `dataExtractionRules` is
  MOB-7.
- `baucord.log` in the same folder (rolled at 5 MB) *and* logcat via
  `android_logger`; `adb logcat -s baucord` is the live view. Users
  reach the file through Settings → Debug: *Send log to server*, *Copy
  log*, the last 100 lines (D47, D58).
- Locale: `sys-locale` reads the system's on Android (seen on the
  first phone build).

## 9. The UI on Android

### 9.1 One root, a narrow layout

The same `main.slint` as the desktop. A phone (`Theme.touch`) shows one
thing at a time over a tab bar: the channel list with the call as a card,
or the pane (Channel view, Chat, Messages). A conversation slides over
the inbox. Settings (D22, D28), Admin (D71) and the stream viewer (D23)
are pages inside the one window, because Slint's Android backend has one
window per process (D16). Forms are sheets there (`FormDialog`).

### 9.2 Touch

`Theme.touch` turns on what a finger needs: drag-to-pan in every scroll
view (D27), targets of 44 px, controls that do not wait for a hover, long
press for a menu (`Pressable`, D64); and `State.touch-host` leaves out
push-to-talk, screen sharing and the Keyboard section (D32). The pages keep inside the safe area and above
the keyboard (`safe-area-insets`, `virtual-keyboard-*`; D35); Back
reaches the UI's handlers through the focus chain (D26, D29).

### 9.3 Rules

`docs/rules/interface.md`. Every `.slint` change is rendered at a
phone's width as well as 1000×640.

### 9.4 Parity table

| desktop | Android |
|---|---|
| rail, channel list, pane | a tab bar, and the list or the pane over it (D26) |
| chat, history paging, unread, images inline, context menu | the same; long press opens a row's menu (D64) |
| files, GIF picker, drag/paste | attachments of any kind through the system picker (images preview, the rest upload as cards), received files and saved pictures into Downloads, Open and links through the system (D30); no drag/paste |
| voice: join, mute, deafen, per-user volume, device pickers | the same; the output picker is the route control (D31); echo cancellation on the call path (D46); no push-to-talk (D32) |
| Settings, the admin panel (pages on the desktop too, D71) | the same pages: a section or tab list, then one section or tab, at a phone's width (D22, D28, D71) |
| slash commands | the same |
| share, viewers | **viewing**: the viewer as a full-window page, decoded by MediaCodec (D23); sharing the phone's screen is absent (the button is hidden on a touch host, D32) |
| camera | the phone's own, front or back, 640x480 upright (`video::camera2`, DECISIONS V7) |
| tray, keybinds, updater, single instance | absent; the foreground notification is the tray (D34) |

## 10. The JNI surface and the Java that remains

### 10.1 Java (all of it)

`android/app/src/main/java/dev/baucord/`, compiled by Gradle with the
app; no Kotlin (D13). Their methods are called only from native code,
so release builds keep R8 off.

- `BaucordActivity` — the `NativeActivity` subclass (D30): permissions
  (D33), the file picker and its result (`nativeFilePicked`,
  registered from Rust), Downloads through MediaStore, opening files
  and links, the voice service, keeping the screen on (D45), the
  clipboard (D58), notifications through `Notices`, and the
  conversation a notification's tap opens.
- `VoiceService` — the foreground service (D34, D63): its type from
  the room, the notification, the wake lock in a room.
- `Notices` — every notification's look, the message and
  voice-activity notifications, and the ringer / Do Not Disturb check
  before a chime (D52).

`AndroidManifest.xml`: the permissions in §4.4; the activity
`dev.baucord.BaucordActivity` with `android.app.lib_name =
baucord_android`, `launchMode="singleTask"`, `windowSoftInputMode=
"adjustResize"`, the `configChanges` list (§4.1),
`enableOnBackInvokedCallback="false"` (D29), the launcher intent
filter; the service `dev.baucord.VoiceService` with
`foregroundServiceType="microphone|specialUse"` and the special-use
explanation Play reviews (D63), `exported="false"`;
`allowBackup="false"`. Scripts start the app the way the launcher
does — resolve the LAUNCHER Activity, then start it by name — never by
a hard-coded class (D37).

`app/build.gradle.kts`: `compileSdk 36`, `minSdk 29`, `targetSdk 36`,
`ndk.abiFilters` `arm64-v8a` (+ `x86_64` in debug), the Exec task that
runs `cargo ndk` before `preBuild`, the launcher icon (D36), the
version from the crates (D39), the native symbol table in release
bundles (D62).

### 10.2 Rust → Java calls

`crates/android/src/java.rs`, through the `jni` crate on the Activity
`java::init` holds (D33), not on `ndk-context`'s Application:
permissions, the voice service, the screen-on flag, the clipboard, the
file picker, Downloads, opening files and links, notifications and the
chime check, the camera's permission. The audio crate makes its own calls from
`audio/src/native/android.rs` (`AudioManager`'s mode, routes and
devices, `AcousticEchoCanceler`) on `ndk-context`'s object, which is
enough for those. Everything else the app does is Rust.

## 11. Build and sideload

android/README.md: `android/run.ps1` is the everyday loop, Gradle runs
`cargo ndk` (`-p android`), and the release comes from CI.

**Signing.** One keystore, made once and kept out of the repository. An
update installs over the last APK only if the signature matches, so the
key is permanent. It is also the key Play signs with and the upload key
(PLAY-STORE.md §4). CI signs the APK and the bundle after the build
(D62).

**Versions.** `versionName` is the crates' version (D39). `versionCode`
is minutes since 1970, given by the release train (DECISIONS V11).

**16 KB pages.** `llvm-readelf -l libbaucord_android.so` must show `LOAD`
alignment `0x4000`. NDK r28+ does this by default, and the release checks
it.

## 12. Milestones

All done. The table is in `docs/history/decisions-android.md`; what
they left open is in PRODUCTION-PLAN.md.

## 13. Open risks

- **A maker's battery manager ends the process in voice** despite the
  service. The service holds on the phones tested. If a report comes,
  say how to set the app's battery use to unrestricted.
- **Echo cancellation differs by maker.** The canceller is read back on
  its own session (D46) and was confirmed on a Galaxy S24 FE.
- **GSO on a phone's kernel.** `quinn-udp` probes for it. If one
  misbehaves, cap `max_gso_segments` at 1 on Android.

## 14. Decisions

`docs/DECISIONS.md` has one row per decision (`ANDROID D10` to `D76`)
with its status. The reasoning, as it was written on the day, is in
`docs/history/decisions-android.md`.
