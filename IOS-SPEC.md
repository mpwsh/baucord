# baucord — iOS technical spec

> The iPhone client as it is. The decisions behind it (D1 on) are rows in
> `docs/DECISIONS.md`, `IOS D1` to `D68`. Where it stands is START-HERE
> §5; what is left, MOB-9, 10 and 19 of `PRODUCTION-PLAN.md`.

`ANDROID-SPEC.md` is this spec's older sibling: almost everything the
Android port learned — the `frontend` split, the single-window host,
the narrow layout, the Settings and stream pages, touch scrolling, the
keyboard insets, the echo-cancellation contract — applies here
unchanged, and this document only says where iOS differs.

## 0. Purpose and scope

An iPhone client for the baucord server, running the **same Rust
engine** and the **same Slint UI** as the desktop and Android: voice
with Apple's echo cancellation, chat and direct messages, attachments
through the system pickers, viewing screen shares, cameras both ways,
Settings and Admin, notifications while connected. There is no Swift or
Objective-C in the app at all (D2).

Not on iOS, by choice or not yet: sharing the phone's screen (a
ReplayKit broadcast extension), push notifications (APNs needs server
work, PRODUCTION-PLAN PRD-1), CallKit, iPad layouts,
keybinds and push-to-talk, an updater (TestFlight or the App Store
would update the app), iOS before 17, Intel Macs' simulator.

## 1. Decisions of the first draft

