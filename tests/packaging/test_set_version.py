"""packaging/set-version.py moves every package to the new version together.

    python3 -m unittest discover -s tests/packaging
"""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MEMBERS = re.findall(r'"([^"]+)"', re.search(r"members\s*=\s*\[([^\]]*)\]",
                                               (ROOT / "Cargo.toml").read_text()).group(1))
FILES = ["Cargo.toml", "Cargo.lock", *(f"{m}/Cargo.toml" for m in MEMBERS),
         "packaging/set-version.py", "packaging/aur/PKGBUILD", "packaging/aur/.SRCINFO",
         "packaging/linux/io.github.mlamoure.Purser.metainfo.xml"]


class SetVersion(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp())
        for f in FILES:
            (self.tmp / f).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / f, self.tmp / f)

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp)

    def run_script(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run([sys.executable, str(self.tmp / "packaging/set-version.py"), *args],
                              capture_output=True, text=True)

    def read(self, f: str) -> str:
        return (self.tmp / f).read_text()

    def test_bumps_every_file(self) -> None:
        (self.tmp / "packaging/aur/PKGBUILD").write_text(
            self.read("packaging/aur/PKGBUILD").replace("pkgrel=1", "pkgrel=3"))
        p = self.run_script("2027.1.2", "2027-01-08")
        self.assertEqual(p.returncode, 0, p.stderr)
        self.assertRegex(self.read("Cargo.toml"), r'(?m)^version = "2027\.1\.2"$')
        lock = self.read("Cargo.lock")
        self.assertIn('name = "purser-release"\nversion = "2027.1.2"', lock)
        self.assertIn('name = "purser-desktop"\nversion = "2027.1.2"', lock, "the app follows the workspace")
        for name, own in re.findall(r'name = "([^"]+)"\nversion = "([^"]+)"', (ROOT / "Cargo.lock").read_text()):
            if name.startswith("purser-") and name not in {"purser-release", "purser-desktop"}:
                self.assertIn(f'name = "{name}"\nversion = "{own}"', lock, "own-version crates untouched")
        pkgbuild = self.read("packaging/aur/PKGBUILD")
        self.assertIn("pkgver=2027.1.2\n", pkgbuild)
        self.assertIn("pkgrel=1\n", pkgbuild)
        srcinfo = self.read("packaging/aur/.SRCINFO")
        self.assertIn("\tpkgver = 2027.1.2\n", srcinfo)
        self.assertIn("v2027.1.2.tar.gz", srcinfo)
        old = re.search(r"^pkgver=(.*)$", (ROOT / "packaging/aur/PKGBUILD").read_text(), re.M).group(1)
        self.assertNotIn(old, srcinfo)
        meta = self.read("packaging/linux/io.github.mlamoure.Purser.metainfo.xml")
        releases = re.findall(r'<release version="([^"]+)" date="([^"]+)"', meta)
        self.assertEqual(releases[0], ("2027.1.2", "2027-01-08"), "newest release first")
        self.assertIn(("2026.12.5", "2026-12-13"), releases)

    def test_running_twice_adds_one_release(self) -> None:
        self.run_script("2027.1.2", "2027-01-08")
        self.run_script("2027.1.2", "2027-01-08")
        meta = self.read("packaging/linux/io.github.mlamoure.Purser.metainfo.xml")
        self.assertEqual(meta.count('<release version="2027.1.2"'), 1)

    def test_refuses_what_is_not_calver(self) -> None:
        before = {f: self.read(f) for f in FILES}
        for bad in ["2027.01.2", "2027.13.1", "1.2.3", "2027.1.2-rc1"]:
            self.assertEqual(self.run_script(bad).returncode, 2, bad)
        self.assertEqual(before, {f: self.read(f) for f in FILES})


if __name__ == "__main__":
    unittest.main()
