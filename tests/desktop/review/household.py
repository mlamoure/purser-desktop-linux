#!/usr/bin/env python3
"""Review captures (DESIGN.md §11): a synthetic household on top of the suite's review ledger.

The server's own demo data (`purser seed-demo`) and the data its README screenshots use
(`tests/e2e/readme_screenshots.py` in the server repository): schedules, a detected subscription,
a brokerage account, a house and its mortgage, a stock plan with vests, Needs attention items,
recommended matches whose amounts differ from their schedules, voided rows, a schedule named only by
its memo, a planned transfer whose other account has a feed, a deleted rule without its category and
an answered agent request. review/up.py runs this; everything is synthetic.

  household.py <purser container> <base url> --server-repo PATH [stage ...]
"""
import os, subprocess, sys, types, runpy
from datetime import date as Day, timedelta
from decimal import Decimal

container, base = sys.argv[1], sys.argv[2]
rest = sys.argv[3:]
if "--server-repo" not in rest:
    sys.exit("household.py needs --server-repo PATH (a checkout of the Purser server at the image's version)")
server_repo = rest.pop(rest.index("--server-repo") + 1)
rest.remove("--server-repo")
stages = rest or ["demo", "seed", "attention", "matches", "names", "agent"]
HERE = os.path.dirname(os.path.abspath(__file__))
os.environ["PURSER_SHOTS_URL"] = base
for name in ("PIL", "PIL.Image", "playwright", "playwright.sync_api"):
    if name not in sys.modules:
        m = types.ModuleType(name)
        for attr in ("Image", "Browser", "BrowserContext", "Page", "Route", "expect", "sync_playwright"):
            setattr(m, attr, object)
        sys.modules[name] = m
sys.path.insert(0, os.path.join(server_repo, "tests", "e2e"))
import readme_screenshots as rs  # noqa: E402

suite = runpy.run_path(os.path.join(HERE, "..", "server", "seed.py"))
rs.ADMIN = {"email": suite["ADMIN_EMAIL"], "password": suite["ADMIN_PASSWORD"], "display_name": suite["ADMIN_NAME"]}

if "demo" in stages:
    print(subprocess.run(["docker", "exec", container, "purser", "seed-demo", "--force"], capture_output=True,
                         text=True))

session = rs.Client()
session.json("POST", "/auth/login", {k: rs.ADMIN[k] for k in ("email", "password")})
if "seed" in stages:
    accounts = session.json("GET", "/accounts")
    today = session.json("GET", "/clock")
    for schedule in rs.SCHEDULES:
        session.json("POST", "/schedules", {**schedule, "dtstart": today["ledger_today"]})
    ledger_day = Day.fromisoformat(today["ledger_today"])
    newest = ledger_day.replace(day=rs.SUBSCRIPTION_DAY)
    if newest > ledger_day:
        newest = rs.add_months(newest, -1)
    for back in range(rs.SUBSCRIPTION_CHARGES - 1, -1, -1):
        session.json("POST", "/transactions", {
            "account": "liabilities.card", "category": "expenses.services.subscriptions", "amount": "-11.99",
            "date": rs.add_months(newest, -back).isoformat(), "payee": rs.SUBSCRIPTION_PAYEE,
            "memo": "SPOTIFY USA", "status": "posted"})
    session.json("POST", "/schedules/detect")
    found = session.json("GET", "/suggestions?kind=schedule&status=open")
    keep = 0
    for suggestion in found:
        payee = suggestion["draft"].get("payee")
        print("suggestion", payee)
        if payee != rs.SUBSCRIPTION_PAYEE:
            keep += 1
            if keep > 2:  # leave a couple more open than the README does: the page is under review
                session.json("POST", f"/suggestions/{suggestion['id']}/decide", {"decision": "reject"})
    checking = next(a for a in accounts if a["path"] == "assets.checking")
    account = session.json("GET", f"/accounts/{checking['id']}")
    session.json("POST", f"/accounts/{checking['id']}/reconcile", {
        "as_of": today["ledger_today"], "statement_balance": str(Decimal(account["balance"]) - Decimal("4.17"))})
    rs.seed_investments_and_property(session, ledger_day)
    # Favorites (server #1580): one that is not first in its group already, one in a sub-group.
    for a in session.json("GET", "/accounts"):
        if a["path"] in ("assets.savings", "assets.stock_plan") and "favorite_at" in a:
            session.json("PATCH", f"/accounts/{a['id']}", {"favorite": True})
    session.json("POST", "/transactions", {**rs.HAND_ENTRY, "date": today["ledger_today"]})
    minted = session.json("POST", "/tokens", {"name": "Budget Assistant", "scopes": ["read"]})
    session.json("POST", "/tokens", {"name": "Household dashboard", "scopes": ["read"]})
    agent = rs.mcp_agent(str(minted["token"]), "budget-assistant")
    rs.call_tool(agent, "search_transactions", {"account": "assets.checking"})
    rs.call_tool(agent, "search_transactions", {"account": "assets.checking", "withhold": ["payee", "description", "amount"]})
    print("seed done")
if "attention" in stages:
    try:
        rs.seed_attention()
    except AssertionError as exc:
        print("attention summary differs:", str(exc)[:600])
    print("attention done")