| # | decision | why |
|---|---|---|
| D1 | UI in Slint through its **winit backend with the Skia renderer** — Slint's iOS support; Skia draws through wgpu 30's Metal backend (Slint 1.18's default surface order: wgpu, then the CPU) | one UI codebase; the `frontend` glue shared with desktop and Android |
| D2 | **No Swift, no Objective-C.** Platform APIs are called from Rust through the `objc2` framework crates (`objc2-ui-kit`, `objc2-avf-audio`, `objc2-foundation`, …); the Xcode project is generated (XcodeGen) and has one build phase that runs cargo | Android needed Java because `NativeActivity` cannot receive an activity result and its methods cannot be reached from native code; on iOS `objc2`'s `define_class!` declares Objective-C classes — picker delegates, observers — in Rust, so nothing forces a second language. The `objc2` 0.6 / 0.3 family is already in the tree through cpal and Slint's iOS backend |
| D3 | v1 = voice + chat + viewing shares | Android's v1 as it stood on 2026-10-06 (viewing landed there early, D23) |
| D4 | **iOS 17.0** minimum | the voice-processing ducking control (§6.3) and `AVAudioApplication` are 17+; iOS 17 runs on every iPhone from the XS; iOS 27 (released 2026-09-14) needs an A13 |
| D5 | **iPhone only, arm64 only** — devices and the simulator on Apple silicon | every iPhone on iOS 17 is arm64; iPad later (it runs the app in its iPhone frame meanwhile); no `x86_64-apple-ios` build |
| D6 | **Slint 1.18.1 for the whole workspace** (D14); 1.19.1 since 2.0 | built with the iOS 27 SDK (Xcode 27), an app that has not adopted the UIScene life cycle does not launch (TN3187); Slint 1.18 provides the scene delegate (`SlintWindowSceneDelegate`); 1.18.1 fixes iOS apps rendering in software instead of Metal, an intermittent black screen at start, and the 60 Hz cap |
| D7 | The iOS host selects **winit + Skia** itself; the frontend's own choice (Skia on the CPU) is compiled out on iOS | that choice keeps Windows Game Mode from classing baucord as a game; on a phone it would cost battery and ProMotion's 120 Hz |
| D8 | Echo cancellation = Apple's **Voice-Processing I/O unit (VPIO)**, a native backend `audio/src/native/vpio.rs` on `coreaudio-rs`, written for iOS (D47) and reusable on macOS | AEC-SPEC.md D1 (platform AEC first); VPIO is also that spec's planned macOS route (§9, E8) — one backend serves both |
| D9 | Stream viewing = **VideoToolbox** (`VTDecompressionSession`) as a fourth `VideoDecoder` (D30) | hardware H.264 with no FFmpeg for iOS (`video` swaps in `codec_stub.rs` there), the way MediaCodec did it on Android (D23 there) |
| D10 | Distribution: **development installs from Xcode** (a free Apple ID works: 7-day profiles, 3 apps per device); **Ad Hoc** builds from CI for the paid program's registered phones (D37); **TestFlight** to give it to anyone else — from CI since D67 | iOS has no APK equivalent; TestFlight is the closest thing to "send people a build" |
| D11 | The app icon is the repo's **`assets/icons/icon.png`**, rendered at build time into one 1024 px asset (`sips`; since D67 drawn onto #1A1D21 with no alpha channel) | Android's D36 for iOS: one picture for every platform |
| D12 | Bundle id **`dev.baucord`** (overridable per machine in `Config/Local.xcconfig`), display name "baucord" | the Android `applicationId`; bundle ids are global across Apple accounts, so a developer whose id is taken sets their own |
| D13 | **Staying connected:** the `audio` background mode keeps the process running while audio runs (Android's foreground service, D34 there). Since D51 a connected app always has some: the VPIO unit in a room, a plain output in the lobby. A disconnected app is suspended with the screen | iOS has no sanctioned way to keep a chat socket alive in the background; push notifications are the real answer (PRD-1) |

Open: CallKit, later; whether RNNoise stays on under VPIO, which
suppresses noise itself — the same question as ANDROID-SPEC §6.4, the
same answer (on).

## 2. Where things live

```
baucord/
  crates/
    ios/                      bin crate (`baucord`): main.rs, paths.rs, logging.rs,
                              session.rs, lifecycle.rs, host.rs, notices.rs,
                              insets.rs, render.rs, hello.rs  (§5.1)
    audio/src/native/         vpio.rs, avsession.rs, pump.rs: the call path (§6)
    video/src/                videotoolbox.rs, stream decoding (D30); avcapture.rs
                              and videotoolbox_encoder.rs, the phone's camera
  ios/                        the Xcode project (no Rust, no Swift)
    project.yml               XcodeGen: target, Info.plist keys, build phases
    Config/Base.xcconfig      shared settings; includes Version.xcconfig and Local.xcconfig
    Config/Local.xcconfig.example   your signing team / bundle id (copy it)
    scripts/build_with_cargo.sh     the cargo build phase
    scripts/render_icon.sh          ../assets/icons/icon-master.png → AppIcon, opaque
    scripts/flatten_icon.swift      what draws it onto #1A1D21 (D67)
    Resources/Assets.xcassets       the icon (rendered) and the launch colour
    Resources/PrivacyInfo.xcprivacy the privacy manifest (D67)
    run.sh                    generate, build, install, launch, stream the log
    README.md                 setup on the Mac, the phone, CI builds, logs
  .github/workflows/ios-release.yml   an Ad Hoc .ipa and/or a TestFlight upload, called by release-train.yml (D37, D67)
```

`crates/ios` is a normal workspace member, so the rules in `docs/rules/`
apply to it unchanged. The Xcode project sits beside `crates/`
like `android/` does; `xcodegen generate` writes `baucord.xcodeproj` and
`Generated/Info.plist` from `project.yml`, and neither is committed.

### 2.1 Workspace

- **Always build with `-p ios`**, as Android's `-p android`: its
  `frontend` dependency has `default-features = false`, and a
  workspace-wide build would unify the desktop's features back in.
- The workspace `slint` entry (`backend-winit`, `renderer-skia`,
  `renderer-software`, `compat-1-2`) is exactly Slint's iOS support;
  nothing is added for iOS. `cargo tree -p ios --target
  aarch64-apple-ios` shows no desktop crate — no FFmpeg, xcap, rfd,
  arboard, global-hotkey or interprocess. The C builds are libopus
  (cmake), ring's assembly, and Skia's prebuilt.

### 2.2 A binary, not a library

Android loads a `cdylib`; an iOS app is an executable. Slint's iOS
support runs an ordinary `fn main`: winit calls `UIApplicationMain`
from inside the event loop and never returns. cargo builds
`baucord` for `aarch64-apple-ios` (or `-sim`), and the build phase
copies it to where Xcode expects the bundle's executable (§11). No
naming trap like `libandroid.so`; the binary is `[[bin]] name =
"baucord"`.

## 3. Toolchain: what to install, from where

ios/README.md §1 is the list: Xcode 16 or later with its own iOS platform
(26 or later for TestFlight), XcodeGen, CMake, and the iOS targets of the
pinned toolchain. Skia comes prebuilt.

## 4. Runtime architecture on iOS

### 4.1 Process, scene, background

- UIKit starts `baucord`'s `main` (`crates/ios/src/main.rs`): the log,
  the panic hook, the app's folders, the audio session category, the
  lifecycle observers, the host's hooks, the renderer, then
  `frontend::app::run()` — the same function the desktop and Android
  hosts call. Inside it Slint starts winit, winit calls
  `UIApplicationMain`, and the call never returns. **Nothing may wait
  for "after the loop"**: the desktop's `shutdown()` never runs; the
  host saves on the way into the background instead (§4.3), and there
  is no Quit (D29).
- One process, one scene, one window: the Info.plist's scene manifest
  names `SlintWindowSceneDelegate` (the UIScene life cycle, required
  to launch when built with the iOS 27 SDK) and does not support
  multiple scenes. The frontend treats iOS as a **single-window touch
  host** exactly like Android (`SINGLE_WINDOW_HOST`), so the Settings
  page, the stream page, the narrow layout, touch scrolling and the
  keyboard insets all apply as they are.
- **Connected**, the `audio` background mode keeps the process running
  with the screen locked or another app in front, because audio is
  always running: the VPIO unit in a room, a plain output in the lobby
  (D51). The network thread and the voice worker carry on; what only
  feeds the screen stops (D42). iOS shows its own microphone
  indicator, which should appear only in a room and unmuted (D51,
  still to confirm on a phone).
- **Disconnected**, iOS suspends the app a few seconds after it leaves
  the screen, like any app. Not done (MOB-10): a background task
  (`beginBackgroundTask`) so a reconnect in flight finishes.

### 4.2 Threads

Same as desktop and Android: Slint on the main thread (UIKit's), the
network thread, the voice worker, the screen thread while a stream is
watched, plus CoreAudio's own real-time I/O thread for the audio
callbacks — already time-constraint scheduled, so not promoted (D16).
The network thread sleeps until a datagram, a command or the
transport's next deadline (D41, D57).

UIKit is main-thread only. Hooks are called from Slint callbacks (the
main thread); anything a worker needs from UIKit goes through
`slint::invoke_from_event_loop`. `objc2`'s `MainThreadMarker` makes the
rule a type error rather than a crash.

### 4.3 Lifecycle events

winit receives UIKit's transitions but Slint does not pass them to the
application, so `crates/ios/src/lifecycle.rs` observes the
notifications itself, on the main queue (D18):

- **Scene did enter background** — `frontend::app::persist_for_background()`
  (settings, D19), `set_host_visible(false)` (D42) and a log flush.
- **Scene will enter foreground** — `set_host_visible(true)`.
- **Application memory warning** — logged.
- **Application will terminate** — persist, flush (only delivered to a
  running app, not a suspended one).
- Audio session interruptions and media-services resets are
  `avsession.rs`'s (§6.5).

Not done: on returning to the foreground, rebinding the socket if the
network changed (MOB-10) and re-checking the microphone permission;
dropping the image caches on a memory warning (PRODUCTION-PLAN
MOB-19).

### 4.4 Permissions

Every permission is an Info.plist string the system shows in its own
prompt.

- **Microphone** (`NSMicrophoneUsageDescription`): the system asks the
  first time a stream opens the microphone — the first voice join,
  since the lobby opens none (D51) — and the engine retries a pending
  input meanwhile.
- **Camera** (`NSCameraUsageDescription`): asked for the first time the
  camera button is pressed (`Hooks::ask_camera`).
- **Local network** (`NSLocalNetworkUsageDescription`): iOS asks the
  first time the app sends to an address on the local network (a
  server on 192.168.x.x). Refused, those servers are silently
  unreachable.
- **Notifications**: asked on the first connect of a launch (D50).
- **Photos**: none for picking (`PHPickerViewController` runs out of
  process).
- No location, contacts or tracking.

The strings are in the three languages (`Resources/*.lproj`). Not done
(MOB-19): asking for the microphone explicitly at the
first join (`AVAudioApplication requestRecordPermission`) with a toast
that links to the app's page in Settings on a refusal; a connect error
that names a refused local-network permission.

## 5. The crates

No new split: `frontend` without its `desktop` feature (the `stubs/`
modules, the `host::Hooks` seam), `ui` with the same root as every
host, `client`, `audio`, `video`, `transport` unchanged in shape.

### 5.1 `crates/ios`

- `main.rs` — the entry above; off iOS it prints where it belongs and
  exits, so a host `cargo check -p ios` validates the manifest.
- `paths.rs` — `NSFileManager`'s Application Support (`baucord/`:
  settings, identity) and Documents (the log, saved files); the config
  folder is excluded from backups (§8).
- `logging.rs` — Android's tee with stderr in place of logcat: stderr
  is what Xcode's console, `simctl launch --console-pty` and
  `devicectl … --console` show; `baucord.log` in Documents, rolled at
  5 MB; winit's iOS noise filtered (D32).
- `session.rs` — the audio session's category at startup (§6.1).
- `lifecycle.rs` — the observers of §4.3.
- `host.rs` — the `Hooks` (D31): the Photos and Files pickers behind an
  action sheet, saving into `Documents/Downloads`, Quick Look, links,
  the screen kept on (D45), the pasteboard (D53).
- `notices.rs` — local notifications and the chime route through the
  system (D50).
- `insets.rs` — the safe-area probe: a resize for Slint after every
  change (D34), and `UIKit`'s own numbers as a floor (D39, D46).
- `render.rs` — the renderer: Skia on the GPU unless a diagnostic
  launch names another (D40).
- `hello.rs` (feature `hello`) — the smoke test: a page in the theme's
  colours, inside the safe area, with a tap counter.

### 5.2 Outside `crates/ios`

- `frontend`: `SINGLE_WINDOW_HOST` includes iOS and `HOST_CAN_QUIT`
  is false there (D29); `select_renderer()` and the saved window size
  are compiled out on iOS (D7); `persist_for_background()` (D19).
- `audio/src/platform.rs`: the CoreAudio callback thread is left alone
  on iOS, as on macOS (D16).
- `transport/src/udp.rs`: the IPv6 DSCP mark is skipped on iOS (D17;
  §7 has the iOS way).

## 6. Audio on iOS

### 6.1 The session's category

cpal's iOS host never touches the audio session, and the default
category (`SoloAmbient`) has no microphone, so `session.rs` sets
**`PlayAndRecord`** at startup with `DefaultToSpeaker` (otherwise
`PlayAndRecord` plays to the earpiece and the app seems silent),
`AllowBluetoothHFP`, `AllowBluetoothA2DP` and — out of a call —
`MixWithOthers` (D64).

### 6.2 The session in voice

`avsession.rs`: the mode is `voiceChat` on the call path and `default`
off it, set by the engine's plan with both streams closed (D47);
48 kHz and 10 ms are asked for and the hardware decides (the workers
resample, and `output::Cushion` sizes the queue from the callback).
If the mode change put the call on the earpiece, the speaker override
brings back the loudspeaker. The volume buttons control the call
volume in this mode.

The session is active from connect, not from a room's join: the
lobby's plain output keeps a background app alive (D51). Out of a call
it is mixed with other apps (`MixWithOthers`), so music or a podcast
plays on beside it; a room's `voiceChat` mode drops the option and
interrupts them as a call does, and leaving the room deactivates the
session with `NotifyOthersOnDeactivation` (`avsession::end_call`) so a
paused podcast may resume, before the lobby's output activates it
again, mixed. Out of a room the output asks for 4096-frame buffers and
the session's preferred IO buffer goes back to 0.1 s
(`prefer_quiet_io`) (D64). MOB-19's "activate on joining" cannot hold
with D51's lobby output.

### 6.3 Echo cancellation: the VPIO backend

Done (D47, AEC-SPEC E10): `audio/src/native/vpio.rs`, one
`kAudioUnitSubType_VoiceProcessingIO` unit for both directions — the
processed microphone on bus 1, the loudspeaker (the canceller's
reference) on bus 0, 48 kHz mono `f32` both ways — opened by the plan
before either side starts, so both sides attach to it or both take
plain streams. Bypass is read back after `initialize` as the verdict;
other audio's ducking is set to its minimum. Muted, the microphone is
muted on the unit itself (D51). A watched stream is mixed into the
unit's output, so it is cancelled like the voice (D52). Not wanted
(headphones under Automatic, or Off): cpal's `RemoteIO`, Android's
split between the call path and the media path. `aec::ios_output_kind`
classifies the route for Automatic.

macOS can reuse the file with the device chosen through
`kAudioOutputUnitProperty_CurrentDevice` — AEC-SPEC §9's macOS item
(PRD-5).

### 6.4 Routes

Not done (MOB-19): iOS has no route control yet — Settings → Audio
lists cpal's devices, and the system decides. The plan: map
`AVAudioSessionPort`s onto `audio::route`'s kinds (Android's D31) and
reuse its decision function and picker unchanged:

| `AVAudioSessionPort` | `route::kinds` |
|---|---|
| BuiltInSpeaker | `BUILTIN_SPEAKER` |
| BuiltInReceiver | `BUILTIN_EARPIECE` |
| Headphones (+ HeadsetMic input) | `WIRED_HEADPHONES` (`WIRED_HEADSET`) |
| BluetoothHFP | `BLUETOOTH_SCO` |
| BluetoothA2DP | `BLUETOOTH_A2DP` |
| BluetoothLE | `BLE_HEADSET` |
| USBAudio | `USB_HEADSET` |
| CarAudio, AirPlay, HDMI | treated as speakers |

Applying a choice: the loudspeaker → `overrideOutputAudioPort(.speaker)`;
the earpiece → no override, built-in microphone preferred; a headset →
`setPreferredInput` with its input port (iOS moves the output with it
for wired and HFP headsets). An A2DP-only output cannot be chosen by an
app — the system's route picker (`AVRoutePickerView`) is the iOS way.
`AVAudioSessionRouteChangeNotification` re-plans, as Android's route
callback does.

### 6.5 Interruptions and resets

`AVAudioSessionInterruptionNotification` *ended* and
`AVAudioSessionMediaServicesWereResetNotification` mark both sides
failed, and the engine's `service()` reopens them (D47; the lobby's
plain output has the same watch, D51). Not done (MOB-9): the "paused —
call" line while interrupted, and recovering when iOS never posts
*ended*.

