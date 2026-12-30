# Rules: code, build and CI

## Code

- **The style is Google's Rust guide**, with one `use` per module and nightly `rustfmt`. `expect("why")` states an invariant. Every `unsafe` block says why it is sound. A comment says why, not what the code used to do. `.rustfmt.toml`, `Cargo.toml` lints
- **A crate is cut at a dependency or a platform, not by size.**
- **What two hosts need goes in `app-core`**, not in each of them. Code for one system that needs no UI goes in a crate without C, where any machine can check it. `app-core`, `keywatch`
- **A dependency of several crates is declared once**, under `[workspace.dependencies]`.
- **A change made without its platform gets a way back that needs no release**: a fallback, or a setting. Without one it is not written blind. `keywatch`, `BAUCORD_SYSTEM_TITLEBAR`
- **A menu action lives in one place.** It is a variant and its arm in `menu_activated`. `app_core::menu::Action`

## Building

- **Two worktrees never share a `CARGO_TARGET_DIR`.** Path crates have the same fingerprint in both, so a test can run the other tree's code.
- **`bindgen` 0.73 is held to `syn` 2 in both lock files**, because `prettyplease` 0.2 needs it. A plain `cargo update` can undo it. `Cargo.lock`, `tools/chat-scroll-sim/Cargo.lock`
- **The toolchain is the pinned one** (`rust-toolchain.toml`). Another clippy denies other things.
- **A Mac build wants FFmpeg 7** (`brew install ffmpeg@7`, then `FFMPEG_DIR`). Homebrew's `ffmpeg` is 8, which the bindings do not build against. CMake 4 needs `CMAKE_POLICY_VERSION_MINIMUM=3.5`. macos/README.md §5
- **Whatever the root `Cargo.toml` names by path is copied in the Dockerfile**, in both stages. Cargo reads every `[patch]`, used or not. No image was published for three releases over this. `Dockerfile`
- **A vendored crate is upstream plus its patch.** Never format it or edit it otherwise, and raise it with the crate that pins it. `third_party/*/BAUCORD-PATCH.md`
- **A new native library goes in `COMPONENTS`** with its licence file. CI writes the notices for crates by itself. `scripts/licenses.py`
- **`transcribe` is asked for, not a default.** It downloads ONNX Runtime. The Docker image has it. `crates/server/Cargo.toml`

## CI and releases

- **A release is one workflow.** Files go up first and the version file last, so no app hears of a version that is not there. Phone build numbers are minutes since 1970. `.github/workflows/release-train.yml`
- **A shipped binary links system libraries only.** FFmpeg's configure picks up whatever the runner has, so it is built with `--disable-autodetect`, and the release checks the result. A Mac development build proves nothing about this. `release.yml`
- **The macOS build sets `MACOSX_DEPLOYMENT_TARGET`.** Without it clang targets the runner's own system. `release.yml`, `crates/video/build.rs`
- **No reader leaves a pipe early under `pipefail`.** `cmd | head -n 1` ends the script when `cmd` is still writing. Read the output whole, or let `awk` exit on a file. `ios/run.sh`

## Checking

- **Every `.slint` change is rendered**, at phone width and at 1000x640. A change to the chat's scrolling runs `tools/chat-scroll-sim`, with its lock file committed when it changes. SESSION-GUIDE §1
- **A test of the process's own CPU or memory says nothing about "idle".** The other tests run beside it. `app_core::usage`
