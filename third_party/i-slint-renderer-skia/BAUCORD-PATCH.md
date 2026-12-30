# i-slint-renderer-skia 1.19.1, vendored for baucord

Upstream: https://github.com/slint-ui/slint (`internal/renderers/skia`),
crates.io 1.19.1, GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
LicenseRef-Slint-Software-3.0, the same terms as the rest of Slint
(`LICENSES/`). The workspace root's `[patch.crates-io]` makes Slint's
`i-slint-renderer-skia = "=1.19.1"` resolve here. It must stay at the
version Slint asks for: update it together with Slint, or drop it.

## The change (`font_cache.rs`, marked `BAUCORD-PATCH`)

On Apple systems, a font of a collection (a `.ttc` index above 0) that
Skia cannot open from bytes (skia issue 310510989) is first looked up by
its family and checked by its PostScript name through CoreText, which
opens the system's own copy. Upstream's workaround extracts it into a
new font, which copies every table: about 200 MB for Apple Color Emoji,
held until the app quits.

Removed from the copy: `Cargo.lock`, `Cargo.toml.orig`,
`.cargo_vcs_info.json`. Nothing else differs from the published crate.

## Leaving this behind

Send the change upstream; once a release has it, delete this folder and
its `[patch.crates-io]` entry.

Check after an update: open the emoji palette on macOS and watch the
memory (Activity Monitor's Memory column). It should rise by a few MB at
most, not by the font's size.