### 6.6 Processing chain

Unchanged (`crates/audio/src/processor/`, Opus, the ladder, RED/FEC, the
jitter buffer). RNNoise under VPIO: the open question of §1.

## 7. Networking on iOS

- The transport is the transport: quinn over std UDP sockets; GSO is
  not offered on iOS and `quinn-udp`'s probe handles that.
- **Wakes**: the network thread sleeps until a datagram, a command or
  the transport's next deadline (D41, D57, D64) — about one in a quiet
  second (the 2 s link-stats sample and the keep-alives), and the
  socket watcher two per arriving datagram, with a 30 s backstop.
- **App Transport Security** governs `URLSession` only. The QUIC
  transport and `ureq` (rustls) — the link-image previews in
  `frontend/src/media.rs` — open their own sockets and are not
  subject to it.
- Port 51000 by default, as everywhere.

Not done:

- **DSCP** (MOB-19): IPv4 is marked as everywhere; IPv6 is unmarked
  (D17). The iOS way is one `setsockopt(SOL_SOCKET,
  SO_NET_SERVICE_TYPE, NET_SERVICE_TYPE_VO)`, which also puts the
  traffic in Wi-Fi's voice access category, for both families. Both
  constants are public in xnu's `sys/socket.h` (0x1116 and 4) but
  absent from the `libc` crate, so `transport` would declare them.
