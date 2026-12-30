#!/usr/bin/env python3
"""Writes macos/dmg/DS_Store: how Finder lays out the disk image.

Finder keeps a window's size, its icons' places and its background in the
folder's `.DS_Store`. macos/package.sh copies the committed file into the
image, so the build needs nothing but the file. Run this only to change
the layout:

    pip install ds_store
    python3 scripts/dmg-layout.py
"""

from pathlib import Path

from ds_store import DSStore

OUT = Path(__file__).resolve().parent.parent / "macos" / "dmg" / "DS_Store"

WIDTH, HEIGHT = 540, 340
ICON = 128
# The middle of each icon. The app at the left goes to the right.
PLACES = {"baucord.app": (150, 150), "Applications": (390, 150)}

WINDOW = {
    "WindowBounds": f"{{{{200, 200}}, {{{WIDTH}, {HEIGHT}}}}}",
    "ShowStatusBar": False,
    "ShowToolbar": False,
    "ShowPathbar": False,
    "ShowTabView": False,
    "ShowSidebar": False,
    "ContainerShowSidebar": False,
    "PreviewPaneVisibility": False,
    "SidebarWidth": 0,
}

ICONS = {
    "viewOptionsVersion": 1,
    # 1 is a plain colour. A picture (2) needs an alias tied to the volume
    # it was made on, and Finder writes the names in black over it.
    "backgroundType": 1,
    "backgroundColorRed": 0.0,
    "backgroundColorGreen": 0.0,
    "backgroundColorBlue": 0.0,
    "arrangeBy": "none",
    "gridOffsetX": 0.0,
    "gridOffsetY": 0.0,
    "gridSpacing": 100.0,
    "iconSize": float(ICON),
    "textSize": 13.0,
    "labelOnBottom": True,
    "showIconPreview": True,
    "showItemInfo": False,
}


def main() -> None:
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.unlink(missing_ok=True)
    with DSStore.open(str(OUT), "w+") as store:
        store["."]["vSrn"] = ("long", 1)
        store["."]["bwsp"] = WINDOW
        store["."]["icvp"] = ICONS
        for name, place in PLACES.items():
            store[name]["Iloc"] = place


if __name__ == "__main__":
    main()
