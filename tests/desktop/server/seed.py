#!/usr/bin/env python3
"""Seed the suite's Purser server with synthetic data at user scale.

Creates the first admin (from the setup code Purser prints to its log), an API
token for the stand-in OAuth proxy, and one 50,000-row checking account
imported from a generated QIF file (the newest week left uncleared).

Everything here is synthetic: example.com addresses, made-up payees, amounts
from a seeded random generator. Amounts are built as integer cents and written
as decimal strings; no float ever holds money.

Usage: seed.py --url http://127.0.0.1:18000 --setup-code CODE --out state/
Writes state/api-token (mode 600) and state/seed.json (what was created).
"""

from __future__ import annotations

import argparse
import datetime as dt
import http.cookiejar
import json
import os
import random
import sys
import time
import urllib.error
import urllib.request

ADMIN_EMAIL = "suite.admin@example.com"
ADMIN_NAME = "Suite Admin"
# Synthetic and local to a throwaway container; not a secret.
ADMIN_PASSWORD = "suite-only-password-0001"
BIG_ACCOUNT = "Everyday Checking"
ROWS = 50_000
TODAY = dt.date(2026, 12, 13)

PAYEES = [
    ("Northwind Grocers", "Groceries", (-1800, -21000)),
    ("Contoso Coffee", "Dining", (-350, -1400)),
    ("Fabrikam Fuel", "Auto:Fuel", (-2500, -9000)),
    ("Tailspin Transit", "Travel", (-275, -650)),
    ("Adventure Works Outfitters", "Shopping", (-1500, -24000)),
    ("Litware Books", "Shopping", (-899, -4500)),
    ("Proseware Pharmacy", "Health", (-600, -8500)),
    ("Wingtip Hardware", "Home", (-1200, -32000)),
    ("Blue Yonder Airlines", "Travel", (-15000, -68000)),
    ("Coho Vineyard", "Dining", (-2400, -16000)),
    ("Lucerne Utilities", "Utilities", (-6000, -21000)),
    ("Margie's Travel", "Travel", (-9000, -120000)),
    ("Alpine Ski House", "Recreation", (-4500, -38000)),
    ("Fourth Coffee", "Dining", (-425, -1200)),
    ("Graphic Design Institute", "Education", (-5000, -45000)),
]
INCOME = [
    ("Example Corp Payroll", "Salary", (310000, 345000)),
    ("Interest Credit", "Interest", (12, 950)),
]


def money(cents: int) -> str:
    """Integer cents to a decimal string, e.g. -1234 -> '-12.34'."""
    sign = "-" if cents < 0 else ""
    cents = abs(cents)
    return f"{sign}{cents // 100}.{cents % 100:02d}"


# The newest rows get one date each. Rows on the same date come back in the server's tie order
# (insert time, then a random id), which differs between seeded databases, so the rows the
# screenshots and the Orca checks show would differ between clones and runs.
DISTINCT_NEWEST = 120


# --profile review: a household-sized account for looking at screens (DESIGN.md §11, review
# captures): fewer rows, enough income that the balance stays positive, and an opening deposit.
PROFILES = {"": {"rows": ROWS, "income_share": 0.06, "opening": None},
            "review": {"rows": 3_000, "income_share": 0.105, "opening": "12000.00"}}


def build_qif(rows: int, rng: random.Random, income_share: float = 0.06,
              opening: str | None = None) -> tuple[str, dict]:
    """A bank QIF with `rows` transactions ending TODAY, the newest 7 uncleared; the newest
    DISTINCT_NEWEST on a date of their own, so the top of the register is the same everywhere."""
    days = 3650
    start = TODAY - dt.timedelta(days=days)
    older = days - DISTINCT_NEWEST
    dates = sorted(start + dt.timedelta(days=rng.randrange(older + 1))
                   for _ in range(rows - DISTINCT_NEWEST))
    dates += [TODAY - dt.timedelta(days=d) for d in range(DISTINCT_NEWEST - 1, -1, -1)]
    lines = ["!Type:Bank"]
    if opening:
        lines += [f"D{start.month}/{start.day}/{start.year}", f"T{opening}", "POpening balance", "N99999", "CX", "^"]
    uncleared = 0
    for i, day in enumerate(dates):
        if rng.random() < income_share:
            payee, category, (lo, hi) = rng.choice(INCOME)
        else:
            payee, category, (lo, hi) = rng.choice(PAYEES)
        cents = rng.randint(min(lo, hi), max(lo, hi))
        lines += [f"D{day.month}/{day.day}/{day.year}", f"T{money(cents)}", f"P{payee}"]
        lines.append(f"L{category}")
        lines.append(f"N{100000 + i}")
        if (TODAY - day).days <= 6:
            uncleared += 1  # no C line: not cleared
        else:
            lines.append("CX")
        lines.append("^")
    return "\n".join(lines) + "\n", {"rows": rows, "uncleared": uncleared,
                                      "first": dates[0].isoformat(), "last": dates[-1].isoformat()}