- **Network change** (MOB-10): the existing loss/timeout reconnect
  only; a check on return to the foreground (rebind if the local
  address moved), and later `NWPathMonitor` (a C API; no objc2 crate
  covers it).
- **IPv6-only networks (NAT64)** (CLI-10): App Review tests on them.
  An invite with an IPv4 literal is parsed by std without
  `getaddrinfo`, so it never gets the synthesized IPv6 address and
  fails there. The fix resolves literals through `getaddrinfo` on iOS.

## 8. Config, identity, logs

- **Application Support/baucord** (`paths.rs`): `settings.json` and the
  device identity key, set with `client::config::set_config_dir`.
  Excluded from iCloud and computer backups
  (`NSURLIsExcludedFromBackupKey`): a restore onto a second iPhone
  would give the server two devices with one key — Android's
  `allowBackup="false"`. The Keychain with a `ThisDeviceOnly`
  accessibility is the more iOS-native home for the key; later, with a
  migration (MOB-13).
- **Documents**: `baucord.log` (+ `.1`), and the files users save
  (`Downloads/`). `UIFileSharingEnabled` +
  `LSSupportsOpeningDocumentsInPlace` make it the app's folder in the
  Files app ("On My iPhone › baucord"), so a user can send the log
  without a Mac; Settings → Debug sends or copies it too (D48, D53).
