#!/usr/bin/env python3
"""The two icon masters, from the drawing.

`assets/icons/icon.png` is the dog on a disc. This takes the dog off the
disc and sets it on the app's Graphite, centred, with a square ground and
no mask, 1024 px a side:

- `assets/icons/icon-master.png`: the whole dog;
- `assets/icons/icon-small.png`: its face, for 16 to 32 px, where the
  headphones and the body are a smudge;
- `assets/icons/icon-dog.png`: the dog on nothing, for Android, which
  draws the ground and the shape itself.

Run by hand when the drawing changes, commit the output, then run
`scripts/desktop-icons.py`, which makes every icon file from these two.
Needs Pillow, numpy and scipy:

    python3 scripts/icon-masters.py            # from the repo root
"""

from pathlib import Path

import numpy as np
from PIL import Image
from scipy import ndimage

ICONS = Path(__file__).resolve().parent.parent / "assets" / "icons"
SIDE = 1024
# The panel colour, a little darker at the foot.
GROUND_TOP = (0x2A, 0x2D, 0x32)
GROUND_FOOT = (0x20, 0x23, 0x28)
# The disc's own colour in the drawing, and points inside each of its
# areas: outside the headphones, and between the band and the head.
DISC = np.array([179.0, 183.0, 199.0])
SEEDS = ((200, 330), (630, 230), (160, 700), (1080, 700), (627, 90))


def cut_out(drawing: Image.Image) -> Image.Image:
    """The dog alone, its edges as soft as they were on the disc."""
    rgba = np.asarray(drawing.convert("RGBA")).astype(float)
    rgb, alpha = rgba[..., :3], rgba[..., 3] / 255
    height, width = alpha.shape
    # The drawing has specks outside its disc: only the disc counts.
    y, x = np.mgrid[:height, :width]
    inside = (x - 626.5) ** 2 + (y - 615) ** 2 < 560**2
    away = np.linalg.norm(rgb - DISC, axis=-1)
    flat = inside & (away < 26)
    labels, _ = ndimage.label(flat)
    ground = np.isin(labels, [labels[sy, sx] for sx, sy in SEEDS if labels[sy, sx]])
    ground = ndimage.binary_closing(ground, iterations=1)
    dog = inside & ~ground
    labels, _ = ndimage.label(dog)
    dog = labels == labels[620, 627]
    dog = ndimage.binary_fill_holes(dog | (inside & ~ground & ndimage.binary_dilation(dog, iterations=2)))
    dog &= ~ground

    # Along the edge a pixel is part dog, part disc: how much of each is
    # read off the line between the disc's colour and the dog's just
    # inside, and the dog's share keeps the dog's colour.
    core = ndimage.binary_erosion(dog, iterations=3)
    nearest = ndimage.distance_transform_edt(~core, return_distances=False, return_indices=True)
    inner = rgb[nearest[0], nearest[1]]
    span = inner - DISC
    share = np.clip(((rgb - DISC) * span).sum(-1) / np.maximum((span**2).sum(-1), 1), 0, 1)
    band = ndimage.binary_dilation(dog, iterations=2) & ~core & inside
    out_alpha = np.where(core, 1.0, np.where(band, share, 0.0))
    colour = np.where(core[..., None], rgb, inner)
    out = np.dstack([colour, out_alpha * 255]).round().clip(0, 255).astype(np.uint8)
    return Image.fromarray(out, "RGBA")


def ground() -> Image.Image:
    ramp = np.linspace(0, 1, SIDE)[:, None, None]
    colour = np.array(GROUND_TOP) * (1 - ramp) + np.array(GROUND_FOOT) * ramp
    return Image.fromarray(np.broadcast_to(colour, (SIDE, SIDE, 3)).round().astype(np.uint8)).convert("RGBA")


def place(dog: Image.Image, scale: float, centre: tuple[float, float]) -> Image.Image:
    """The dog on the ground, `centre` (in the drawing) at the middle."""
    size = (round(dog.width * scale), round(dog.height * scale))
    small = dog.resize(size, Image.LANCZOS)
    canvas = ground()
    at = (round(SIDE / 2 - centre[0] * scale), round(SIDE / 2 - centre[1] * scale))
    layer = Image.new("RGBA", canvas.size)
    layer.paste(small, at)
    return Image.alpha_composite(canvas, layer).convert("RGB")


def main() -> None:
    dog = cut_out(Image.open(ICONS / "icon.png"))
    left, top, right, bottom = dog.getchannel("A").point(lambda a: 255 * (a > 128)).getbbox()
    # The body runs to the foot of the square; the band clears its top.
    scale = SIDE * 0.93 / (bottom - top)
    middle = ((left + right) / 2, bottom - SIDE / 2 / scale - 10 / scale)
    dog.crop((left, top, right, bottom)).save(ICONS / "icon-dog.png", optimize=True)
    place(dog, scale, middle).save(ICONS / "icon-master.png", optimize=True)
    place(dog, SIDE / 760, (627, 610)).save(ICONS / "icon-small.png", optimize=True)


if __name__ == "__main__":
    main()
