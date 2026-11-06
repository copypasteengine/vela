#!/usr/bin/env python3
"""Use Ubuntu's HTTPS archive for all Azure mirror entries on CI runners."""

from pathlib import Path
import re


def update_sources(root: Path) -> int:
    paths = [root / "sources.list"]
    for pattern in ("*.list", "*.sources"):
        paths.extend(sorted((root / "sources.list.d").glob(pattern)))
    changed = 0
    for path in paths:
        if not path.is_file():
            continue
        original = path.read_text()
        updated = re.sub(
            r"https?://azure\.archive\.ubuntu\.com/ubuntu(?=[/\s]|$)",
            "https://archive.ubuntu.com/ubuntu",
            original,
        )
        if updated != original:
            path.write_text(updated)
            print(f"Updated Ubuntu mirror in {path}")
            changed += 1
    return changed


if __name__ == "__main__":
    print(f"Updated {update_sources(Path('/etc/apt'))} APT source files")
