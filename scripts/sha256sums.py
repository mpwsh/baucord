#!/usr/bin/env python3
"""Writes a release's SHA256SUMS: one line per file, as `sha256sum` does.

    scripts/sha256sums.py DIR [OLD]

DIR holds the files just built. OLD is the release's present SHA256SUMS;
lines for files that are not in DIR are kept, so rebuilding one platform
does not lose the others. The app's updater reads the result
(crates/app-core/src/update.rs).
"""

import hashlib
import re
import sys
from pathlib import Path

LINE = re.compile(r"([0-9a-f]{64}) [ *](\S.*)")


def main(folder: str, old: str | None = None) -> None:
    sums: dict[str, str] = {}
    if old is not None:
        for line in Path(old).read_text(encoding="utf-8").splitlines():
            match = LINE.fullmatch(line)
            if match is None:
                sys.exit(f"{old}: not a checksum line: {line!r}")
            sums[match[2]] = match[1]
    for path in Path(folder).iterdir():
        if path.is_file():
            with path.open("rb") as file:
                sums[path.name] = hashlib.file_digest(file, "sha256").hexdigest()
    for name in sorted(sums):
        print(f"{sums[name]}  {name}")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    main(*sys.argv[1:])
