"""The desktop suite's scripted agent: a stand-in for the person's own AI agent (issue #8).

It works the Purser UI queue exactly as an agent does, through the server's REST routes with its
own API token (the seeded synthetic token): list the queued requests, claim one, post activity,
change what a change request asks for, and answer. The app never talks to it; the app sees only
what the server says. Synthetic data only.

  agent = ScriptedAgent("http://suite-purser:8000", token)
  agent.run_once()   # answer everything queued; returns what it did
"""

from __future__ import annotations

import json
import urllib.error
import urllib.request

# The question's answer; the screen-reader check listens for these sentences.
ANSWER = ("You spent $412.38 at Northwind Grocers in November, $37.10 more than in October. "
          "The largest trip was $96.42 on November 22. Nothing looks unusual.")
SUFFIX = " (reviewed)"


class ScriptedAgent:
    def __init__(self, base: str, token: str):
        self.base = base.rstrip("/")
        self.token = token

    def call(self, method: str, path: str, body: dict | None = None):
        data = json.dumps(body).encode() if body is not None else None
        req = urllib.request.Request(self.base + path, data=data, method=method)
        req.add_header("Authorization", f"Bearer {self.token}")
        req.add_header("Accept", "application/json")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                raw = resp.read()
                return json.loads(raw) if raw else None
        except urllib.error.HTTPError as exc:
            raise RuntimeError(f"{method} {path} answered {exc.code}: {exc.read()[:400]!r}") from None

    def queued(self) -> list[dict]:
        return self.call("GET", "/agent-requests?status=queued&limit=50") or []

    def handle(self, item: dict) -> dict:
        thread = self.call("POST", f"/agent-requests/{item['id']}/claim")
        claim = thread["claim_id"]
        rid = thread["id"]
        self.call("POST", f"/agent-requests/{rid}/activity", {"claim_id": claim, "text": "Reading the register"})
        people = [e for e in thread["entries"] if e["kind"] in ("question", "reply")]
        mode = (people[-1].get("mode") if people else None) or thread["mode"]
        txs = [a["transaction_id"] for a in thread["anchors"] if a["kind"] == "transaction"]
        if mode == "change" and txs:
            tx = txs[0]
            current = self.call("GET", f"/transactions/{tx}")
            old = current.get("payee") or current.get("description") or ""
            # Toggle, so every run changes what the row shows (desktops share one server).
            new = old[: -len(SUFFIX)] if old.endswith(SUFFIX) else old + SUFFIX
            self.call("PATCH", f"/transactions/{tx}", {"payee": new})
            self.call("POST", f"/agent-requests/{rid}/answer", {
                "claim_id": claim,
                "text": f"Renamed the payee to **{new}**.",
                "refs": [{"kind": "transaction", "id": tx}],
                "changes": [{"kind": "transaction", "id": tx, "note": "Renamed the payee"}],
            })
            return {"id": rid, "mode": "change", "transaction": tx, "old": old, "new": new}
        self.call("POST", f"/agent-requests/{rid}/answer", {
            "claim_id": claim,
            "text": ANSWER,
            "refs": [{"kind": "transaction", "id": t} for t in txs[:1]],
            "suggested_change": "mark it reviewed",
        })
        return {"id": rid, "mode": "question"}

    def run_once(self) -> list[dict]:
        return [self.handle(item) for item in self.queued()]