- stderr: Xcode's console, `ios/run.sh`'s stream.
- Locale: `sys-locale` reads the preferred languages through
  CoreFoundation.

## 9. The UI on iOS

- **The same `.slint` as Android**, with everything §4.1 lists. Slint's
  iOS backend fills `safe-area-insets` (the notch, the home indicator)
  and `virtual-keyboard-position/size`, so the page rectangle works as
  is; `insets.rs` keeps the safe area fresh after a rotation (D34) and
  floors it with UIKit's own numbers (D39, D46).
- **No Back key.** Every page has its on-screen way back: the header's
  arrow, the stream page's *Stop watching*, a dialog's Cancel, a press
  outside a menu. The edge-swipe back gesture is
  not something Slint gets from UIKit; a left-edge drag in `.slint` is
  a later nicety.
- **Text input is basic.** winit 0.30's iOS view implements
  `UIKeyInput` only: typing, emoji, accents from a long press, Return
  and backspace work; autocorrect replacements, marked text (Chinese
  and Japanese input methods), the space-bar cursor drag and the
  system's selection handles do not (Slint draws its own selection).
  Spanish and Portuguese typing works this way. If autocorrect matters
  to users, the fix is `UITextInput` upstream in winit, or a native
  text view over the composer.
- **Look**: dark system UI (`UIUserInterfaceStyle Dark`: dark keyboard
  and sheets), light status-bar text, the launch screen in the app's
  background colour (no white flash), 120 Hz on ProMotion iPhones
  (`CADisableMinimumFrameDurationOnPhone`). Text is in the embedded Open
  Sans; emoji are Apple's, which Skia renders.
