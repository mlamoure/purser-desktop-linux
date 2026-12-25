#!/usr/bin/env python3
"""Review captures (DESIGN.md §11): the app and the web app side by side on one synthetic household.

  python3 tests/desktop/review/up.py --server-repo ../purser      # build, server, desktop, sign in
  python3 tests/desktop/review/drive.py names                     # then walk the app (drive.py)
  uv run --with playwright python tests/desktop/review/web.py     # the web's pages, same ledger
  python3 tests/desktop/review/up.py --role off                   # this device without the role
  python3 tests/desktop/review/up.py --down                       # remove the containers

Starts the suite's server with the review ledger (SUITE_SEED_PROFILE=review: a 3,000-row checking
account with a positive balance), adds the household of review/household.py, starts one desktop
container (Sway, or `--desktop hyprland` for the Omarchy theme and its monospace font), signs the
app in through the suite's own checks and leaves everything running. `--server-repo` is a checkout
of the Purser server matching the server image (SUITE_PURSER_IMAGE to review an unreleased one);
its README-screenshot script supplies the household. Screenshots go to
tests/desktop/out/review/<desktop>/shots/. One review environment per checkout; several checkouts
can each run their own at once.
"""
from __future__ import annotations

import argparse
import os
import runpy
import shutil
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
os.environ.setdefault("SUITE_SEED_PROFILE", "review")
sys.path.insert(0, str(HERE.parent))
argv, sys.argv = sys.argv[1:], sys.argv[:1]
import suite  # noqa: E402

DESKTOPS = ["sway", "hyprland"]


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--desktop", choices=DESKTOPS, default="sway")
    ap.add_argument("--server-repo", help="a checkout of the Purser server at the image's version")
    ap.add_argument("--skip-build", action="store_true", help="use the images and the binary as they are")
    ap.add_argument("--down", action="store_true", help="remove this checkout's review containers")
    ap.add_argument("--role", choices=["on", "off"],
                    help="in the running environment: whether its sign-ins may use the person's role")
    args = ap.parse_args(argv)
    if args.role:
        suite.device_role(args.role == "on")
        return 0
    if args.down:
        suite.rm(*(f"{suite.INSTANCE}-{d}" for d in DESKTOPS))
        suite.server_down()
        return 0
    if not args.server_repo or not (Path(args.server_repo) / "tests/e2e/readme_screenshots.py").exists():
        ap.error("--server-repo must be a checkout of the Purser server (tests/e2e/readme_screenshots.py)")
    if args.skip_build:
        app_dir = suite.ROOT / "target" / "arch" / "release"
    else:
        suite.build_images(False)
        app_dir = suite.build_app("release")
    suite.rm(*(f"{suite.INSTANCE}-{d}" for d in DESKTOPS))
    run = suite.OUT / "review"
    shutil.rmtree(run, ignore_errors=True)
    run.mkdir(parents=True)
    link = suite.server_up(run)
    profile = runpy.run_path(str(suite.SUITE / "server" / "seed.py"))["PROFILES"][suite.SEED_PROFILE]
    rows = profile["rows"] + (1 if profile["opening"] else 0)
    result = suite.desktop_run(args.desktop, run, link, app_dir, "igpu", "chrome,connect,signin", keep=True,
                               env={"SUITE_ROWS": str(rows)})
    failed = [n for n, c in result.get("checks", {}).items() if c.get("status") not in ("pass", "skip", "info")]
    if result.get("error") or failed:
        print(f"the desktop did not come up signed in: {result.get('error') or failed}; see {run / args.desktop}")
        return 1
    port = suite.out_text("port", suite.PURSER, "8000/tcp").splitlines()[0]
    subprocess.run([sys.executable, str(HERE / "household.py"), suite.PURSER, f"http://{port}",
                    "--server-repo", args.server_repo], check=True)
    subprocess.run([sys.executable, str(HERE / "drive.py"), "launch", "sleep:3", "shot:start"], check=True)
    print(f"\nReady. The web app: http://{port} ({suite.SUITE / 'server' / 'seed.py'} has the sign-in).\n"
          f"Walk the app: python3 tests/desktop/review/drive.py names\n"
          f"Screenshots: {run / args.desktop / 'shots'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
