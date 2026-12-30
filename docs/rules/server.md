# Rules: server

`crates/server`. Design: ARCHITECTURE.md §5, PERSISTENCE-SPEC.md.

- **The identity folder survives every deploy.** Every client has pinned that key. `IdentitySettings`
- **One message to several sessions is `send_to`.** It encodes and frames once. Audiences that read different variants are split first and get one `send_to` each. A relayed upload is framed once too. `ChatServer::send_to`, `transport::frame_media`, `send_media_framed`
- **Whatever changes `channel_of` calls `index_rooms()` after it.** The voice relay reads `room_members`, which is rebuilt on those events and never per packet. `ChatServer::index_rooms`
- **An admin's list goes out through `send_admin_result`.** It pages what does not fit one control message. A new listing needs its arm in `into_pages`, `rows` and `prepend`. `AdminOutcome::into_pages`
- **A list sent as one message has a cap, and a test that holds the cap to the wire's limit.** At the longest names it must encode under 17 KiB, or it never arrives. Free text in such a list has a byte cap too. `MAX_BLOCKS`, `MAX_ROLES`, `MAX_ADMIN_REASON_BYTES`
- **A recording holds the people who were in the channel when it started.** Only their voice is recorded, and only they get the file. `ActiveRecording::participants`, `may_fetch`
- **A kick forgets the keys and roles; a ban is a restriction.** A ban never catches the actor, spares administrators, and skips an address someone else is on. `server/moderation.rs`
- **A new device key is a new person.** Regenerating a key leaves the old account behind; `server user purge` removes it.
- **Tests about media connect people with `connect_member`.** `connect` makes guests, who cannot share, upload or message. `tests/e2e/`
- **A test that waits for the database waits in real time.** `settle` runs simulated time, which passes before the store has written. Poll for the thing itself. `rows_become`
- **A `wait_for` closure must not borrow the client it pumps.** Copy the id first. It also leaves the message it found in the queue. `World::wait_for`
- **What a connection has goes in `Session`** (`server/session.rs`), so that a disconnect is one `remove`. Not what `relay::Room` borrows for every packet (`room_members`, `muted`, `deafened`, `blocked_pairs`), nor what lives longer or shorter than the session (`pending`, `downloads`).
- **A test that waits for another thread uses `wait_real`** (or `poll_real`), and `wait_for_rows` for the database: `stats().queued == 0` is true before the last write has landed, `settled` is not.
