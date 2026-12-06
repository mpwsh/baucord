# i-slint-renderer-skia 1.18.1, vendored for baucord

Upstream: https://github.com/slint-ui/slint (`internal/renderers/skia`),
crates.io 1.18.1, GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR
LicenseRef-Slint-Software-3.0, the same terms as the rest of Slint
(`LICENSES/`). Copied from the registry on 2026-12-06; the workspace
root's `[patch.crates-io]` makes Slint's `i-slint-renderer-skia =
"=1.18.1"` resolve here. It must stay at the version Slint asks for:
update it together with Slint, or drop it.

## The change (`font_cache.rs`, marked `BAUCORD-PATCH`)

**Skia gets a font's bytes where they already are, not a copy.**
Upstream made every typeface from `skia_safe::Data::new_copy` of the
font's whole file, and kept the typeface in a cache that lives as long
as the UI thread. fontique holds a system font's file memory-mapped and
a bundled one in the binary, so the copy was all new heap. Most fonts
are small; Apple Color Emoji is not: opening the emoji palette on macOS
(or any emoji in a message) copied about 200 MB, which never came back
(2026-12-06, the owner on macOS: +200 MB with the palette open, still
there after it closed).

1. `unborrowed_data` hands Skia the bytes with `Data::new_bytes` (no
   copy). They must outlive every typeface made from them, including
   the ones Skia's own caches keep, so the font's blob goes into a
   static that is never cleared: the process keeps the mapping, which
   is the system's to page out and read again, not the app's memory.
   If that static's lock were ever poisoned, the font is copied as
   before.
2. On Apple systems, a font of a collection (a `.ttc` index above 0)
   that Skia cannot open from bytes (skia issue 310510989) is first
   looked up by its family and checked by its PostScript name through
   CoreText, which opens the system's own copy; only if that fails is
   it extracted into a new font, upstream's workaround, which copies
   every table.

Slint 1.19 hands Skia the bytes without a copy too
(`Data::new_with_owner`); its Apple workaround for a collection's font
still copies. Updating to 1.19: drop change 1, and keep change 2 only
if that workaround still copies.

Check after an update: open the emoji palette on macOS and watch the
memory (Activity Monitor's Memory column, the footprint). It should
rise by a few MB at most, not by the font's size.
