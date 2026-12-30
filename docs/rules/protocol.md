# Rules: protocol

`crates/protocol`. Design: ARCHITECTURE.md §3, §8.

- **The wire is append-only.** Postcard is positional: never insert, reorder or remove a field or a variant. What needs more fields becomes a variant of its own, as `UserProfile` did. `messages.rs`
- **A new variant needs a new feature bit.** A client that negotiated an old bit cannot decode what is added under it later, and loses the connection. `features::ALL`
- **A new bit joins `CLIENT_1_1` by itself, and never `FLOOR`.** `CLIENT_1_1` is every bit in `ALL`. A bit in the floor locks out every app that lacks it. `features::CLIENT_1_1`, `features::FLOOR`
- **`ALPN` changes only for a break made on purpose.** `protocol::lanes`
- **A control message is at most 17 KiB, both ways.** A peer drops a larger one unread. Fit a list with `keep_prefix_that_fits` or `keep_suffix_that_fits`, or `split_to_fit` where the client merges batches. `MAX_CONTROL_MESSAGE_BYTES`
- **A chat message is at most 2,000 characters and 4,000 bytes.** Four of the longest fill one control message of history. `MAX_CHAT_TEXT_BYTES`, `limits.max_chat_bytes`
- **The nine public crates share one version**, written once in the root `Cargo.toml`. The server is told it, and the release workflows read it. `cargo test -p protocol --test versions` holds it.
