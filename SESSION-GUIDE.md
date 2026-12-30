# baucord — session guide

The working manual. **Read `START-HERE.md` first**: it says how a
session runs and which document covers what. This file is how the
sandbox is set up and what it can check (§1), where things are in the
code (§2) and how the site's screenshots are made (§6). The rules are in
`docs/rules/`, one file per area. What is *left* is
`PRODUCTION-PLAN.md`.

## 1. Setting up the assistant's sandbox

What a sandbox can reach differs from one to the next. Usually crates.io,
the Ubuntu archive, GitHub and raw.githubusercontent.com are there, and
dl.google.com and Maven Central are not, so there is no Android SDK, NDK
or AGP. Check with `which cargo`, `rustc --version` and `df -h /` first.

- **Unpack the upload** (the repo tarball START-HERE §2 describes) into
  `/home/claude/work`; if it has a top folder, move its contents up.
  Delete macOS litter: `find . -name '._*' -delete; find . -name
  .DS_Store -delete`. Right after, `touch` a marker file outside the
  tree: every file newer than it is a change to hand back.
- **The toolchain:** the repo pins Rust 1.100.1 (`rust-toolchain.toml`).
  If rustup cannot fetch it, run cargo with `RUSTUP_TOOLCHAIN=stable` and
  leave the file as it is. `CARGO_INCREMENTAL=0` keeps `target/` small.
- **Two worktrees, two target directories** (docs/rules/build.md).
- **Disk is the scarce thing**: `target/` reaches 15+ GB and a few GB are
  free. Before a big build: `df -h /`; free space by deleting
  `target/debug/incremental`, scratch targets and old renders.
