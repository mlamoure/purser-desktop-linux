"""The licence's `Required Notice:` line reaches everyone who gets the app.

PolyForm Noncommercial obliges whoever passes the software on to keep every line that begins
`Required Notice:`. It heads LICENSE, which packaging/linux/install.sh puts in both packages
(Flatpak and AUR).

    python3 -m unittest discover -s tests/packaging
"""

from __future__ import annotations

import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NOTICE = "Required Notice: Copyright (c) 2026 Mike Lamoureux"


class RequiredNotice(unittest.TestCase):
    def test_it_heads_the_licence_and_is_in_the_readme(self) -> None:
        licence = (ROOT / "LICENSE").read_text()
        self.assertTrue(licence.startswith(f"{NOTICE}\n\n# PolyForm Noncommercial License 1.0.0\n"))
        self.assertIn(NOTICE, (ROOT / "README.md").read_text().splitlines())

    def test_the_packages_install_it(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            binary = Path(tmp) / "purser-desktop"
            binary.write_text("")
            subprocess.run([ROOT / "packaging/linux/install.sh", binary, f"{tmp}/root", "/usr"],
                           check=True)
            installed = list(Path(tmp, "root/usr/share/licenses").glob("*/LICENSE"))
            self.assertEqual([p.read_text().splitlines()[0] for p in installed], [NOTICE])


if __name__ == "__main__":
    unittest.main()