- Rotation: portrait and both landscapes, with the phone layout in each
  (`Theme.touch`).

### 9.1 Parity table

| desktop | iOS |
|---|---|
| rail, channel list, pane, chat, context menu | as Android: a tab bar with the list or the pane over it, long press for a menu (D56) |
| files, GIF picker, drag/paste | attachments through the photo and document pickers, saving into the app's Documents (visible in Files), Quick Look to open (D31); paste of text through Slint's clipboard |
| voice: join, mute, deafen, per-user volume, device pickers | the same; echo cancellation through VPIO (D47); no route control yet (§6.4); no push-to-talk |
| Settings, the admin panel (pages on the desktop too) | the same pages, as Android (ANDROID-SPEC.md D71) |
| slash commands | the same |
| share, viewers | viewing through VideoToolbox (D30), zoom and rotate (D44, D49); sharing the screen absent (the button hidden on a touch host) |
| camera | the phone's own, front or back, 640x480 upright (`video::avcapture`, DECISIONS V7) |
| tray, keybinds, updater, single instance | absent; no Quit (D29) |

## 10. The platform surface (Rust → Objective-C, through objc2)

Android's JNI table, for iOS. Everything is called on the main thread.

| call | for | state |
|---|---|---|
| `AVAudioSession` category | §6.1 | done |
| `AVAudioSession` mode, preferred rate and buffer, speaker override, interruption and reset notifications | §6.2, §6.5 | done (D47) |
| VPIO through `coreaudio-rs` | §6.3 | done (D47) |
| `NSFileManager`, `NSURL` resource values | §8 | done |
| `NSNotificationCenter` (scene, application) | §4.3 | done |
| `UIApplication openURL:options:completionHandler:` | `Hooks::open_url` | done (D31) |
| `PHPickerViewController` (photos), `UIDocumentPickerViewController` (any file, `asCopy`) behind a `UIAlertController` action sheet; their delegates declared in Rust (`define_class!`) | `Hooks::pick_file` → the same `attach_path` as the desktop dialog | done (D31, D36) |
| `Documents/Downloads` | `Hooks::save_download`, a file card's Save | done (D31) |
| Quick Look through `UIDocumentInteractionController` (share sheet for what it cannot preview) | `Hooks::open_target` | done (D31) |
| `UIPasteboard` | Slint's clipboard, `Hooks::copy_text` | done (D53) |
| `UIApplication.idleTimerDisabled` | `Hooks::keep_screen_on` | done (D45) |
| `UNUserNotificationCenter` | DMs and "joined" off screen, the chime on screen | done (D50) |
| `VTDecompressionSession`, `CMVideoFormatDescriptionCreateFromH264ParameterSets` (`objc2-video-toolbox`, `objc2-core-media`, `objc2-core-video`): Annex-B → length-prefixed samples (`video::annexb`), output as BGRA, `yuv::bgra_to_rgba` | stream viewing (D9) | done (D30) |
| `AVAudioSession` activation, route, preferred input; `AVAudioApplication` record permission | §6.2, §6.4, §4.4 | MOB-19 |
| `AVCaptureSession`, `VTCompressionSession` | the phone's camera | done, not seen on a phone |
| `beginBackgroundTask` / `endBackgroundTask` | finish a reconnect in the background | MOB-10 |
| `setsockopt SO_NET_SERVICE_TYPE` | §7 | MOB-19 |

