# Rules: client and network

`crates/client`, `crates/transport`, `crates/frontend`. Design: ARCHITECTURE.md §4, §6, §7.

- **No thread polls on a short timer.** It blocks on what wakes it (a channel, the latch, the socket) and times out only for something due. A 1 ms poll was a thousand wakes a second for a whole session. `tests/network_idle.rs` holds a quiet connection under 5 wakes a second. `inbound_wake`, `ReadWaiter`
- **Whatever the transport does on a clock needs a deadline.** Both loops sleep until a datagram or that deadline. Poll transmits until `None` before asking for it. The simulator catches a missing one. `Driver::next_deadline`, `step_to_next_event`
- **What only feeds the screen first asks whether the screen shows.** A phone in the background and a covered window draw nothing. `main_on_screen`, `window_on_screen`, `host_visible`
- **What belongs to one connection goes in `Session`, not in `AppState`.** Teardown replaces it whole, so nothing has to be remembered there. What also shows on screen is cleared beside the reset. `Session` in `frontend/src/app.rs`
- **A message that needs nothing else is `NetworkControl::Send(ClientMessage::…)`.** A variant of its own is for what the network thread must act on. `NetworkControl::Send`
- **What the client must know of the server's features arrives on `Connected`.** Add a field there, not a message. `NetworkMessage::Connected`
- **Bytes from the wire are decoded with `decode_received`.** It has limits a sender cannot pass. `decode_bounded` is for pictures the user picked. `app_core::images`
- **Nothing is written inside `baucord.app`.** It breaks the signature, and the updater replaces the bundle. A new per-install file goes through the config folder. `config_base_dir`, `inside_app_bundle`
- **Settings are written through `save_soon`, or `save_settings_now` when the app may end.** A slider moves many times a second and each write is synced. `AppState::save_soon`, `save_settings_now`
- **An update is installed only when its SHA-256 matches the release's list.** `https://baucord.com/version` stays a bare version string: installed updaters read the whole body. `update::checksum_of`, `checksums_url`
- **The relaunched app waits for its parent.** Otherwise it is told "already running" and quits. `RELAUNCH_ENV`
- **Keybinds are armed only while connected.** Changes to a bind or to push-to-talk go through `refresh_hotkeys`. `HotkeyManager::set_connected`
- **An edit of a channel must send its password again.** `EditChannel` replaces every field and the server never sends a password back. `current_spec`, `channel_passwords`
- **The server says nothing when it refuses an edit or a delete.** The client's 3 s timer is the only feedback. `frontend/src/app/chat.rs`
- **`/help` lists what the session may do.** Never offer a command the server would refuse; the person menu follows the same rank rule. `commands_available`, `app_core::menu`
- **A hash is `transport::sha256`.** `digest`, or `Hasher` for bytes that arrive in pieces.
- **The TLS key log needs `BAUCORD_TLS_KEYLOG=1` beside `SSLKEYLOGFILE`.** It is for a packet capture made on purpose. `KEY_LOG_SWITCH`