- **System libraries** for `client`, `frontend`, `desktop` and the
  media crates on the host (`apt-get` reaches the Ubuntu archive; the
  Docker repo 403s, ignore it): `apt-get update && apt-get install -y
  libasound2-dev libavcodec-dev libavformat-dev libavutil-dev
  libswscale-dev clang libclang-dev libwayland-dev libxcb1-dev libxcb-randr0-dev
  libxcb-shm0-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev
  libspa-0.2-dev libegl-dev libgbm-dev libxkbcommon-dev libfontconfig-dev
  libxi-dev libx11-xcb-dev libxcursor-dev libssl-dev libudev-dev`
  (Ubuntu's FFmpeg 6.1 builds `ffmpeg-next` 8). If the upload lacks
  `assets/`, put a placeholder `assets/icons/icon.png` and short
  `assets/sounds/{join,leave}.wav` in place (`audio` embeds the sounds,
  `ui` the icons) and never hand those back.
- **Any dependency's real API** is a download away:
  `https://static.crates.io/crates/<name>/<name>-<version>.crate`
  (`crates.io/api/v1/crates/<name>` lists versions; send a
  `User-Agent`). Read the source before writing against it — done for
  `interprocess`, `quinn-proto`, `quinn-udp`, `jni`, the `objc2`
  framework crates.

### What can be checked here, per platform

**Lint with the pinned toolchain** (every workflow reads it, CI's clippy
included): another version allows and denies other things. Where it
cannot be installed, say so in the hand-over. Formatting is the other
pin: `cargo +nightly-2026-10-10 fmt --all`, since `.rustfmt.toml`'s
import options are nightly-only (a stable `cargo fmt` applies the rest).

- **Host (Linux):** `cargo clippy -p audio -p client -p frontend` (the
  workspace denies `clippy::all`; compare the pedantic warnings with a
  run before the change — new ones are yours), `cargo check -p frontend
  --no-default-features` (the phones' build of it), and the tests:
  `cargo test -p protocol -p transport -p server`, plus `-p audio`,
  `-p client`, `-p app-core`, `-p i18n` as touched. CI's set is
  `cargo test --locked` over the default members, and
  `cargo test --locked -p frontend --lib`.
- **The server's transcription (feature `transcribe`, off by default)**
  pulls in ONNX Runtime through `ort`, whose build script downloads a prebuilt
  library from `cdn.pyke.io` — which the sandbox's proxy refuses. Here:
  `pip download --no-deps onnxruntime==1.24.2` (the version ort
  2.0.0-rc.12 wants), take `onnxruntime/capi/libonnxruntime.so.1.24.2`
  out of the wheel into a folder with `libonnxruntime.so` and
  `libonnxruntime.so.1` links to it, and build with
  `ORT_LIB_LOCATION=<folder> ORT_PREFER_DYNAMIC_LINK=1` (tests also
  need `LD_LIBRARY_PATH=<folder>`). The speech models come from Hugging Face, also refused here:
  the pipeline's tests use no model; a real transcript is checked on a
  machine that can download it.
- **The phones in CI (1.5):** `pr-check.yaml` type-checks and lints
  both apps for their targets on every pull request and before every
  release — `android` (`cargo ndk … clippy -p android`, the release's
  NDK, SDK platform and environment) and `ios` (`cargo clippy -p ios
  --target aarch64-apple-ios` on the release's macOS runner and Xcode).
  Nothing is linked or packaged. 1.5.0's release was the first to find
  a desktop-only dependency (`zune-jpeg`) used on the phones; these jobs
  find the next one first.
- **Android, Rust, here** (first done 2026-11-13):** with Rust's `library/` linked into the
  sysroot (as for iOS, below), `RUSTC_BOOTSTRAP=1 cargo check -p
  frontend --no-default-features --target aarch64-linux-android
  -Zbuild-std=std,panic_abort` type-checks the phones' shared code with
  three stand-ins on the command line, no NDK needed:
  `CC_aarch64_linux_android=clang`,
  `CFLAGS_aarch64_linux_android="--target=aarch64-linux-android29
  -ffreestanding"`, `AR_aarch64_linux_android=llvm-ar`, plus
  `--config 'patch.crates-io.opusic-sys.path="<a copy whose build.rs
  only prints its link line>"'` and `--config
  'target.aarch64-linux-android.ring_core_0_17_14_.rustc-link-lib=["static=ring_core_0_17_14_"]'`
  (2026-11-13). The same flags with the `aarch64_apple_ios` names and
  `--target=arm64-apple-ios17.0` run `cargo clippy -p ios` for iOS with
  no scratch workspace. `RUSTC_BOOTSTRAP=1 cargo clippy -p audio --target
  aarch64-linux-android -Zbuild-std=std,panic_abort` checks the AAudio
  backend. The `android` crate itself cannot be checked (Slint's build
  script wants an SDK): type-check `crates/android/src/java.rs` and
  `host.rs` in a scratch crate that `#[path]`-includes them, with
  `jni = "=0.22.4"`, `ndk-context` and a stub `frontend` crate holding
  `notice.rs` and a copy of the `Hooks` trait (2026-10-07). The `ndk`
  crate's `test` feature also compiles its bindings off Android.
- **Android, Java:** compile against a real `android.jar` — API 33's is
  at `https://raw.githubusercontent.com/Sable/android-platforms/master/android-33/android.jar`:
  `javac --release 11 -cp android-33.jar -d out R.java
  android/app/src/main/java/dev/baucord/*.java`, with a stub `R.java`
  declaring the resources the code names. That catches wrong method
  names and signatures; Gradle (AGP from Maven) cannot run here, and
  build-script Kotlin is checked in a scratch Gradle project with
  `java-base` when a Gradle install is available.
- **iOS:** type-checked with no Mac (IOS-SPEC.md D15): fetch Rust's
  `library/` at the exact `rustc -vV` commit-hash (a sparse
  `git fetch --depth 1` of rust-lang/rust, plus the `library/backtrace`
  submodule from rust-lang/backtrace-rs at the commit `git ls-tree`
  names), link it as `$(rustc --print sysroot)/lib/rustlib/src/rust/library`,
  then `RUSTC_BOOTSTRAP=1 cargo clippy -p ios --target aarch64-apple-ios
  -Zbuild-std=std,panic_abort` in a scratch copy of the workspace whose
  `.cargo/config.toml` overrides ring's build script
  (`[target.aarch64-apple-ios.ring_core_0_17_14_] rustc-link-lib =
  ["static=ring_core_0_17_14_"]`) and whose root `Cargo.toml`
  `[patch]`es `opusic-sys` to a copy whose `build.rs` only prints its
  link line — neither compiles C for iOS without Apple's SDK. Mirror
  `crates/` into it before each check (a small `sync.sh`). Skia's
  prebuilt downloads. A bash 3.2 for testing macOS scripts builds from
  github.com/apple-oss-distributions/bash (`bash-3.2/`, with a
  `xlocale.h` shim, `-DEBADEXEC=ENOEXEC -DEBADARCH=ENOEXEC` and a
  pass-through `fmtcheck`).
- **Windows-only code** (`wasapi.rs`, DXGI, the socket waits, qWAVE) is
  type-checked against the real target since 2026-10-12, where the
  sandbox can install packages: `rustup target add
  x86_64-pc-windows-gnu`, `apt-get install gcc-mingw-w64-x86-64-posix
  g++-mingw-w64-x86-64-posix`, then `cargo check --target
  x86_64-pc-windows-gnu -p transport -p audio -p video -p client -p
  server` (`transport` alone needs `--features server`). `video` needs
  two variables for `ffmpeg-sys-next`'s bindgen: `FFMPEG_DIR=<dir>`
  whose `include/` holds links to only the FFmpeg header folders
  (`/usr/include/<arch>-linux-gnu/libav*`, `libsw*`, `libpostproc`;
  the folder itself drags glibc's headers in) and an empty `lib/`, and
  `BINDGEN_EXTRA_CLANG_ARGS="--sysroot=/usr/x86_64-w64-mingw32
  -I/usr/x86_64-w64-mingw32/include"`. It is the GNU target, not MSVC:
  the Rust is checked, nothing is linked or run. The frontend's
  Windows code is not covered (Skia has no prebuilt for that target).
- **Android without an NDK**, the same way: `rustup target add
  aarch64-linux-android`, and let the C dependencies build with the
  host compiler, which is enough because `cargo check` links nothing —
  `CC_aarch64_linux_android=gcc CXX_aarch64_linux_android=g++
  AR_aarch64_linux_android=ar` and `CMAKE_TOOLCHAIN_FILE` pointing at
  a file that says `set(CMAKE_SYSTEM_NAME Linux)`,
  `set(CMAKE_C_COMPILER gcc)`, `set(CMAKE_CXX_COMPILER g++)`,
  `set(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)`. Then `cargo
  check --target aarch64-linux-android -p audio -p video -p client`
  (AAudio, MediaCodec and the phone paths of the client). The
  `android` crate still needs the scratch crate above.
- **Dependency graphs** without a target installed: `cargo tree -p
  android --target aarch64-linux-android -e normal,build`, the same for
  `-p ios --target aarch64-apple-ios`.
- **Crates with no C in them, for any target** (2026-10-12): `rustup
  target add aarch64-apple-darwin aarch64-apple-ios`, then `cargo
  clippy --target <t> -p keywatch -p app-core` (macOS, iOS, Windows,
  Android) and `cargo check --target aarch64-apple-ios -p video` — on
  iOS `video` is `objc2` crates only, so `videotoolbox.rs` type-checks
  with no SDK. `audio` does not (cpal's Core Audio bindings want the
  SDK's headers). A call declared by hand (`keywatch/src/macos.rs`)
  is only as right as its signature: the check proves the Rust, not
  the declaration.
- **X11 keys for real:** `apt-get install xvfb xdotool`, start `Xvfb
  :97`, run `target/debug/examples/watch` (`-p keywatch`) with
  `DISPLAY=:97` and press keys at it with `xdotool key F7`, `keydown
  v` / `keyup v`. XTEST keys do raise XInput2 raw events. Wake-ups are
  the sum of `voluntary_ctxt_switches` over `/proc/<pid>/task/*/status`.
- **The Android host's Rust, with the `app` feature:** the scratch
  crate above now `#[path]`-includes `java.rs`, `host.rs` and
  `logging.rs` (and iOS's `logging.rs`), with `jni`, `android_logger`,
  `chrono`, the real `app-core`, and a stub `frontend` whose `host`
  module holds the `Hooks` trait and its types cut out of the real
  file by a few lines of Python. Java: API 34's jar is at the same
  address as 33's (`android-34/android.jar`) and has the constants
  `VoiceService` names.
- **Workflows:** `actionlint` (a static binary from
  github.com/rhysd/actionlint's releases) reads all of
  `.github/workflows/`. An old one does not know the newest runner
  labels; anything else it says is worth reading.

### The loop

Slint's viewer and the icon library, matching the app's Slint 1.19.1.
On an ARM Linux machine take
`slint-viewer-aarch64-unknown-linux-gnu.tar.gz` from the same release
(it wants `libinput10`), and the icon library is already in
`~/.cargo/registry/src/*/lucide-slint-1.35.0/` after any build:

```sh
mkdir -p /tmp/sv && cd /tmp/sv && curl -sSL -o sv.tar.gz \
  https://github.com/slint-ui/slint/releases/download/v1.19.1/slint-viewer-linux.tar.gz \
  && tar -xzf sv.tar.gz     # → /tmp/sv/slint-viewer/slint-viewer
mkdir -p /tmp/lucide && cd /tmp && curl -sSL -o lucide-slint.crate \
  https://static.crates.io/crates/lucide-slint/lucide-slint-1.35.0.crate \
  && tar -xzf lucide-slint.crate -C /tmp/lucide   # → /tmp/lucide/lucide-slint-1.35.0/lucide.slint
# Slint's own sources, for checking runtime behaviour instead of guessing
for c in i-slint-core i-slint-compiler i-slint-backend-winit; do
  curl -sSL -o /tmp/$c.crate https://static.crates.io/crates/$c/$c-1.19.1.crate
  mkdir -p /tmp/src-$c && tar -xzf /tmp/$c.crate -C /tmp/src-$c
done
```

```sh
cd /home/claude/work/crates/ui/slint
V=/tmp/sv/slint-viewer/slint-viewer; L="-L lucide=/tmp/lucide/lucide-slint-1.35.0/lucide.slint"

$V --check $L main.slint                                   # every .slint change
$V --screenshot out.png --load-data props.json $L main.slint          # render the main window
# Settings and the admin panel are pages of the main window: render
# main.slint with State.settings-open / State.admin-open (and -tab).
SLINT_SCALE_FACTOR=2 $V --screenshot out.png ...          # 2× for site screenshots
```

`--load-data` takes JSON: top-level keys are the window's own
properties (`phase` lives in `State`) and globals by name
(`State`, `SettingsState`, `AdminState`, `Tr`). The globals are only
visible through `main.slint`, which exports them: render the stream
viewer's window as `--component StreamViewerWindow ... main.slint` too,
or `Tr` is "unknown" and every string comes out empty. A `PopupWindow` never
shows in a still frame; to look at one (the emoji palette), render a
scratch copy of the tree with it turned into a `Rectangle`. Two
renders of the same fixture, before and after a change, diffed pixel
by pixel (`PIL.ImageChops.difference(...).getbbox()`), say exactly
what a refactor moved. Rows of a model must
carry **every** field of their struct — a missing `color`/`image`
field is filled with unit and panics at render (`binding was of the
wrong type: ()`); a missing string field just warns and the model is
left empty. `Timer`s do not fire in a screenshot (the hover card, the
follow), and `image` properties cannot be set from JSON.

For phone layouts and behaviour, two harnesses drive the real
`MainWindow` with no display, through Slint's software renderer. Both
are workspaces of their own: keep `CARGO_TARGET_DIR` outside the tree.

- `tools/ui-harness` draws every screen at every size as a PNG
  (`cargo run --manifest-path tools/ui-harness/Cargo.toml -- out
  [screen…]`), and its tests press keys and check where the focus goes.
  Two runs, before and after, say what a refactor moved.
- `tools/chat-scroll-sim` drives the chat pane through the scrolling
  cases and writes screenshots with `SHOT=<dir>`. CI runs it `--locked`
  on every pull request. It takes the row caps from `app_core::chat`: a
  change there updates its `Cargo.lock`, which has to be committed.

A test sends pointer and key events, moves the clock with
`mock_elapsed_time`, and reads properties back. The software renderer
ignores `transform-rotation`; Skia, which the app uses, does not. Read
PNGs back cropped to the part that matters: a full frame costs tokens.

### Handing over

`tar -czf <name>.tar.gz` the files newer than the marker (paths from
the repo root; leave out placeholders, `target/`, renders), cumulative
since the last archive the user confirmed. **The user unpacks with
`tar -xzmf`** (Windows' built-in tar has `-m` too): `-m` stamps the
extraction time; without it cargo's mtime check skips the Slint build
script, `ui` does not rebuild, and `frontend` fails with "no method
named `set_<new property>`" (2026-10-05). Say which files to delete —
the archive cannot. Edit scripts assert their anchors (`assert old in
s`): a silent miss once shipped a function that did not exist.

**Style:** edition 2024 (every crate, from the workspace), the pinned
Rust, `clippy::all = deny`,
`clippy::pedantic = warn` (the allowed pedantic lints and why are in
the root `Cargo.toml`), rustfmt at 100 columns with the repo's
`.rustfmt.toml` — `imports_granularity = "Crate"` and `group_imports =
"StdExternalCrate"` are nightly-only, so stable `rustfmt` here formats
everything but the imports: write new imports the nightly way (one
`use` per crate, std / external / crate groups) and the user's
`cargo +nightly fmt --all` settles the rest. Markdown wraps at 80.
Third-party notices: `scripts/licenses.py` (cargo-about plus
`licenses/native/`; see licenses/README.md) writes
`crates/frontend/licenses.json` and `web/licenses.html`. CI runs it
(`.github/workflows/licenses.yml`) before every release build and site
deploy, so a Cargo.lock change needs nothing by hand; only a new native
library needs an entry in its `COMPONENTS`. Slint is taken under its
royalty-free license (the AboutSlint widget in Settings → About is its
condition); the desktop builds are GPL-3.0 as a whole because of FFmpeg
and x264, whose exact sources the notices name (x264 pinned as
`X264_COMMIT` in release.yml).

Every new string goes into all three Fluent catalogs (en, es-AR, pt-BR).
A string the Slint side shows is also declared in `tr.slint` — the name
only, never the English (the .ftl has it; copies there drifted from what
the app showed, 32 of them by 1.2). `frontend/build.rs` turns the names
into `fill_tr_from_ftl` and fails the build when a catalog lacks one;
`fill_tr` adds only the per-platform variants. Renders get the English
from `en.ftl` as `--load-data` (slint-viewer shows the names empty
otherwise).

## 2. Map

The one map of the code with file names. ARCHITECTURE.md §2 has the
crates' dependencies.

- `protocol` — the wire, in positional postcard (docs/rules/protocol.md).
  `messages.rs`; `features.rs`, the feature bits; `permissions.rs`, the
  permission bits and the built-in roles; `admin.rs`, the admin commands;
  `video.rs`, `voice.rs`, `red.rs`, the media packing; `relayed.rs`, who a
  relayed packet is from.
- `transport` — the quinn-proto driver (`driver.rs`, no I/O of its own),
  lanes, media pacing, identity and pinning (`identity.rs`), the sockets
  (`udp.rs`), the simulator (`sim.rs`).
- `server` — the tick in `server.rs`, with a module per concern under
  `src/server/`: `moderation`, `history` (messages, and erasing a
  person's), `channels`, `profiles`, `dms`, `files`, `admin`, `safety`
  (block and report), `cameras`, `recording`, `clocks`, `downloads`.
  `policy.rs` is what the tick consults: users, keys, roles, invites,
  restrictions. `relay.rs` is the voice and video fan-out. `recorder/`
  mixes a channel's voice into a WAV (`mix.rs`, `wav.rs`) and writes its
  transcript (`transcribe.rs`, `transcript.rs`). `persistence/` is the
  database thread: `store.rs` is SQLite and the `cli_*` helpers,
  `migrations/` the ten migrations. `main.rs` is the CLI: `server
  user|role|invite|restriction|key|telemetry`, `backup`,
  `restore`, `db check|prune`, `rotate-key` (`--help` lists them). The
  config keys are in PERSISTENCE-SPEC §1.
- `gateway` — `baucord-gateway`, a bot's door to a server. `session.rs`
  is the client's side of the wire cut down to what a bot does; `wire.rs`
  the JSON envelopes (README.md §2); `ws.rs` the WebSocket listener and
  the hub, one thread per bot; `voice.rs` the pacer from PCM to Opus;
  `net.rs` the UDP loop and the reconnect; `bot.rs` the library face
  (`Bot::connect`), which shares the session, the loop and the pacer.
  `examples/*.py` are the Python bots, `examples/music.rs` the Rust one.
- `client` — the network thread (`network.rs`), the voice and screen
  threads (`voice.rs`, `screen.rs`), the camera thread (`camera.rs`),
  streamed downloads (`downloads.rs`), uploads one at a time
  (`upload_turns.rs`), `config.rs` (settings, identity key),
  `inbound_wake.rs` (the socket watcher), `viewlog.rs` (the 5 s summary
  lines).
- `audio` — the engine in `lib.rs`, `aec.rs` (echo cancellation's
  contract), `input.rs`, `output.rs`, `latch.rs`, `transport/` (the
  jitter buffer), `processor/` (the voice chain), `stream/` (a share's
  sound), `route.rs` (where a phone's call plays). `native/` has the
  platform backends: AAudio, VPIO, WASAPI, and `pump.rs`, the real-time
  halves they share with the cpal fallback. `fake.rs` is the stand-in
  machine of `supervision_tests.rs`.
- `video` — FFmpeg on the desktop (`codec.rs`); the phones' decoders and
  encoders (`mediacodec*.rs`, `videotoolbox*.rs`, behind
  `codec_phone.rs`); screen capture in `capture.rs` with `dxgi.rs` and
  `pointer.rs` on Windows and `x11.rs` under X11, xcap's screenshots
  elsewhere; cameras in `camera.rs` (nokhwa), `camera2.rs` (Android) and
  `avcapture.rs` (iPhone), with `upright.rs` to turn a phone's picture;
  `yuv.rs`, `annexb.rs`, `held.rs`, `pool.rs`.
- `app-core` — view models with unit tests, and what two hosts need and
  no UI does: `chat.rs`, `roster.rs`, `stage.rs` (who gets a tile),
  `menu.rs`, `markdown.rs`, `images.rs`, `gif.rs`, `emoji.rs`,
  `composer.rs`, `devices.rs`, `update.rs`, `stats.rs`, `fps.rs`,
  `logfile.rs` (the log and the panic hook), `files.rs` (safe names, the
  pick slot), `usage.rs` (the app's own CPU and memory), `meter.rs`. It
  type-checks for every target.
- `keywatch` — key state and key events per desktop system behind one
  `Watcher`. Pure Rust.
- `ui` — the `.slint` files and their `convert` glue (`lib.rs`).
  `kit/` is the shared controls: `pressable`, `buttons`, `inputs`,
  `list`, `marks`, `overlays` (dialogs, sheets, toasts), `header`, `tip`.
  `theme.slint` has every colour, size and duration. `main.slint` is the
  window; `sidebar`, `call`, `stage`, `inbox`, `chat`, `chat-rows`,
  `composer`, `viewer`, `connect`, `startup`, `tray` what is in it;
  `page.slint` the shell of `settings` and `admin`; `dialogs`, `menu`,
  `card`, `gallery` what goes over it; `globals.slint` (`State`, `Logic`
  and the structs the host fills); `tr.slint` the strings' names.
- `i18n` — the Fluent catalogs (`locales/*.ftl`).
- `frontend` — the client's UI logic for every host. `app.rs` has
  `AppState` and `run`; its methods are filed by concern under
  `src/app/`: `events` (the event pump), `session`, `presence`,
  `conversations`, `chat`, `commands`, `menus`, `profiles`, `devices`,
  `views` (the pane and Channel view), `live` (timers and recordings),
  `activity`, `alerts`, `safety`, `stats`. Beside it `settingsui`,
  `adminui`, `media` (attach, paste, drop, GIFs, files), `pictures`,
  `avatars`, `viewers`, `present`, `look` (theme, text size, motion),
  `titlebar`, `notice`, `bundle` (the macOS app, for the updater),
  `instance`, and `host`: the `Hooks` a host answers. `clipboard`,
  `hotkeys` and `updater` are the desktop's, with same-API twins under
  `src/stubs/` for the phones.
- `desktop` — `main.rs` alone: logging, the config directory, the single
  instance, the panic hook, `frontend::app::run()`.
- `android` — the cdylib host: `lib.rs` (`android_main`), `java.rs`
  (every JNI call), `host.rs` (the `Hooks`), `logging.rs`. The Gradle
  project is `android/` beside `crates/` (Java only: `BaucordActivity`,
  `VoiceService`, `Notices`). Always `-p android`.
- `ios` — the iPhone host, a binary: `main.rs`, `host.rs` (the `Hooks`),
  `notices.rs`, `lifecycle.rs`, `session.rs`, `insets.rs`, `paths.rs`,
  `logging.rs`, `render.rs`. XcodeGen makes the Xcode project from
  `ios/project.yml`; `ios/run.sh` is its `cargo run`. No Swift in the
  app. Always `-p ios`.

## 3. Shipped

CHANGELOG.md, release by release. 1.1.0 to 1.2.0 are a table in
`docs/history/session-guide-rules.md`.

## 4. Rules

In `docs/rules/`, one file per area. Read the file of the area you
will work in.

## 5. What is left

`PRODUCTION-PLAN.md`. What still has to be seen on a real phone or
computer is `DEVICE-CHECKLIST.md`.

## 6. Site screenshots

`web/` holds the site (`web.yaml` deploys it). Its screenshots are
rendered from the real UI at 2× with the viewer: `tools/site-shots/shots.py` holds
every fixture (the "Los Conos" server and its people), draws the
camera tiles' and the stream's frames from its own PNGs (`share.png`
is the viewer's window composited over the call, since the viewer
cannot play a stream headless), and writes to `tools/site-shots/out`:

    SLINT_VIEWER=/tmp/sv/slint-viewer/slint-viewer python3 tools/site-shots/shots.py [shot …]

After a UI change, re-run it and copy the shots into `web/img`
(1.5 re-rendered all ten, `stage.png` new).