Everything else the app does is Rust.

## 11. Build, sign, install, distribute

```sh
ios/run.sh                # the client, simulator (a booted iPhone, else the newest iOS)
ios/run.sh --os 18.1      # an iPhone simulator on that iOS (D24)
ios/run.sh --device       # the client on the iPhone (D38 settles the team)
ios/run.sh --hello        # the smoke test
ios/run.sh --release | --sim "iPhone 16" (name or UDID) | --no-build | --no-log | --open
ios/run.sh --renderer skia-software | software   # a diagnostic launch (D40)
```

`run.sh` regenerates the project (XcodeGen), builds with `xcodebuild`
(on a device with `-allowProvisioningUpdates
-allowProvisioningDeviceRegistration`, so Xcode makes the development
profile itself and registers a phone the team has not seen), installs
and launches with `xcrun simctl` or `xcrun devicectl` (the first paired
*iPhone*: iPads report the platform "iOS" too), and streams stderr
until Ctrl+C. It is written for macOS's bash 3.2 (D22, D27). `--open`
opens Xcode instead, where ⌘R and the debugger work.

The project (`ios/project.yml`): an application target whose only
source is the asset catalog; one pre-build phase renders the icon
(D11); one post-compile phase, `scripts/build_with_cargo.sh` (adapted
from Slint's script), maps `PLATFORM_NAME` to the Rust triple, refuses
anything but arm64, checks cargo, cmake and the installed targets with
Xcode-readable `error:` lines, runs `cargo build -p ios --bin baucord
--target …` into `target/xcode/` (apart from a terminal's builds,
whose environment differs), copies the binary into the bundle, makes a
dSYM where the configuration asks for one (Release) and signs device
builds. Both phases call their scripts through `bash`, so a checkout
that lost the executable bit (a commit from Windows) still builds.
`BAUCORD_CARGO_FEATURES=hello` (a build setting, which `run.sh` always
passes) builds the smoke test.

**The version** is the crates' (D25): `run.sh` writes
`Config/Version.xcconfig` on every run — `MARKETING_VERSION` from the
root `Cargo.toml`, `CURRENT_PROJECT_VERSION` = the commit count for a
local build — and `Base.xcconfig` includes it; CI's builds are numbered
by the release train, in minutes since 1970 (DECISIONS V11); the cargo phase stops the build when the bundle's version
and the crate's disagree.

The Info.plist (from `project.yml`): the version and build number
from `MARKETING_VERSION` / `CURRENT_PROJECT_VERSION` (XcodeGen would
otherwise write "1.0" and "1"), the scene manifest, the launch colour,
the orientations, dark style and light status bar, 120 Hz, the `audio`
background mode, the microphone, camera and local-network strings, the
Documents folder in Files. Beside it, `Resources/PrivacyInfo.xcprivacy`,
the privacy manifest (D67): file timestamps (C617.1) and system boot
time (35F9.1), no tracking, no collected data types.

**Signing.** Automatic. `Config/Base.xcconfig` includes the uncommitted
`Config/Local.xcconfig`, which sets `DEVELOPMENT_TEAM` (and
`BAUCORD_BUNDLE_ID` when `dev.baucord` is taken). A free Apple ID's
profiles last 7 days and allow 3 apps per device; the first launch
asks the user to trust the developer on the phone. The Developer
Program ($99/year) gives one-year profiles, Ad Hoc builds and
TestFlight.

**CI**: `.github/workflows/ios-release.yml` (D37, D67), which the release
train calls, builds a signed Ad Hoc `.ipa` when
the paid program's certificate and an Ad Hoc profile are in the
repository's secrets; an upload to TestFlight when an App Store profile
and an App Store Connect API key are there too (on a manual run of the
train, only with its *stores* box ticked); an unsigned build (an artifact, not
installable) when neither is. Development builds stay local
(`run.sh`).

**TestFlight** (D67): the archive re-exported with `method =
app-store-connect` and `destination = upload` and the API key — Slint's
own flow for its viewer. What App Store Connect checks first is
handled: the icon has no alpha channel (`render_icon.sh`), the privacy
manifest declares the "required reason" APIs, and CI compares it with
the binary's imports before uploading, and the Info.plist answers the
encryption question (`ITSAppUsesNonExemptEncryption` = NO, D68). A local
build's number is its commit count: do not upload one (ios/README §3c).

## 12. Milestones

All done. The table is in `docs/history/decisions-ios.md`; what they
left open is in PRODUCTION-PLAN.md.

## 13. Open risks

- **Text input is `UIKeyInput` only**: no autocorrect. The way out is
  `UITextInput` in winit, or a native text view over the composer.
- **The voice-processing unit** is quieter on the loudspeaker and
  ducks other sound. No phone log has confirmed D47 yet.
- **IPv6-only networks**: a server is an IP literal (CLI-10).
- **Half-drawn glyphs now and then**: `run.sh --renderer` says where
  they come from (D40).

## 14. Decisions

`docs/DECISIONS.md` has one row per decision (`IOS D14` to `D68`) with
its status. The reasoning, as it was written on the day, is in
`docs/history/decisions-ios.md`.
