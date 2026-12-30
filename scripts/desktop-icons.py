#!/usr/bin/env python3
"""Every icon file, from the two masters (`scripts/icon-masters.py`).

Windows and Linux get the square with rounded corners and no gutter, so it
fills its cell as other apps' do; macOS gets its template: an 824 px body
on a 1024 px canvas, corners of 185.4 px and a soft shadow in the gutter.
At 32 px and under the face alone is drawn. This writes:

- `assets/icons/icon.ico`, embedded in the exe by `crates/desktop/build.rs`,
  and `web/img/favicon.ico`, the same file: 16-64 px as bitmaps, which is
  what old shell code reads, and 256 px as a PNG;
- `assets/icons/window.png`, the windows' own icon;
- `macos/baucord.iconset/`, which `macos/package.sh` hands to `iconutil`;
- `linux/icons/hicolor/<size>/apps/baucord.png`;
- `assets/icons/icon-android.png`, the Play listing's, and
  `web/img/logo.png`.

The phones' launcher icons are made by their own builds from the masters.
The tray's (`tray.png`, `tray-quiet.png`) stay the dog on its disc.

Run by hand when a master changes, and commit the output; no build runs
it. Needs Pillow:

    python3 scripts/desktop-icons.py            # from the repo root
"""

import io
import struct
from pathlib import Path

from PIL import Image, ImageChops, ImageDraw, ImageFilter

ROOT = Path(__file__).resolve().parent.parent
ICONS = ROOT / "assets" / "icons"
BITMAP_SIZES = (16, 24, 32, 48, 64)
LINUX_SIZES = (16, 24, 32, 48, 64, 128, 256, 512)
FACE_ONLY_TO = 32
CANVAS, BODY, CORNER = 1024, 824, 185.4
OVER = 4  # drawn this much larger, then scaled down


def rounded(size: int, corner: float) -> Image.Image:
    mask = Image.new("L", (size * OVER, size * OVER))
    ImageDraw.Draw(mask).rounded_rectangle(
        (0, 0, size * OVER - 1, size * OVER - 1), corner * OVER, fill=255
    )
    return mask.resize((size, size), Image.LANCZOS)


def tile(master: Image.Image, size: int) -> Image.Image:
    """The master as a rounded square that fills `size`."""
    art = master.resize((size, size), Image.LANCZOS).convert("RGBA")
    corner = size * CORNER / BODY
    shape = rounded(size, corner)
    # A faint light edge, so the shape holds on a dark taskbar or Dock.
    width = max(1, round(size / 256))
    if size > FACE_ONLY_TO:
        inner = Image.new("L", (size, size))
        inner.paste(rounded(size - 2 * width, corner - width), (width, width))
        rim = ImageChops.subtract(shape, inner).point(lambda a: a * 26 // 255)
        art = Image.composite(Image.new("RGBA", art.size, "white"), art, rim)
    art.putalpha(shape)
    return art


def mac(master: Image.Image, size: int) -> Image.Image:
    """The body in its gutter, over its shadow."""
    body = tile(master, BODY)
    at = (CANVAS - BODY) // 2
    canvas = Image.new("RGBA", (CANVAS, CANVAS))
    shadow = Image.new("L", canvas.size)
    shadow.paste(body.getchannel("A").point(lambda a: a * 77 // 255), (at, at + 12))
    canvas.putalpha(shadow.filter(ImageFilter.GaussianBlur(14)))
    canvas.alpha_composite(body, (at, at))
    return canvas.resize((size, size), Image.LANCZOS)


def bitmap_entry(image: Image.Image) -> bytes:
    """A 32-bit ICO bitmap: header, bottom-up BGRA rows, an empty mask."""
    width, height = image.size
    pixels = image.tobytes("raw", "BGRA")
    rows = [pixels[y * width * 4 : (y + 1) * width * 4] for y in range(height)]
    colour = b"".join(reversed(rows))
    mask = bytes(((width + 31) // 32) * 4 * height)
    header = struct.pack(
        "<IiiHHIIiiII", 40, width, height * 2, 1, 32, 0, len(colour) + len(mask), 0, 0, 0, 0
    )
    return header + colour + mask


def png(image: Image.Image) -> bytes:
    out = io.BytesIO()
    image.save(out, format="PNG", optimize=True)
    return out.getvalue()


def ico(entries: list[tuple[int, bytes]]) -> bytes:
    out = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    for size, data in entries:
        # A width or height of 0 means 256.
        out += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data), offset)
        offset += len(data)
    return out + b"".join(data for _, data in entries)


def write(path: Path, data: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)
    print(f"{path.relative_to(ROOT)}: {len(data)} bytes")


def main() -> None:
    whole = Image.open(ICONS / "icon-master.png")
    face = Image.open(ICONS / "icon-small.png")

    def master(size: int) -> Image.Image:
        return face if size <= FACE_ONLY_TO else whole

    entries = [(size, bitmap_entry(tile(master(size), size))) for size in BITMAP_SIZES]
    entries.append((256, png(tile(whole, 256))))
    icon = ico(entries)
    write(ICONS / "icon.ico", icon)
    write(ROOT / "web" / "img" / "favicon.ico", icon)
    write(ICONS / "window.png", png(tile(whole, 256)))
    # Google Play masks the listing's icon itself: the full square.
    write(ICONS / "icon-android.png", png(whole.resize((512, 512), Image.LANCZOS)))
    write(ROOT / "web" / "img" / "logo.png", png(tile(whole, 64)))
    for size in (16, 32, 128, 256, 512):
        for scale, suffix in ((1, ""), (2, "@2x")):
            pixels = size * scale
            write(
                ROOT / "macos" / "baucord.iconset" / f"icon_{size}x{size}{suffix}.png",
                png(mac(master(pixels), pixels)),
            )
    for size in LINUX_SIZES:
        write(
            ROOT / "linux" / "icons" / "hicolor" / f"{size}x{size}" / "apps" / "baucord.png",
            png(tile(master(size), size)),
        )


if __name__ == "__main__":
    main()
