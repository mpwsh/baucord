# baucord — start here

baucord is a voice, text, screen-sharing and camera app in Rust: a
self-hosted relay server (QUIC; it decodes voice only to record it), a
desktop client for Windows, macOS and Linux, and clients for Android and
iPhone that run the same Rust engine and the same Slint UI. It is in
daily use. Where each platform stands is §5.

This file is the way in. Read it first, then follow the reading order
for the work at hand (§3). Everything else is linked from here.

## 1. Starting a session (for the assistant)

1. Read this file, then **SESSION-GUIDE.md §1** (set up the sandbox and
   the checks) and the files of **`docs/rules/`** for the area you will
   work in.
2. Read **PRODUCTION-PLAN.md** §1 and the headings of §2–§5: it is the
   one list of what is left, with ids (`SEC-3`, `MOB-1`). A request is
   often one of its items; a new feature goes there too.
3. Read the area documents for the task (§3 below). Before you change
   how something behaves, look for its row in **`docs/DECISIONS.md`**.
4. Say in a few lines where you will start and what you assume; ask
   only what the code and the docs cannot answer; then work.

## 2. How work moves between the user and the assistant

- **In:** the user uploads the repository as a tarball, made at the
  repo root with:

  ```sh
  cd ~/projects/baucord && COPYFILE_DISABLE=1 tar -czf ~/baucord-src.tar.gz \
    --exclude target \
    --exclude .git --exclude .gradle --exclude build --exclude DerivedData \
    --exclude node_modules --exclude out --exclude .DS_Store \
    --exclude local.properties --exclude '*.xcodeproj' \
    --exclude '*.jks' --exclude '*.keystore' --exclude '*.p12' --exclude '*.p8' \
    --exclude '*.pem' --exclude '*.key' --exclude '*.der' --exclude '*.cer' \
    --exclude '*.mobileprovision' --exclude '.env*' \
    --exclude '*.apk' --exclude '*.aab' --exclude '*.ipa' --exclude '*.so' --exclude '*.a' \
    --exclude '*.log' --exclude '*.log.1' --exclude '*.db' --exclude '*.sqlite' \
    --exclude '*.db-wal' --exclude '*.db-shm' --exclude './data' --exclude './server.yaml' .
  ```

  (It leaves out build output, git history, signing material and logs.
  `assets/` must be in it: the build embeds `assets/sounds/*.wav` and
  every platform's icon comes from `assets/icons/icon.png` — the
  desktop's through `scripts/desktop-icons.py`, whose output
  (`icon.ico`, the website's favicon) is committed; the tray's and the
  desktop windows' icon (`tray.png`, and `tray-quiet.png` while muted)
  is the same dog on a disc, made by hand at 64 px, committed too.)
- **Work:** the assistant unpacks it into its sandbox, edits,
  compile-checks every platform it can (host, Android, iOS — see
  SESSION-GUIDE §1), runs the tests, renders every `.slint` change at
  phone and desktop widths, and reviews its own diff.
- **Out:** a `.tar.gz` of the changed files with paths from the repo
  root — cumulative since the last archive the user confirmed applying,
  so one archive is always enough. The user unpacks it at the repo
  root with **`tar -xzmf <archive>`** (`-m`: fresh timestamps, or cargo
  skips the Slint build script). Files to delete are named in the
  hand-over: a tarball cannot delete.
- **Then:** the user runs `cargo +nightly fmt --all` (the repo's
  `.rustfmt.toml` uses nightly-only options), builds on the Mac or
  Windows machine, tries it on the phones and pastes logs back
  (Settings → Debug → Send log puts a phone's log on the server, under
  the identity folder's `logs/`).
- **Docs move with the code:** a decision is a row in
  `docs/DECISIONS.md`, and the row it changes says so too; a rule
  learned goes into its area's file in `docs/rules/`, as the rule, the
  reason and the symbol; a finished plan item leaves its list for one
  line at the end of `docs/history/production-plan-done.md`. When
  something ships, the text that planned it is brought up to what was
  built, so no document carries a plan that is already done.

## 3. The documents, and when to read them

| file | what it is | read it |
|---|---|---|
| `START-HERE.md` | this | first, every time |
| `SESSION-GUIDE.md` | sandbox setup and checks (§1), the map of the code (§2), the site's screenshots (§6) | §1 every session; §2 to find things |
| `docs/rules/` | what must not be broken, by area: `audio`, `video`, `client` (and the network), `server`, `database`, `protocol`, `interface`, `android`, `ios`, `build` (code, build, CI), `diagnosis` (reading a log) | the areas you touch, before you write |
| `docs/DECISIONS.md` | every decision in a row: what, its status, where in the code | look up the row before you change what it decided |
| `PRODUCTION-PLAN.md` | the prioritized list of what is left, and the decisions waiting on the user | §1 and the headings every session |
| `CHANGELOG.md` | what each release gave its users | before a release |
| `ARCHITECTURE.md` | the runtime: threads, lanes, transport, the server tick, persistence, the client, the hosts | before server, protocol or client-core work |
| `PERSISTENCE-SPEC.md` | accounts by device key, invites, roles, history, DMs, files, profiles, admin | before touching any of them |
| `AEC-SPEC.md` | echo cancellation on every platform | before audio-path work |
| `ANDROID-SPEC.md`, `IOS-SPEC.md` | each phone's client as it is | before work on that phone |
| `android/README.md`, `ios/README.md` | building, running and releasing each phone app | when the user builds |
| `macos/README.md` | the Mac app: the disk image, signing and notarizing, how its updates work | before touching macOS packaging or the updater |
| `PLAY-STORE.md` | the route to Google Play | before Play or Android release work |
| `readme.md` | the product, building, running and deploying a server | for deploy and ops, or to know the features |
| `DEVICE-CHECKLIST.md` | what has to be seen on a real machine before a release, as *do this → expect that* | when the user tests; add a line for every platform change made unrun |
| `licenses/README.md` | the third-party notices | before adding a native library |
| `docs/history/` | the record: the reasoning behind each decision, finished plan items, the rules as they were first learned, `reviews/`, the 2.0.0 spec | never as a rule; open one file when a row or a review id sends you there |

The specs describe what is built. **Where a spec and
`docs/DECISIONS.md` disagree, the later decision is right**, and the spec
is out of date: fix it. Nothing in `docs/history/` is kept up to date.

### Reading order by task

- **Server, protocol, admission, persistence** — `docs/rules/server.md`,
  `database.md`, `protocol.md`; ARCHITECTURE §3–§5; PERSISTENCE-SPEC §0
  (rules) and §10 (wire).
- **Client UI (Slint)** — `docs/rules/interface.md`; SESSION-GUIDE §1
  "The loop"; ARCHITECTURE §7.
- **Client core and network** — `docs/rules/client.md`; ARCHITECTURE §4,
  §6.
- **Audio** — `docs/rules/audio.md`; AEC-SPEC; ARCHITECTURE §7.3.
- **Video, screen sharing, cameras** — `docs/rules/video.md`;
  ARCHITECTURE §7.3.
- **Android** — `docs/rules/android.md`; ANDROID-SPEC; android/README.
- **iPhone** — `docs/rules/ios.md`; IOS-SPEC; ios/README.
- **Hardening and release** — `docs/rules/build.md`; PRODUCTION-PLAN
  §2–§3; `.github/workflows/`; readme's "Deploying a server".
- **Google Play** — PLAY-STORE.md (§2 decisions first), then
  android/README §6.

## 4. The rules that matter most

The full list is `docs/rules/`; these break things when forgotten:

- **The wire is append-only.** Never insert or reorder fields or
  variants (positional postcard); a new message variant needs a **new
  feature bit**; `ALPN` changes only for a deliberate break.
- **A migration that has shipped is never edited**, and every one stays:
  a database of the last release must open.
- **The nine public crates share one version** (`protocol`,
  `transport`, `client`, `server`, `gateway`, `frontend`, `desktop`,
  `android`, `ios`); `cargo test -p protocol --test versions` enforces
  it.
- **A new native library** (C code, bundled data, icons, fonts) goes
  into `COMPONENTS` in `scripts/licenses.py` with its license file in
  `licenses/native/`. Crates need nothing: CI refreshes the notices
  (Settings → Licenses, web/licenses.html) before every build and
  deploy (licenses/README.md).
- **Every new string** goes into all three Fluent catalogs (en, es-AR,
  pt-BR). A string the Slint side shows is also a name in `tr.slint`
  (no text there): `frontend/build.rs` generates its line of `fill_tr`
  and fails the build when a catalog lacks it.
- **Every `.slint` change** is compile-checked and rendered, at phone
  width and at 1000×640. A change to the chat's scrolling, or to
  `app_core::chat`'s row caps, also runs `tools/chat-scroll-sim`. CI runs
  it `--locked`, so commit its `Cargo.lock` when the run changes it.
- **Phone builds are always `-p android` / `-p ios`**: a workspace build
  unifies the desktop features back in.
- **No worker polls on a short timer, no per-frame log lines.**
- **The server's identity folder must survive every deploy** — it is
  what every client has pinned.

## 5. Where things stand (2026-12-29)

Rewritten at every release, in these lines.

- **Version**: 2.0.0 in the crates, being finished: the new interface,
  keyboard access, phone cameras, settings that apply at once. 1.5.2 is
  the latest that users have; 1.7.0 was never released and is part of
  2.0.0.
- **Desktop**: in production (Windows mostly), updating itself. macOS is
  a universal `baucord.app` in a disk image, signed and notarized when
  the secrets are set.
- **Android**: an APK on the website and by hand. The release sends a
  bundle to Play's internal test when the Play secret is there; the
  closed test has not begun (PLAY-STORE.md).
- **iPhone**: TestFlight from CI. The App Store is not decided
  (PRODUCTION-PLAN §6, 2).
- **Server**: the Docker image, amd64.
- **Not seen on a real device**: DEVICE-CHECKLIST.md has the lines. The
  iPhone's echo cancellation and the phones' cameras are among them.
- **Next**: 2.0.0's release, then PRODUCTION-PLAN Milestone A.
- **Words**: an *invite code* is what the server mints and a new device
  key needs to get in. An *invite string* (`host:port#SHA256:…`) is an
  address plus the server's fingerprint, which the client still accepts
  to pin a server up front.
