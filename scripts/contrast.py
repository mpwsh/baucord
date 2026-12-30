#!/usr/bin/env python3
"""Measure every text and edge pair of crates/ui/slint/theme.slint.

WCAG 2 contrast on the exact values, for each theme with each highlight.
Exits 1 when a pair is under what it needs, so CI and whoever changes a
token both hear of it. No dependencies: python3 scripts/contrast.py [-v]
"""

import re
import sys
from pathlib import Path

THEME = Path(__file__).resolve().parent.parent / "crates/ui/slint/theme.slint"
THEMES = ("graphite", "black")


def tokens(source: str) -> dict[str, str]:
    body = re.sub(r"//.*", "", source)
    found = re.findall(r"property <color>\s+([\w-]+)\s*:\s*([^;]+);", body)
    return {name: " ".join(value.split()) for name, value in found}


def highlights(source: str) -> list[str]:
    listed = re.search(r"enum HighlightName \{([^}]+)\}", source)
    if not listed:
        sys.exit("theme.slint has no HighlightName")
    return [name.strip() for name in listed[1].split(",") if name.strip()]


def rgba(text: str) -> tuple[float, ...]:
    digits = text.lstrip("#")
    parts = [int(digits[i : i + 2], 16) for i in range(0, len(digits), 2)]
    return (*parts[:3], parts[3] / 255 if len(parts) == 4 else 1.0)


def value(name: str, table: dict[str, str], theme: str, highlight: str) -> tuple[float, ...]:
    """Walk a token's `a ? b : c` chain for one theme and highlight."""
    expr = table[name]
    while True:
        expr = expr.strip()
        if expr.startswith("(") and expr.endswith(")"):
            expr = expr[1:-1]
            continue
        cond = re.match(r"self\.(black|own|highlight-name == HighlightName\.(\w+))\s*\?\s*", expr)
        if not cond:
            break
        holds = (
            theme == "black" if cond[1] == "black"
            else highlight == "own" if cond[1] == "own"
            else highlight == cond[2]
        )
        rest, depth, seen = expr[cond.end() :], 0, 0
        for at, char in enumerate(rest):
            depth += (char == "(") - (char == ")")
            seen += char == "?" and depth == 0
            if char == ":" and depth == 0:
                if seen == 0:
                    break
                seen -= 1
        else:
            sys.exit(f"{name}: cannot read {table[name]!r}")
        expr = rest[:at] if holds else rest[at + 1 :]
    faded = re.fullmatch(r"self\.([\w-]+)\.with-alpha\(([\d.]+)\)", expr)
    if faded:
        return (*value(faded[1], table, theme, highlight)[:3], float(faded[2]))
    if expr.startswith("self."):
        return value(expr[5:], table, theme, highlight)
    if not re.fullmatch(r"#(?:[0-9A-Fa-f]{6}|[0-9A-Fa-f]{8})", expr):
        sys.exit(f"{name}: cannot read {expr!r}")
    return rgba(expr)


def over(top: tuple[float, ...], ground: tuple[float, ...]) -> tuple[float, ...]:
    alpha = top[3]
    return (*(top[i] * alpha + ground[i] * (1 - alpha) for i in range(3)), 1.0)


def luminance(color: tuple[float, ...]) -> float:
    def linear(channel: float) -> float:
        channel /= 255
        return channel / 12.92 if channel <= 0.04045 else ((channel + 0.055) / 1.055) ** 2.4

    red, green, blue = (linear(c) for c in color[:3])
    return 0.2126 * red + 0.7152 * green + 0.0722 * blue


def contrast(a: tuple[float, ...], b: tuple[float, ...]) -> float:
    high, low = sorted((luminance(a), luminance(b)), reverse=True)
    return (high + 0.05) / (low + 0.05)


# (what is drawn, the token over the ground it sits on or None, least)
GROUNDS = ("ground", "surface", "raised")
PAIRS = (
    [(ink, None, on, 4.5) for ink in ("strong", "text", "text-dim", "text-faint") for on in GROUNDS]
    + [("text-dim", None, "bar", 4.5), ("text-faint", None, "bar", 4.5), ("code", None, "ground", 4.5), ("gold", None, "ground", 4.5)]
    + [(ink, None, on, 4.5) for ink in ("live", "caution", "danger") for on in ("ground", "surface")]
    + [
        ("strong", "highlight-soft", "ground", 4.5),
        ("text", "bubble-own", "ground", 4.5),
        ("highlight-text", None, "ground", 4.5),
        ("highlight-text", None, "surface", 4.5),
        ("highlight-text", "highlight-soft", "ground", 4.5),
        ("on-highlight", None, "highlight", 4.5),
        ("on-danger", None, "danger-fill", 4.5),
        ("danger", "danger-soft", "ground", 3.0),
        ("edge", None, "ground", 3.0),
        ("edge", None, "surface", 3.0),
        ("highlight-text", None, "raised", 3.0),
        ("highlight-text", None, "bar", 3.0),
    ]
)


def main() -> int:
    source = THEME.read_text(encoding="utf-8")
    table = tokens(source)
    verbose = "-v" in sys.argv[1:]
    failed = measured = 0
    for theme in THEMES:
        for highlight in highlights(source):
            for ink, tint, on, least in PAIRS:
                ground = value(on, table, theme, highlight)
                if tint:
                    ground = over(value(tint, table, theme, highlight), ground)
                got = contrast(value(ink, table, theme, highlight), ground)
                measured += 1
                low = round(got, 2) < least
                failed += low
                if low or verbose:
                    where = f"{tint} over {on}" if tint else on
                    print(f"{'LOW ' if low else 'ok  '}{theme}/{highlight}: {ink} on {where} {got:.2f} (needs {least})")
    print(f"{measured} pairs, {failed} under what they need")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
