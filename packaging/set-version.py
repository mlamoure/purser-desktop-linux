#!/usr/bin/env python3
"""Sets the app's version everywhere it is written, for a release (DESIGN.md §12):

    packaging/set-version.py 2026.12.6            # dated today
    packaging/set-version.py 2026.12.6 2026-12-20

The version is the server's CalVer (YYYY.M.PATCH) of the server release this app release supports,
released the same day. It updates the workspace version in Cargo.toml and Cargo.lock, the AUR
PKGBUILD (pkgrel back to 1) and .SRCINFO, and adds a <release> to the AppStream metainfo. The
release crate's tests (release/tests/packaging.rs) fail when these disagree.
"""

from __future__ import annotations

import datetime as dt
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CALVER = re.compile(r"^[1-9]\d{3}\.(?:[1-9]|1[0-2])\.(?:0|[1-9]\d*)$")


def workspace_crates() -> list[str]:
    """The workspace members whose version is the workspace version."""
    cargo = (ROOT / "Cargo.toml").read_text()
    members = re.search(r"members\s*=\s*\[([^\]]*)\]", cargo).group(1)
    names = []
    for m in re.findall(r'"([^"]+)"', members):
        text = (ROOT / m / "Cargo.toml").read_text()
        if re.search(r"^version\.workspace\s*=\s*true", text, re.M):
            names.append(re.search(r'^name\s*=\s*"([^"]+)"', text, re.M).group(1))
    return names


def sub_once(pattern: str, repl: str, text: str, what: str, flags: int = re.M) -> str:
    new, n = re.subn(pattern, repl, text, count=1, flags=flags)
    if n != 1:
        raise SystemExit(f"could not update {what}")
    return new


def main() -> int:
    if len(sys.argv) not in (2, 3) or not CALVER.match(sys.argv[1]):
        print(__doc__, file=sys.stderr)
        return 2
    version = sys.argv[1]
    date = sys.argv[2] if len(sys.argv) == 3 else dt.date.today().isoformat()
    dt.date.fromisoformat(date)

    cargo = ROOT / "Cargo.toml"
    cargo.write_text(sub_once(r'(\[workspace\.package\][^\[]*?^version\s*=\s*)"[^"]*"',
                              rf'\g<1>"{version}"', cargo.read_text(), "Cargo.toml",
                              re.M | re.S))

    lock = ROOT / "Cargo.lock"
    text = lock.read_text()
    for name in workspace_crates():
        text = sub_once(rf'(\[\[package\]\]\nname = "{re.escape(name)}"\nversion = )"[^"]*"',
                        rf'\g<1>"{version}"', text, f"Cargo.lock ({name})")
    lock.write_text(text)

    pkgbuild = ROOT / "packaging/aur/PKGBUILD"
    text = sub_once(r"^pkgver=.*$", f"pkgver={version}", pkgbuild.read_text(), "PKGBUILD pkgver")
    pkgbuild.write_text(sub_once(r"^pkgrel=.*$", "pkgrel=1", text, "PKGBUILD pkgrel"))

    srcinfo = ROOT / "packaging/aur/.SRCINFO"
    text = srcinfo.read_text()
    old = re.search(r"^\tpkgver = (.*)$", text, re.M).group(1)
    text = text.replace(old, version)
    srcinfo.write_text(sub_once(r"^\tpkgrel = .*$", "\tpkgrel = 1", text, ".SRCINFO pkgrel"))

    metainfo = next((ROOT / "packaging/linux").glob("*.metainfo.xml"))
    text = metainfo.read_text()
    if f'<release version="{version}"' not in text:
        entry = (f'<release version="{version}" date="{date}">\n'
                 f'      <description>\n        <p>Supports Purser {version}.</p>\n'
                 f'      </description>\n    </release>\n    ')
        text = sub_once(r"(<releases>\n\s*)", rf"\g<1>{entry}", text, "metainfo releases")
        metainfo.write_text(text)

    print(f"version {version} ({date}): Cargo.toml, Cargo.lock, PKGBUILD, .SRCINFO, metainfo")
    return 0


if __name__ == "__main__":
    sys.exit(main())
