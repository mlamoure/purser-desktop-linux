#!/usr/bin/env python3
"""Review captures (DESIGN.md §11): the web app's pages on the same ledger, for side by side.

  uv run --with playwright python tests/desktop/review/web.py [name ...]

Writes tests/desktop/out/review/web/<name>.png (the viewport) and <name>-full.png (the whole
page) at 1600 x 1000. Needs a Chromium that Playwright can start (`playwright install chromium`).
"""
import json, runpy, sys, os
from pathlib import Path
from playwright.sync_api import sync_playwright
HERE = Path(__file__).resolve().parent
seed = runpy.run_path(str(HERE.parent / "server" / "seed.py"))
import subprocess
sys.path.insert(0, str(HERE.parent))
sys.argv, only = sys.argv[:1], set(sys.argv[1:])
import suite
port = subprocess.run(["docker", "port", suite.PURSER, "8000/tcp"], capture_output=True, text=True).stdout.strip()
if not port:
    sys.exit("no review server is running for this checkout: run tests/desktop/review/up.py first")
url, out = "http://" + port.splitlines()[0], suite.OUT / "review" / "web"
out.mkdir(parents=True, exist_ok=True)
with sync_playwright() as p:
    try:
        b = p.chromium.launch()
    except Exception:  # Playwright's own browser revision is not installed: use one that is
        shell = sorted(Path.home().glob(".cache/ms-playwright/chromium_headless_shell-*/*/chrome-headless-shell"))[-1]
        b = p.chromium.launch(executable_path=str(shell))
    c = b.new_context(viewport={"width": 1600, "height": 1000})
    c.route("**/*", lambda r: r.continue_() if r.request.url.startswith(url + "/") else r.abort())
    assert c.request.post(url + "/auth/login", data=dict(email=seed["ADMIN_EMAIL"], password=seed["ADMIN_PASSWORD"])).ok
    accounts = {a["path"]: a["id"] for a in c.request.get(url + "/accounts").json()}
    acct = lambda path: "accounts/" + accounts[path]
    pages = [
        ("overview", ""), ("attention", "needs-attention"), ("accounts", "accounts"),
        ("acct-checking", acct("assets.checking")), ("acct-everyday", acct("assets.everyday_checking")),
        ("acct-card", acct("liabilities.card")), ("acct-brokerage", acct("assets.brokerage")),
        ("acct-stockplan", acct("assets.stock_plan")), ("acct-mortgage", acct("liabilities.mortgage")),
        ("acct-home", acct("assets.home")), ("holding", acct("assets.stock_plan") + "/holdings/EXCO"),
        ("investments", "investments"), ("inv-performance", "investments?tab=performance"),
        ("inv-allocation", "investments?tab=allocation"), ("inv-tax", "investments?tab=tax"),
        ("transactions", "transactions"), ("spending", "spending"), ("bills", "schedules"), ("budgets", "budgets"),
        ("import", "import"), ("settings", "settings"), ("set-general", "settings/general"),
        ("set-connections", "settings/connections"), ("set-categories", "settings/categories"),
        ("set-ai", "settings/categories/ai"), ("set-rules", "settings/rules"), ("set-rules-transfers", "settings/rules/transfers"),
        ("set-market", "settings/market-data"), ("set-agents", "settings/agents"), ("set-devices", "settings/agents/devices"),
        ("set-events", "settings/agents/events"), ("set-askbefore", "settings/agents/ask-before"),
        ("set-uiint", "settings/agents/ui-integration"), ("set-account", "settings/account"),
        ("set-security", "settings/security"), ("set-users", "settings/users"), ("set-audit", "settings/audit"),
    ]
    v = c.new_page()
    for name, path in pages:
        if only and name not in only:
            continue
        v.goto(url + "/#/" + path)
        v.wait_for_timeout(5000 if name == "overview" else 1800)
        v.screenshot(path=str(out / f"{name}.png"))
        v.screenshot(path=str(out / f"{name}-full.png"), full_page=True)
        print(name, v.url.replace(url, ""), v.title())
    b.close()