if "matches" in stages:
    # Recommended matches whose bank rows differ from their schedules, one for each way the
    # difference is placed (purser#1573): on a line, on an added line, asked, with no split, and none.
    # Then a row voided with a note and one without (purser#1574).
    today = Day.fromisoformat(session.json("GET", "/clock")["ledger_today"])
    paycheck = [{"category": "income.salary", "amount": "5000.00"},
                {"category": "expenses.government.taxes", "amount": "-1250.00"},
                {"category": "expenses.insurance.health", "amount": "-150.00"},
                {"category": "[assets.savings]", "amount": "-400.00"}]
    planned = [
        ("Payroll", "Example Payroll", "3200.00", "3194.78", paycheck, {}),
        ("Studio rent", "Alder Studio Rentals", "-900.00", "-912.50",
         [{"category": "expenses.housing.rent", "amount": "-780.00"},
          {"category": "expenses.utilities.electric_gas", "amount": "-120.00"}],
         {"on_difference": "category", "difference_target": "expenses.fees.other"}),
        ("Consulting", "Example Consulting", "1500.00", "1512.00",
         [{"category": "income.salary", "amount": "1700.00"},
          {"category": "expenses.government.taxes", "amount": "-200.00"}], {"on_difference": "ask"}),
        ("Music lessons", "Birch Music School", "-85.00", "-92.00", [], {}),
        # The amounts agree and the payees do not: a match with no difference.
        ("Workshop", "Cedar Workshops", "-64.00", "-64.00",
         [{"category": "expenses.education", "amount": "-40.00"},
          {"category": "expenses.shopping.books", "amount": "-24.00"}], {}),
    ]
    for name, payee, amount, _, lines, rule in planned:
        session.json("POST", "/schedules", {
            "account": "assets.checking", "name": name, "payee": payee, "amount": amount,
            "category": lines[0]["category"] if lines else "expenses.education", "rrule": "FREQ=MONTHLY", "dtstart": (today + timedelta(days=1)).isoformat(),
            "lines": lines, **rule})
    rs.csv_rows(session, "assets.checking", [(today, "CDR 0042" if name == "Workshop" else payee, bank)
                                                 for name, payee, _, bank, _, _ in planned]
                + [(today, "Example Bank Notice", "-31.00"), (today, "Example Bank Test", "-1.00")])
    session.json("POST", "/matching/run")
    for found in session.json("GET", "/matching/proposed"):
        print("proposed", found["schedule_name"], found["variance"], len(found["recorded_lines"]), found["asks_first"])
    for payee, body in (("Example Bank Notice", {"note": "The bank listed it for information only"}),
                        ("Example Bank Test", {})):
        row = next(t for t in session.json("GET", "/transactions?account=assets.checking&limit=50")["items"]
                   if t["payee"] == payee or (t["description"] or "").startswith(payee))
        session.json("POST", f"/transactions/{row['id']}/void", body)
    print("matches done")
if "names" in stages:
    # Server #1609: a schedule with a memo and no payee (its stored name is the memo), a transfer
    # planned from an account with no feed to one with a feed (with bank rows that may be it), and a
    # deleted rule whose category was deleted since.
    today = Day.fromisoformat(session.json("GET", "/clock")["ledger_today"])
    session.json("POST", "/schedules", {
        "account": "assets.checking", "memo": "Family plan", "amount": "-60.00", "amount_type": "fixed",
        "category": "expenses.education", "rrule": "FREQ=MONTHLY", "dtstart": (today + timedelta(days=4)).isoformat()})
    fed = session.json("POST", "/accounts", {"name": "Joint Checking", "type": "checking", "path": "assets.joint_checking"})
    # A bank feed without a bank: the API makes one only from a provider's token.
    subprocess.run(["docker", "exec", container.replace("-purser", "-db"), "psql", "-U", "purser", "-d", "purser", "-v", "ON_ERROR_STOP=1", "-c",
                    "WITH c AS (INSERT INTO connections (last_fetch_at, backfill_complete) VALUES (now(), true) RETURNING id) "
                    f"UPDATE accounts SET connection_id = c.id FROM c WHERE accounts.id = '{fed['id']}'"], check=True, capture_output=True)
    session.json("POST", "/schedules", {
        "account": "assets.savings", "counterparty_account": fed["path"], "memo": "Rent pot", "amount": "-250.00",
        "amount_type": "fixed", "rrule": "FREQ=MONTHLY", "dtstart": (today + timedelta(days=1)).isoformat(),
        "autopost_policy": "wait_for_match"})
    rs.csv_rows(session, fed["path"], [(today - timedelta(days=2), "Online transfer", "249.00"),
                                       (today - timedelta(days=5), "Example Deposit", "251.50")])
    gone = session.json("POST", "/categories", {"name": "Old hobby", "path": "expenses.old_hobby", "type": "category_expense"})
    rule = session.json("POST", "/rules", {"type": "categorize", "match_field": "payee", "match_mode": "contains",
                                           "match_text": "Example Hobby Shop", "category_id": gone["id"]})
    session.json("DELETE", f"/rules/{rule['id']}")
    session.json("DELETE", f"/categories/{gone['id']}")
    print("names done")
if "agent" in stages:
    rs.seed_agent_request()
    print("agent done")
for a in session.json("GET", "/accounts"):
    if not a["path"].startswith(("expenses", "income")):
        print(a["path"], "|", a["name"], "|", a.get("type"), "|", a.get("balance"))
