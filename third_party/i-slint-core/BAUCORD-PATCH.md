# i-slint-core 1.18.1, vendored for baucord

Upstream: https://github.com/slint-ui/slint (`internal/core`),
crates.io 1.18.1, under the same licenses as the rest of Slint
(`LICENSES/`). Copied from the registry on 2026-12-06; the workspace
root's `[patch.crates-io]` makes Slint's `i-slint-core = "=1.18.1"`
resolve here. It must stay at the version Slint asks for: update it
together with Slint, or drop it.

## The change (`textlayout/sharedparley.rs`, marked `BAUCORD-PATCH`)

**A click anywhere on a link opens it.** `link_in_layout` walks the
link's boxes, one per line (and per run of text), and set `clicked`
from each in turn, so only the last box's answer counted: a link that
wrapped opened only from its last line, and one split into runs only
from its end (2026-12-06, the owner: links in the chat "only
clickable when you click the ending of the link or the last row").
`clicked |=` keeps any box's yes. Slint 1.19.0 made the same change
upstream: drop this copy when updating to 1.19 or later.

Check after an update: post a link long enough to wrap in the chat and
click its first line; the link opens.