class Client:
    def __init__(self, base: str):
        self.base = base.rstrip("/")
        self.jar = http.cookiejar.CookieJar()
        self.opener = urllib.request.build_opener(urllib.request.HTTPCookieProcessor(self.jar))
        self.token: str | None = None

    def call(self, method: str, path: str, body: object | None = None, timeout: float = 600):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(self.base + path, data=data, method=method)
        req.add_header("Accept", "application/json")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        if self.token:
            req.add_header("Authorization", f"Bearer {self.token}")
        try:
            with self.opener.open(req, timeout=timeout) as resp:
                raw = resp.read()
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode(errors="replace")[:2000]
            raise SystemExit(f"{method} {path} -> {exc.code}: {detail}") from None


def wait_ready(client: Client, seconds: float = 120) -> None:
    deadline = time.monotonic() + seconds
    while True:
        try:
            client.call("GET", "/auth/setup/status", timeout=5)
            return
        except (OSError, SystemExit):
            if time.monotonic() > deadline:
                raise SystemExit("Purser did not become ready")
            time.sleep(1)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--url", required=True)
    ap.add_argument("--setup-code", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--rows", type=int)
    ap.add_argument("--profile", choices=sorted(PROFILES), default="")
    args = ap.parse_args()
    profile = PROFILES[args.profile]
    args.rows = args.rows or profile["rows"]

    client = Client(args.url)
    wait_ready(client)
    client.call("POST", "/auth/setup", {
        "setup_code": args.setup_code, "email": ADMIN_EMAIL,
        "password": ADMIN_PASSWORD, "display_name": ADMIN_NAME,
    })
    created = client.call("POST", "/tokens", {"name": "desktop-suite-oauth-stub",
                                               "scopes": ["read", "write"]})
    token = created.get("token") or created.get("raw") or created.get("secret")
    if not token:
        raise SystemExit(f"no token in POST /tokens answer: keys {sorted(created)}")
    client.token = token

    qif, meta = build_qif(args.rows, random.Random(20261213), profile["income_share"], profile["opening"])
    t0 = time.monotonic()
    result = client.call("POST", "/import/qif", {
        "content": qif,
        "date_format": "mdy",
        "account_map": {"__default__": {"create": {"name": BIG_ACCOUNT, "type": "checking"}}},
    })
    meta["import_seconds"] = round(time.monotonic() - t0, 1)
    meta["import_result"] = {k: v for k, v in (result or {}).items()
                             if isinstance(v, (int, str, bool))}

    accounts = client.call("GET", "/accounts")
    items = accounts if isinstance(accounts, list) else accounts.get("items", [])
    big = next((a for a in items if a.get("name") == BIG_ACCOUNT), None)
    if big is None:
        raise SystemExit(f"{BIG_ACCOUNT} not created; accounts: {[a.get('name') for a in items]}")
    page = client.call("GET", f"/transactions?account={big['id']}&status=pending&status=posted&status=expected&limit=1")
    meta["account_id"] = big["id"]
    meta["account_path"] = big.get("path")
    meta["server_total"] = page["total"]

    os.makedirs(args.out, exist_ok=True)
    tok_path = os.path.join(args.out, "api-token")
    fd = os.open(tok_path, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w") as fh:
        fh.write(token)
    with open(os.path.join(args.out, "seed.json"), "w") as fh:
        json.dump(meta, fh, indent=2)
    print(json.dumps(meta))
    return 0 if meta["server_total"] >= args.rows else 1


if __name__ == "__main__":
    sys.exit(main())
