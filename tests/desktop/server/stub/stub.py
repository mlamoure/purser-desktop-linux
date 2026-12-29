"""OAuth + CA stand-in for the desktop suite, in front of the real Purser container.

It answers as Purser's #1330 (OAuth grants) and #1332 (Purser's own CA, the HTTPS port) do, until
the suite's Purser image has them (the image the suite pins predates both):

  https://purser.suite.test:8443          certificate from the suite's "Purser CA" (pinned by the
                                          app from the connection link); /control/swap-ca makes it
                                          present another CA (a reinstalled server)
  https://purser-public.suite.test:8444   certificate from a "public" CA the desktops trust

  GET  /.well-known/oauth-authorization-server   RFC 8414 metadata; issuer = the address used
  GET  /oauth/authorize                           validates (client purser-linux, loopback
                                                  /callback, PKCE S256, state), keeps the request
                                                  in a cookie, sends the browser to /authorize
  GET  /authorize                                 Purser's sign-in: password, or "Sign in with
                                                  SSO" through a stand-in OIDC provider (/idp/...)
  GET/POST /authorize/consent                     "Purser for Linux on <device> will act as you"
  POST /oauth/token                               authorization_code; refresh_token with rotation
                                                  (a spent refresh token revokes the grant)
  POST /oauth/revoke                              RFC 7009
  anything else                                   proxied to Purser as the person (the session
                                                  their password sign-in opened; see PERSON),
                                                  for a request carrying a live access token
  GET  the chart reads (#1333)                    the app's synthetic chart reads (/charts, from
                                                  app/src/charts/synthetic) in place of Purser's
                                                  own, so every run draws the same figures; an
                                                  error of Purser's is passed on; each
                                                  forecast event with decision 379's payee,
                                                  schedule_id and occurrence_date (#1442)

  GET  /live (WebSocket upgrade)                  the live socket of purser #1331 (docs
                                                  reference/live.md): auth frame, ready,
                                                  subscribe / unsubscribe, snapshot / update /
                                                  unchanged, changed, auth_required (30 s) when a
                                                  refresh replaces the socket's token, 4401 when
                                                  the grant is revoked
  POST /_suite/notice                             the notice of a write made past the stub
  POST /_suite/write, /_suite/live, ...           the live check's controls (header
                                                  X-Suite-Control): a server-side write; drop the
                                                  sockets, refuse the upgrade, auth_required,
                                                  revoke; /_suite/attention seeds and removes
                                                  the Needs attention check's late bills;
                                                  /_suite/schedule, schedule-change and
                                                  schedules-cleanup serve the Bills check;
                                                  /_suite/split seeds and removes the split
                                                  card check's split row and moved occurrence;
                                                  /_suite/columns seeds and removes the
                                                  columns check's long-category, six-figure row;
                                                  /_suite/idle: the app's requests in flight
                                                  and how long none has been (#55)
  http://<stub>:8099/control/...                  the connect checks' controls: revoke,
                                                  expire-access, swap-ca, restore-ca, state

Passwords are checked with Purser's own POST /auth/login. Every step is a JSON line in
/evidence/stub.log, with each request the app made through the stub (`proxy`) and each read a
live subscription made (`live_read`) timed, so a slow live update shows what held the server. All names, keys and tokens are synthetic.
"""
import base64, concurrent.futures, datetime, hashlib, html, http.cookies, http.server, json, os, queue, secrets, select
import re, socket, ssl, struct, subprocess, threading, time
import urllib.error, urllib.parse, urllib.request

STATE = "/state"
EVIDENCE = os.environ.get("STUB_EVIDENCE", "/evidence")
UPSTREAM = os.environ.get("PURSER_UPSTREAM", "http://suite-purser:8000")
PURSER_VERSION = os.environ.get("PURSER_VERSION", "2026.12.5")
OLDEST_CLIENT = os.environ.get("PURSER_OLDEST_CLIENT_VERSION", "2026.12.4")
ACCESS_TTL = int(os.environ.get("STUB_ACCESS_TTL", "900"))
CLIENT_ID = "purser-linux"
IDP_USER, IDP_PASSWORD = "suite.admin@example.com", "suite-idp-password-0001"

LOCK = threading.RLock()  # log() takes it too, inside the token handlers
PENDING = {}    # request cookie -> authorize request
SESSIONS = {}   # browser session cookie -> email
CODES = {}      # code -> grant id
GRANTS = {}     # grant id -> {family, secret, revoked, device_name, ...}
ACCESS = {}     # access token -> (grant id, expiry)
CONTROL = {"swapped": False}
# The live check's control key, written to /state for the checks (the app never sends it).
CONTROL_KEY = secrets.token_urlsafe(24)
LIVE = {"refuse": False, "away": False, "writes": []}  # writes: the ids the live checks added, until cleanup
# The app's requests through the stub still running, and when the last one ended: the live
# check times its writes only once the server is idle (#55). Purser serves every request from one
# process, so a slow read the app made as a page opened (the transfer candidates take seconds on
# the 50,000-row account) holds back the live re-reads behind it.
INFLIGHT = {"count": 0, "last_end": time.time()}
ATTENTION = {"schedules": []}  # the attention check's one-time schedules, until its cleanup

CHARTS = os.environ.get("STUB_CHARTS", "/charts")
# The chart reads (purser #1333) and the synthetic answer for each, by path.
CHART_ROUTES = [
    (re.compile(r"^/accounts/([^/]+)/charts/balance$"), "balance.json"),
    (re.compile(r"^/charts/net-worth$"), "net-worth.json"),
    (re.compile(r"^/charts/spending$"), "spending.json"),
    (re.compile(r"^/budgets/([^/]+)/charts/actual$"), "budget.json"),
]


def chart_fixture(path):
    """The synthetic answer for a chart read, or None for any other path."""
    for pattern, name in CHART_ROUTES:
        m = pattern.match(path)
        if m:
            with open(os.path.join(CHARTS, name)) as fh:
                body = json.load(fh)
            if name == "balance.json":
                body["account_id"] = m.group(1)
                with_event_ids(body)
            return body
    return None


def chart_answer(target, status, ctype, data):
    """A read's answer, with a chart read's figures replaced by the synthetic ones: Purser's own
    follow the day the suite runs, and the checks and references need the same ones every run.
    Purser is still asked, and an error of its is passed on. An image that predates the route
    answers with its web app's page (an unknown GET path) or FastAPI's own 404."""
    if status == 200 or (status == 404 and data.strip() == b'{"detail":"Not Found"}'):
        path = urllib.parse.urlsplit(target).path
        fixture = chart_fixture(path)
        if fixture is not None:
            log("chart_fixture", path=path)
            return 200, "application/json", json.dumps(fixture).encode()
    return status, ctype, data


def with_event_ids(body):
    """Every forecast event carries the keys purser decision 379 (#1442) added to the balance
    chart read: `payee` (null on a transfer), `schedule_id` and `occurrence_date` (null on a
    one-off row). The suite's Purser image (2026.12.5) has no chart reads, so the stub answers
    with the app's synthetic read, which has them; an event without them reads as a one-off
    row named by its description."""
    for point in body.get("points", []):
        for event in point.get("events") or []:
            for key in ("payee", "schedule_id", "occurrence_date"):
                event.setdefault(key, None)
    return body


def log(step, **kw):
    with LOCK, open(os.path.join(EVIDENCE, "stub.log"), "a") as fh:
        fh.write(json.dumps({"t": round(time.time(), 3), "step": step, **kw}) + "\n")


# The Purser session the person's password sign-in opened (its cookie's value, which Purser
# also takes as a bearer token). The app's requests reach Purser as that person, as they do
# with #1330: only a person may ask the agent (issue #8), and an API token's reads of the agent
# queue would count as the agent being in touch. Single sign-on (the synthetic identity
# provider) has no Purser password, so it keeps the session the password sign-in opened.
PERSON = {"session": None}


def purser_login(email, password):
    req = urllib.request.Request(UPSTREAM + "/auth/login", method="POST",
                                 data=json.dumps({"email": email, "password": password}).encode(),
                                 headers={"Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=10) as resp:
            if resp.status != 200:
                return False
            for header in resp.headers.get_all("Set-Cookie") or []:
                name, _, rest = header.partition("=")
                if name.strip() == "purser_session":
                    PERSON["session"] = rest.split(";", 1)[0]
            return True
    except urllib.error.HTTPError:
        return False


def person_token():
    """The person's Purser session, else (before any password sign-in) the suite's API token."""
    return PERSON["session"] or api_token()


def loopback_ok(uri):
    """RFC 8252 7.3, as Purser checks it: http on 127.0.0.1 or [::1], any port, path /callback."""
    if "#" in uri:
        return False
    u = urllib.parse.urlsplit(uri)
    try:
        u.port
    except ValueError:
        return False
    return (u.scheme == "http" and u.hostname in ("127.0.0.1", "::1") and not u.username
            and not u.query and u.path == "/callback")


def s256(verifier):
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).rstrip(b"=").decode()


def page(title, body):
    return ("<!doctype html><meta charset=utf-8><title>%s</title><h1>%s</h1>%s"
            % (html.escape(title), html.escape(title), body))


def mint(gid):
    """A new access token (the grant's one access token, replaced) and refresh secret. Sockets
    opened with the replaced token are sent auth_required (30 s to send the new one), as
    #1330's in-place refresh does."""
    g = GRANTS[gid]
    replaced = [t for t, (owner, _) in ACCESS.items() if owner == gid]
    for tok in replaced:
        del ACCESS[tok]
    for sock in live_sockets():
        if sock.token in replaced:
            sock.require_auth()
    access = secrets.token_urlsafe(32)
    ACCESS[access] = (gid, time.time() + ACCESS_TTL)
    g["secret"] = secrets.token_urlsafe(24)
    g["mints"] += 1
    return {"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_TTL,
            "refresh_token": f"purser_rt_{g['family']}.{g['secret']}", "scope": "read write"}


def revoke(gid, reason):
    """End a grant: its tokens stop working and its live sockets close with 4401."""
    g = GRANTS.get(gid)
    if g and not g["revoked"]:
        g["revoked"] = reason
        tokens = [t for t, (owner, _) in ACCESS.items() if owner == gid]
        for tok in tokens:
            del ACCESS[tok]
        for sock in live_sockets():
            if sock.token in tokens:
                sock.close(4401)
        log("grant_revoked", grant=gid, reason=reason)


def token_valid(token):
    with LOCK:
        gid, exp = ACCESS.get(token, (None, 0))
        return gid is not None and exp > time.time() and not GRANTS[gid]["revoked"]


class Handler(http.server.BaseHTTPRequestHandler):
    server_version = "purser-suite-stub"
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def origin(self):
        return "https://" + (self.headers.get("Host") or f"purser.suite.test:{self.server.server_port}")

    def send(self, code, body=b"", ctype="application/json", headers=None):
        if isinstance(body, (dict, list)):
            body = json.dumps(body).encode()
        elif isinstance(body, str):
            body = body.encode()
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        for k, v in (headers or {}).items():
            self.send_header(k, v)
        self.end_headers()
        self.wfile.write(body)

    def redirect(self, location, cookies=None):
        headers = {"Location": location}
        self.send_response(303)
        self.send_header("Location", location)
        for c in cookies or []:
            self.send_header("Set-Cookie", c)
        self.send_header("Content-Length", "0")
        self.send_header("Cache-Control", "no-store")
        self.end_headers()

    def cookie(self, name):
        c = http.cookies.SimpleCookie(self.headers.get("Cookie", ""))
        return c[name].value if name in c else None

    def body(self):
        return self.rfile.read(int(self.headers.get("Content-Length") or 0))

    def form(self):
        values = {}
        for k, v in urllib.parse.parse_qsl(self.body().decode(), keep_blank_values=True):
            if k in values:
                return None  # a repeated parameter is refused
            values[k] = v
        return values

    def oauth_error(self, code, error, desc):
        log("oauth_error", error=error, description=desc)
        return self.send(code, {"error": error, "error_description": desc})

    # ---- GET -----------------------------------------------------------------------------------

    def parse_request(self):
        ok = super().parse_request()
        if ok and LIVE["away"] and not self.path.startswith("/_suite/"):
            self.close_connection = True  # nobody there: the request gets no answer
            return False
        return ok

    def control_ok(self):
        if self.headers.get("X-Suite-Control") != CONTROL_KEY:
            self.send(403, {"error": "control key"})
            return False
        return True

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        q = dict(urllib.parse.parse_qsl(url.query))
        if url.path == "/live" and "websocket" in self.headers.get("Upgrade", "").lower():
            self.close_connection = True
            if LIVE["refuse"]:
                # A reverse proxy that answers HTTP/1.1 without passing the upgrade on.
                log("live_refused")
                body = b'{"detail":"upgrade refused (suite proxy)"}'
                self.wfile.write(b"HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n"
                                 b"Content-Length: " + str(len(body)).encode() +
                                 b"\r\nConnection: close\r\n\r\n" + body)
                return
            return LiveSocket(self).serve()
        if url.path == "/auth/setup/status":
            # This suite always pairs with a seeded administrator and ledger.
            return self.send(200, {"setup_needed": False})
        if url.path == "/.well-known/oauth-authorization-server":
            base = self.origin()
            log("discovery", issuer=base)
            return self.send(200, {
                "issuer": base,
                "authorization_endpoint": base + "/oauth/authorize",
                "token_endpoint": base + "/oauth/token",
                "revocation_endpoint": base + "/oauth/revoke",
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
                "authorization_response_iss_parameter_supported": True,
                "purser_version": PURSER_VERSION,
                "purser_oldest_client_version": OLDEST_CLIENT,
            })
        if url.path == "/oauth/authorize":
            return self.authorize(q)
        if url.path == "/authorize":
            if self.cookie("purser_session") in SESSIONS:
                return self.redirect("/authorize/consent")
            pending = PENDING.get(self.cookie("purser_oauth_request") or "")
            if not pending:
                return self.send(400, page("No sign-in request", "<p>Start again from the app.</p>"),
                                 "text/html; charset=utf-8")
            log("sign_in_page")
            return self.send(200, page("Sign in to Purser",
                '<form method="post" action="/authorize/password" id="password">'
                '<label>Email <input name="email"></label>'
                '<label>Password <input name="password" type="password"></label>'
                "<button>Sign in</button></form>"
                '<p><a id="sso" href="/oidc/start">Sign in with SSO</a></p>'), "text/html; charset=utf-8")
        if url.path == "/oidc/start":
            state = secrets.token_urlsafe(12)
            log("oidc_start")
            return self.redirect("/idp/authorize?" + urllib.parse.urlencode({"state": state}),
                                 [f"purser_oidc_state={state}; Path=/; HttpOnly; Secure"])
        if url.path == "/idp/authorize":
            log("idp_page")
            hidden = f'<input type="hidden" name="state" value="{html.escape(q.get("state", ""))}">'
            return self.send(200, page("Synthetic identity provider",
                f'<form method="post" action="/idp/login" id="idp">{hidden}'
                '<label>Username <input name="username"></label>'
                '<label>Password <input name="password" type="password"></label>'
                "<button>Continue</button></form>"), "text/html; charset=utf-8")
        if url.path == "/oidc/callback":
            ok = q.get("code", "").startswith("idp-") and q.get("state") == self.cookie("purser_oidc_state")
            log("oidc_callback", accepted=ok)
            if not ok:
                return self.send(400, page("Single sign-on failed", ""), "text/html; charset=utf-8")
            sid = secrets.token_urlsafe(16)
            SESSIONS[sid] = IDP_USER
            return self.redirect("/authorize", [f"purser_session={sid}; Path=/; HttpOnly; Secure"])
        if url.path == "/authorize/consent":
            pending = PENDING.get(self.cookie("purser_oauth_request") or "")
            if not pending or self.cookie("purser_session") not in SESSIONS:
                return self.send(400, page("No sign-in request", ""), "text/html; charset=utf-8")
            line = f"Purser for Linux on {pending['device_name']} will act as you"
            log("consent_page", device_name=pending["device_name"])
            return self.send(200, page("Allow this device?",
                f"<p id=consent>{html.escape(line)}.</p>"
                '<form method="post" action="/authorize/consent" id="consent-form">'
                '<button name="allow" value="true">Allow</button>'
                '<button name="allow" value="false">Deny</button></form>'), "text/html; charset=utf-8")
        return self.proxy("GET")

    def authorize(self, q):
        raw = urllib.parse.parse_qs(urllib.parse.urlsplit(self.path).query)
        repeated = [k for k, v in raw.items() if len(v) > 1]
        redirect_uri = q.get("redirect_uri", "")
        log("authorize", client_id=q.get("client_id"), redirect_uri=redirect_uri,
            pkce=q.get("code_challenge_method"), device_name=q.get("device_name"),
            has_state=bool(q.get("state")))
        if q.get("client_id") != CLIENT_ID or "client_id" in repeated:
            return self.send(400, page("This sign-in link does not work", "<p>Unknown app.</p>"),
                             "text/html; charset=utf-8")
        if not loopback_ok(redirect_uri) or "redirect_uri" in repeated:
            return self.send(400, page("This sign-in link does not work", "<p>Bad return address.</p>"),
                             "text/html; charset=utf-8")
        back = {"iss": self.origin()}
        if q.get("state"):
            back["state"] = q["state"]

        def fail(error, desc):
            log("authorize_refused", error=error)
            sep = "?"
            return self.redirect(redirect_uri + sep + urllib.parse.urlencode(
                {"error": error, "error_description": desc, **back}))

        if repeated:
            return fail("invalid_request", "repeated parameter")
        if q.get("response_type") != "code":
            return fail("unsupported_response_type", "response_type must be code")
        if not q.get("state"):
            return fail("invalid_request", "state is required")
        if q.get("code_challenge_method") != "S256":
            return fail("invalid_request", "PKCE with code_challenge_method=S256 is required")
        if len(q.get("code_challenge", "")) != 43:
            return fail("invalid_request", "code_challenge must be a base64url SHA-256 digest")
        rid = secrets.token_urlsafe(16)
        PENDING[rid] = {"redirect_uri": redirect_uri, "state": q["state"],
                        "challenge": q["code_challenge"], "iss": back["iss"],
                        "device_name": " ".join((q.get("device_name") or "Unnamed device").split())[:100]}
        return self.redirect("/authorize", [f"purser_oauth_request={rid}; Path=/; HttpOnly; Secure"])

    # ---- POST ----------------------------------------------------------------------------------

    def do_PATCH(self):
        # The app's writes that are PATCHes (a schedule's amount from Needs attention, #10).
        return self.proxy("PATCH")

    def do_POST(self):
        url = urllib.parse.urlsplit(self.path)
        if url.path.startswith("/_suite/"):
            if not self.control_ok():
                return
            n = int(self.headers.get("Content-Length") or 0)
            body = json.loads(self.rfile.read(n) or b"{}")
            if url.path == "/_suite/write":
                return self.send(*suite_write(body))
            if url.path == "/_suite/live":
                return self.send(*suite_live(body))
            if url.path == "/_suite/notice":
                # A write made past the stub (the scripted agent's): its notice.
                threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
                return self.send(200, {})
            if url.path == "/_suite/writes":
                # The rows the live checks added to the shared seeded account and not yet removed.
                return self.send(200, {"count": len(LIVE["writes"])})
            if url.path == "/_suite/cleanup":
                return self.send(*suite_cleanup())
            if url.path == "/_suite/schedule":
                return self.send(*suite_schedule(body))
            if url.path == "/_suite/schedule-change":
                return self.send(*suite_schedule_change(body))
            if url.path == "/_suite/schedules-cleanup":
                return self.send(*suite_schedules_cleanup(body))
            if url.path == "/_suite/attention":
                return self.send(*suite_attention(body))
            if url.path == "/_suite/split":
                return self.send(*suite_split(body))
            if url.path == "/_suite/columns":
                return self.send(*suite_columns(body))
            if url.path == "/_suite/idle":
                with LOCK:
                    count, quiet = INFLIGHT["count"], time.time() - INFLIGHT["last_end"]
                return self.send(200, {"inflight": count, "quiet_s": round(0.0 if count else quiet, 3)})
            return self.send(404, {"error": "unknown control"})
        if url.path == "/authorize/password":
            f = self.form() or {}
            ok = purser_login(f.get("email", ""), f.get("password", ""))
            log("credentials", method="password", accepted=ok)
            if not ok:
                return self.send(401, page("Wrong email or password", ""), "text/html; charset=utf-8")
            sid = secrets.token_urlsafe(16)
            SESSIONS[sid] = f["email"]
            return self.redirect("/authorize/consent", [f"purser_session={sid}; Path=/; HttpOnly; Secure"])
        if url.path == "/idp/login":
            f = self.form() or {}
            ok = f.get("username") == IDP_USER and f.get("password") == IDP_PASSWORD
            log("credentials", method="oidc", accepted=ok)
            if not ok:
                return self.send(401, page("Wrong username or password", ""), "text/html; charset=utf-8")
            return self.redirect("/oidc/callback?" + urllib.parse.urlencode(
                {"code": "idp-" + secrets.token_urlsafe(8), "state": f.get("state", "")}))
        if url.path == "/authorize/consent":
            f = self.form() or {}
            rid = self.cookie("purser_oauth_request") or ""
            with LOCK:
                pending = PENDING.pop(rid, None)
            if not pending or self.cookie("purser_session") not in SESSIONS:
                return self.send(400, page("No sign-in request", ""), "text/html; charset=utf-8")
            back = {"state": pending["state"], "iss": pending["iss"]}
            if f.get("allow") != "true":
                log("consent", allowed=False)
                params = {"error": "access_denied", "error_description": "the person refused the sign-in", **back}
            else:
                gid = secrets.token_hex(6)
                code = secrets.token_urlsafe(32)
                with LOCK:
                    GRANTS[gid] = {"family": secrets.token_hex(8), "secret": None, "revoked": False,
                                   "activated": False, "device_name": pending["device_name"], "mints": 0,
                                   "redirect_uri": pending["redirect_uri"], "challenge": pending["challenge"],
                                   "code_expires": time.time() + 60, "email": SESSIONS[self.cookie("purser_session")]}
                    CODES[code] = gid
                log("consent", allowed=True, grant=gid, device_name=pending["device_name"])
                params = {"code": code, **back}
            return self.redirect(pending["redirect_uri"] + "?" + urllib.parse.urlencode(params),
                                 ["purser_oauth_request=; Path=/; Max-Age=0"])
        if url.path == "/oauth/token":
            return self.token()
        if url.path == "/oauth/revoke":
            f = self.form() or {}
            tok = f.get("token", "")
            gid = None
            if tok.startswith("purser_rt_"):
                fam = tok[len("purser_rt_"):].partition(".")[0]
                gid = next((k for k, g in GRANTS.items() if g["family"] == fam), None)
            else:
                gid = ACCESS.get(tok, (None, 0))[0]
            with LOCK:
                if gid:
                    revoke(gid, "client_revoke")
            log("revoke_endpoint", known=bool(gid))
            return self.send(200, b"", "text/plain")
        return self.proxy("POST")

    def do_PATCH(self):
        # The Bills & income page edits schedules and occurrences (PATCH), as the web app does.
        return self.proxy("PATCH")

    def do_PUT(self):
        # The register's split editor saves a split (PUT /transactions/{id}/split, #7).
        return self.proxy("PUT")

    def do_DELETE(self):
        # The register's split editor removes a split (DELETE /transactions/{id}/split, #7).
        return self.proxy("DELETE")

    def token(self):
        f = self.form()
        if f is None:
            return self.oauth_error(400, "invalid_request", "repeated parameter")
        if f.get("client_id") != CLIENT_ID:
            return self.oauth_error(401, "invalid_client", "unknown client_id")
        gt = f.get("grant_type")
        with LOCK:
            if gt == "authorization_code":
                gid = CODES.get(f.get("code", ""))
                g = GRANTS.get(gid) if gid else None
                checks = {
                    "code_known": g is not None,
                    "single_use": g is not None and not g["activated"],
                    "in_time": g is not None and g["code_expires"] > time.time(),
                    "redirect_uri_matches": g is not None and f.get("redirect_uri") == g["redirect_uri"],
                    "pkce_s256_verified": g is not None and s256(f.get("code_verifier", "")) == g["challenge"],
                }
                log("token_exchange", **checks)
                if g is not None and g["activated"]:
                    revoke(gid, "code_reuse")
                if not all(checks.values()):
                    return self.oauth_error(400, "invalid_grant", "the authorization code is invalid, expired or already used")
                g["activated"] = True
                return self.send(200, mint(gid))
            if gt == "refresh_token":
                tok = f.get("refresh_token", "")
                fam, _, secret = tok[len("purser_rt_"):].partition(".") if tok.startswith("purser_rt_") else ("", "", "")
                gid = next((k for k, g in GRANTS.items() if g["family"] == fam), None)
                g = GRANTS.get(gid) if gid else None
                if g is None:
                    log("refresh", outcome="unknown")
                    return self.oauth_error(400, "invalid_grant", "the refresh token is invalid, expired or revoked")
                if secret != g["secret"]:
                    log("refresh", outcome="reuse", grant=gid)
                    revoke(gid, "refresh_reuse")
                    return self.oauth_error(400, "invalid_grant", "the refresh token is invalid, expired or revoked")
                if g["revoked"]:
                    log("refresh", outcome="revoked", grant=gid)
                    return self.oauth_error(400, "invalid_grant", "the refresh token is invalid, expired or revoked")
                log("refresh", outcome="rotated", grant=gid)
                return self.send(200, mint(gid))
        return self.oauth_error(400, "unsupported_grant_type", "unsupported grant_type")

    # ---- proxy ---------------------------------------------------------------------------------

    def proxy(self, method):
        token = self.headers.get("Authorization", "").removeprefix("Bearer ").strip()
        valid = token_valid(token)
        body = self.body() if method in ("POST", "PATCH", "PUT") else None
        if not valid:
            log("proxy_refused", path=urllib.parse.urlsplit(self.path).path)
            return self.send(401, {"detail": "Not authenticated"}, headers={"WWW-Authenticate": "Bearer"})
        req = urllib.request.Request(UPSTREAM + self.path, data=body, method=method)
        req.add_header("Authorization", f"Bearer {person_token()}")
        req.add_header("Accept", "application/json")
        if body is not None:
            req.add_header("Content-Type", self.headers.get("Content-Type", "application/json"))
        # The server announces what a commit changed; a selection's total is a read sent as a POST.
        # So is a reconcile's dry run.
        read = self.path.startswith("/transactions/selection/totals") or (
            self.path.endswith("/reconcile") and b'"dry_run":true' in (body or b"").replace(b" ", b""))
        if method != "GET" and not read:
            threading.Timer(0.0, notify, ({"type": "changed", "bulk": True},)).start()
        started = time.time()
        with LOCK:
            INFLIGHT["count"] += 1
        try:
            # Generous: a cold server on a busy machine can take more than 30 s for a first read.
            with urllib.request.urlopen(req, timeout=120) as resp:
                status, data, ctype = resp.status, resp.read(), resp.headers.get("Content-Type", "application/json")
        except urllib.error.HTTPError as exc:
            status, data, ctype = exc.code, exc.read(), exc.headers.get("Content-Type", "application/json")
        finally:
            with LOCK:
                INFLIGHT["count"] -= 1
                INFLIGHT["last_end"] = time.time()
        log("proxy", method=method, path=self.path[:160], status=status, start=round(started, 3),
            seconds=round(time.time() - started, 3))
        if method == "GET":
            status, ctype, data = chart_answer(self.path, status, ctype, data)
        return self.send(status, data, ctype)


class Control(http.server.BaseHTTPRequestHandler):
    """The checks' controls (plain HTTP on the suite's private network)."""

    def log_message(self, fmt, *args):
        pass

    def reply(self, data):
        body = json.dumps(data).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        with LOCK:
            return self.reply({"swapped": CONTROL["swapped"], "grants": {
                k: {"revoked": g["revoked"], "mints": g["mints"], "device_name": g["device_name"],
                    "activated": g["activated"]} for k, g in GRANTS.items()}})

    def do_POST(self):
        action = self.path.rstrip("/").rsplit("/", 1)[-1]
        with LOCK:
            if action == "revoke":
                for gid in list(GRANTS):
                    revoke(gid, "revoked")
            elif action == "expire-access":
                ACCESS.clear()
            elif action == "swap-ca":
                CONTROL["swapped"] = True
            elif action == "restore-ca":
                CONTROL["swapped"] = False
        log("control", action=action)
        return self.do_GET()


def api_token():
    with open(os.path.join(STATE, "api-token")) as fh:
        return fh.read().strip()


def upstream(method, path, body=None, as_person=False):
    """A request to Purser: as the person (the live socket's reads, which the app's sign-in makes)
    or with the suite's API token (the checks' own writes)."""
    req = urllib.request.Request(UPSTREAM + path, method=method,
                                 data=json.dumps(body).encode() if body is not None else None)
    req.add_header("Authorization", f"Bearer {person_token() if as_person else api_token()}")
    req.add_header("Accept", "application/json")
    if body is not None:
        req.add_header("Content-Type", "application/json")
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            return resp.status, resp.headers.get("Content-Type", "application/json"), resp.read()
    except urllib.error.HTTPError as exc:
        return exc.code, exc.headers.get("Content-Type", "application/json"), exc.read()


# ---- the live socket (purser #1331) ------------------------------------------------------------

SOCKETS = set()
BURST_SECONDS = 0.3  # "Updates arrive about a third of a second after the change commits."
LIVE_RUNS = 4  # the server's MAX_RUNS: re-runs in flight at once
# Which reads a write re-runs, from the topics the server declares for each GET (`x-purser-live` in
# its openapi.json): a transaction's or a schedule's write every read but these, and the 30 s tick
# only those whose answer moves with time alone. Any other notice re-runs every read.
NOT_ROWS = re.compile(r"/(agent-requests|agent-requests/(?!.*/changes$).+|auth/.+|clock|config(/.+)?|events/.+"
                      r"|oauth/.+|plaid(/.+)?|prices(/.+)?|tokens|users|webhooks(/.+)?)")
ON_CLOCK = re.compile(r"/(agent-requests/summary|categorize/status|clock|events/.+|plaid/links/.+|prices/status"
                      r"|webhooks/.+/deliveries)")


def touched_by(notice):
    """Whether a read's path is re-run after `notice`."""
    kinds = {e["type"] for e in notice.get("entities", [])}
    if kinds and kinds <= {"transaction", "schedule"}:
        return lambda path: not NOT_ROWS.fullmatch(path)
    return lambda path: True


def live_target(sub):
    """The GET a subscription stands for."""
    query = urllib.parse.urlencode(sub["query"], doseq=True)
    return sub["path"] + ("?" + query if query else "")


def live_sockets():
    with LOCK:
        return list(SOCKETS)


def etag(status, ctype, body):
    """As purser.live.hub.etag: the status, content type and body bytes."""
    return hashlib.sha256(f"{status}\0{ctype}\0".encode() + body).hexdigest()[:32]


class LiveSocket:
    """One /live WebSocket (RFC 6455 by hand: the stub has no packages). All of its I/O happens on
    the request handler's thread; other threads only queue messages, because an SSL socket must
    not be read and written from two threads at once."""

    def __init__(self, handler):
        self.h = handler
        self.conn = handler.connection
        self.out = queue.Queue()
        self.buf = b""
        self.subs = {}  # id -> {"path", "query", "etag"}
        self.token = None
        self.reauth_by = None
        self.last_auth = 0.0
        self.closing = False
        self.closed = False

    # -- framing --
    def handshake(self):
        key = self.h.headers.get("Sec-WebSocket-Key", "")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode())
                                  .digest()).decode()
        self.h.wfile.write(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
                            f"Connection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n").encode())
        self.h.wfile.flush()

    def read_exact(self, n):
        while len(self.buf) < n:
            chunk = self.conn.recv(65536)
            if not chunk:
                raise ConnectionError("closed")
            self.buf += chunk
        data, self.buf = self.buf[:n], self.buf[n:]
        return data

    def readable(self, timeout):
        if self.buf or self.conn.pending():
            return True
        return bool(select.select([self.conn], [], [], timeout)[0])

    def recv(self):
        """The next text message (None when the client closed, "" after a ping or a pong: `pump`
        sends the answer before it waits for more)."""
        while True:
            b1, b2 = self.read_exact(2)
            op, masked, n = b1 & 0x0F, b2 & 0x80, b2 & 0x7F
            if n == 126:
                n = struct.unpack(">H", self.read_exact(2))[0]
            elif n == 127:
                n = struct.unpack(">Q", self.read_exact(8))[0]
            mask = self.read_exact(4) if masked else b"\0\0\0\0"
            data = bytes(c ^ mask[i % 4] for i, c in enumerate(self.read_exact(n)))
            if op == 0x8:
                return None
            if op == 0x9:
                self.frame(0xA, data)
                return ""
            if op == 0x1:
                return data.decode()

    def frame(self, op, data):
        head = bytes([0x80 | op])
        n = len(data)
        head += bytes([n]) if n < 126 else (bytes([126]) + struct.pack(">H", n) if n < 65536
                                             else bytes([127]) + struct.pack(">Q", n))
        if not self.closing:
            self.out.put(head + data)

    def send(self, msg):
        self.frame(0x1, json.dumps(msg, separators=(",", ":")).encode())

    def close(self, code, reason=""):
        """Queue the close; the socket's own thread sends it and ends the connection."""
        if self.closing:
            return
        self.frame(0x8, struct.pack(">H", code) + reason.encode())
        self.closing = True
        log("live_close", code=code)

    def flush(self):
        while True:
            try:
                data = self.out.get_nowait()
            except queue.Empty:
                return
            self.conn.sendall(data)

    def pump(self, timeout=None):
        """Send what is queued and return the next message: text, None when closed, "" on timeout."""
        deadline = time.time() + timeout if timeout else None
        while True:
            while LIVE["away"] and not self.closing:
                time.sleep(0.05)
            self.flush()
            if self.closing:
                self.closed = True
                try:
                    self.conn.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
                return None
            if self.readable(0.05):
                text = self.recv()
                if text != "":
                    return text
            if deadline and time.time() > deadline:
                return ""

    # -- protocol --
    def require_auth(self):
        if self.reauth_by is None and not self.closed:
            self.reauth_by = time.time() + 30
            log("live_auth_required")
            self.send({"type": "auth_required"})

    def ready(self, first):
        exp = datetime.datetime.fromtimestamp(ACCESS.get(self.token, (None, time.time()))[1], datetime.UTC)
        msg = {"type": "ready", "expires_at": exp.isoformat()}
        if first:
            msg.update({"protocol": 1, "max_subscriptions": 200})
        self.send(msg)

    def answer(self, sub_id, first, known=None):
        sub = self.subs.get(sub_id)
        if sub is None or self.reauth_by is not None:
            return
        self.deliver(sub_id, first, known, self.read(sub_id, live_target(sub), first))

    def read(self, sub_id, target, first):
        """One GET for a subscription (a re-run's answer goes to every subscription of the read)."""
        started = time.time()
        status, ctype, body = upstream("GET", target, as_person=True)
        log("live_read", id=sub_id, first=first, start=round(started, 3), seconds=round(time.time() - started, 3))
        return chart_answer(target, status, ctype, body)

    def deliver(self, sub_id, first, known, answer):
        sub = self.subs.get(sub_id)
        if sub is None:
            return
        status, ctype, body = answer
        tag = etag(status, ctype, body)
        if first and known == tag:
            sub["etag"] = tag
            return self.send({"type": "unchanged", "id": sub_id, "etag": tag})
        if not first and sub["etag"] == tag:
            return
        sub["etag"] = tag
        try:
            parsed = json.loads(body or b"null")
        except ValueError:
            parsed = body.decode(errors="replace")
        self.send({"type": "snapshot" if first else "update", "id": sub_id, "etag": tag,
                   "status": status, "body": parsed})

    def rerun(self, touched):
        """Each distinct read `touched` (by its path) once, at most LIVE_RUNS at a time, its answer to every subscription
        of it: as the server's hub re-runs them (its MAX_RUNS)."""
        reads = {}
        for sub_id, sub in list(self.subs.items()):
            if touched(sub["path"]):
                reads.setdefault(live_target(sub), []).append(sub_id)

        def run(read):
            target, sub_ids = read
            if self.reauth_by is None:
                answer = self.read(sub_ids[0], target, False)
                for sub_id in sub_ids:
                    self.deliver(sub_id, False, None, answer)
        with concurrent.futures.ThreadPoolExecutor(LIVE_RUNS) as pool:
            list(pool.map(run, reads.items()))

    def serve(self):
        self.handshake()
        try:
            first = json.loads(self.pump(timeout=5) or "null")
        except (ConnectionError, OSError, ValueError):
            first = None
        if not (isinstance(first, dict) and first.get("type") == "auth" and token_valid(first.get("token", ""))):
            log("live_auth", accepted=False)
            self.close(4401)
            self.pump()
            return
        self.token, self.last_auth = first["token"], time.time()
        log("live_auth", accepted=True)
        with LOCK:
            SOCKETS.add(self)
        self.ready(first=True)
        try:
            while True:
                text = self.pump()
                if text is None:
                    break
                msg = json.loads(text)
                kind = msg.get("type")
                if kind == "auth":
                    if time.time() - self.last_auth < 2:
                        self.send({"type": "error", "code": "auth_too_soon", "detail": "wait before re-sending"})
                        continue
                    self.last_auth = time.time()
                    if not token_valid(msg.get("token", "")):
                        log("live_reauth", accepted=False)
                        self.close(4401)
                        continue
                    self.token, self.reauth_by = msg["token"], None
                    log("live_reauth", accepted=True)
                    self.ready(first=False)
                elif kind == "subscribe":
                    self.subs[msg["id"]] = {"path": msg["path"], "query": msg.get("query") or {}, "etag": None}
                    log("live_subscribe", id=msg["id"], path=msg["path"], etag=bool(msg.get("etag")))
                    threading.Thread(target=self.answer, args=(msg["id"], True, msg.get("etag")),
                                     daemon=True).start()
                elif kind == "unsubscribe":
                    self.subs.pop(msg["id"], None)
                else:
                    self.close(1008)
        except (ConnectionError, OSError, ValueError):
            pass
        finally:
            with LOCK:
                SOCKETS.discard(self)
            self.closed = True


def notify(notice):
    """A commit: the row notice first, then each read it touched re-run once after the burst."""
    for sock in live_sockets():
        sock.send(notice)
    time.sleep(BURST_SECONDS)
    threads = [threading.Thread(target=sock.rerun, args=(touched_by(notice),), daemon=True) for sock in live_sockets()]
    for t in threads:
        t.start()


def clock():
    """Expiry and the 30 s re-auth window; every 30 s a re-run (the `clock` topic)."""
    tick = 0
    while True:
        time.sleep(1)
        tick += 1
        now = time.time()
        for sock in live_sockets():
            # A replaced token has its 30 s window to send the new one; an expired or revoked
            # token without one closes now.
            if sock.reauth_by is not None:
                if sock.reauth_by <= now:
                    sock.close(4401)
            elif not token_valid(sock.token):
                sock.close(4401)
        if tick % 30 == 0:
            for sock in live_sockets():
                sock.rerun(ON_CLOCK.fullmatch)


# ---- test controls -----------------------------------------------------------------------------

def find_account(name):
    status, _, body = upstream("GET", "/accounts")
    items = json.loads(body)
    items = items if isinstance(items, list) else items.get("items", [])
    return next(a for a in items if a.get("name") == name)


def suite_write(body):
    """A server-side write the app did not make: a new transaction on the named account."""
    account = find_account(body.get("account", "Everyday Checking"))
    today = datetime.date.today().isoformat()
    payload = {"account": account["id"], "category": body.get("category", "expenses"),
               "amount": body.get("amount", "-12.34"), "date": body.get("date", today),
               "payee": body.get("payee", "Contoso Coffee"), "status": body.get("status", "pending")}
    status, _, raw = upstream("POST", "/transactions", payload)
    committed = time.time()
    data = json.loads(raw or b"{}")
    if status >= 300:
        log("suite_write", ok=False, status=status, body=data)
        return 502, {"error": "write failed", "status": status, "body": data}
    tid = data.get("id") or (data.get("transaction") or {}).get("id")
    LIVE["writes"].append(tid)
    log("suite_write", ok=True, id=tid, agent=bool(body.get("agent")))
    notice = {"type": "changed", "entities": [{"type": "transaction", "id": tid}]}
    if body.get("agent"):
        notice["request_ids"] = ["00000000-0000-4000-8000-000000000001"]
    threading.Thread(target=notify, args=(notice,), daemon=True).start()
    return 200, {"id": tid, "committed": committed}


def suite_cleanup():
    """Void the live checks' writes (pending rows), so the next desktop sees the seeded account."""
    left = []
    for tid in LIVE["writes"]:
        void = {"note": "suite cleanup"}
        status, _, raw = upstream("POST", f"/transactions/{tid}/void", void)
        if status == 422:
            # Servers up to 2026.12.7 need a reason for a posted row (the Accounts check's).
            status, _, raw = upstream("POST", f"/transactions/{tid}/void", {**void, "reason": "other"})
        if status >= 300:
            left.append(tid)
            log("suite_cleanup", id=tid, ok=False, status=status, body=raw[:300].decode(errors="replace"))
    removed = len(LIVE["writes"]) - len(left)
    LIVE["writes"] = left
    log("suite_cleanup", removed=removed, left=len(left))
    threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
    return 200, {"removed": removed, "left": len(left)}


def suite_schedule(body):
    """A schedule created on the server, not by the app (desktops the suite cannot type on)."""
    account = find_account(body.get("account", "Everyday Checking"))
    payload = {"account": account["path"], "payee": body["payee"], "amount": body.get("amount", "-45.00"),
               "rrule": body["rrule"], "propose": False}
    status, _, raw = upstream("POST", "/schedules", payload)
    data = json.loads(raw or b"{}")
    log("suite_schedule", ok=status < 300, status=status)
    if status >= 300:
        return 502, {"error": "create failed", "status": status, "body": data}
    threading.Thread(target=notify, args=({"type": "changed", "entities": [
        {"type": "schedule", "id": data["id"]}]},), daemon=True).start()
    return 200, {"id": data["id"], "committed": time.time()}


def suite_schedule_change(body):
    """A change to a schedule made elsewhere (by the agent's claimed request when `agent`): the
    row notice names the schedule, then the reads re-run."""
    sid = body["id"]
    status, _, raw = upstream("PATCH", f"/schedules/{sid}", body.get("patch", {}))
    committed = time.time()
    log("suite_schedule_change", ok=status < 300, status=status)
    if status >= 300:
        return 502, {"error": "change failed", "status": status, "body": raw[:300].decode(errors="replace")}
    notice = {"type": "changed", "entities": [{"type": "schedule", "id": sid}]}
    if body.get("agent"):
        notice["request_ids"] = ["00000000-0000-4000-8000-000000000002"]
    threading.Thread(target=notify, args=(notice,), daemon=True).start()
    return 200, {"id": sid, "committed": committed}


def suite_schedules_cleanup(body):
    """End the schedules the Bills check made (payee prefix) and void their entered occurrences,
    the ones Purser entered by itself too (#158), so the next desktop starts from the seeded rows."""
    prefix = body.get("prefix", "Suite Bills ")
    ended, voided, failed = 0, 0, []
    status, _, raw = upstream("GET", "/schedules?status=active&status=paused&status=ended")
    if status >= 300:
        failed.append("the schedules")
    entered = set(body.get("void", []))
    for s in (json.loads(raw or b"[]") if status < 300 else []):
        if not (s.get("payee") or "").startswith(prefix):
            continue
        if s.get("status") != "ended":
            st, _, _ = upstream("POST", f"/schedules/{s['id']}/end")
            ended += st < 300
            if st >= 300:
                failed.append(s["id"])
        # Ending releases the planned occurrences and keeps the entered ones, which are pending.
        st, _, raw = upstream("GET", f"/schedules/{s['id']}")
        if st >= 300:
            failed.append(s["id"])
            continue
        entered.update(i["transaction_id"] for i in json.loads(raw)["instances"] if i["status"] == "pending")
    for tid in entered:
        st, _, _ = upstream("POST", f"/transactions/{tid}/void", {"note": "suite cleanup"})
        voided += st < 300
        if st >= 300:
            failed.append(tid)
    log("suite_schedules_cleanup", ended=ended, voided=voided, failed=len(failed))
    threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
    return 200, {"ended": ended, "voided": voided, "failed": failed}


# Two late bills on the shared seeded account for the Needs attention check (#10): planned
# payments past their date with nothing recorded, "enter automatically" off (a due payment that
# enters itself is not late). One is one-time; one is monthly, so the check also reaches Edit
# schedule. Synthetic payees and amounts: (payee, amount, days late, monthly).
ATTENTION_BILLS = [("Suite Water Utility", "-48.10", 9, False), ("Suite Gym Annual", "-120.00", 7, True)]
UUID = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")


def age_first_occurrence(schedule_id: str, due: datetime.date):
    """Move a new monthly schedule's first occurrence back to `due`, in the suite's database.
    The API makes no past occurrence for a new recurring schedule (its first slot is the next one
    from today), so this one fixture is written the way the suite seeds its others: straight
    into its own throwaway database. Only the slot moves; the app still reads it through the API
    and /live."""
    if not UUID.match(schedule_id):
        raise ValueError(f"not a schedule id: {schedule_id!r}")
    day = due.isoformat()
    sql = f"""BEGIN;
UPDATE transactions SET date = '{day}', occurrence_date = '{day}'
 WHERE id = (SELECT id FROM transactions WHERE schedule_id = '{schedule_id}' AND status = 'expected'
             ORDER BY occurrence_date LIMIT 1);
UPDATE schedules SET dtstart = '{day}', next_due = '{day}' WHERE id = '{schedule_id}';
COMMIT;"""
    done = subprocess.run(["psql", "-q", "-v", "ON_ERROR_STOP=1", "-c", sql], capture_output=True, text=True,
                          timeout=30)
    if done.returncode != 0:
        raise RuntimeError(f"psql: {done.stderr.strip()[:300]}")


def attention_rows():
    """The open expected rows the attention check's schedules made."""
    status, _, raw = upstream("GET", "/matching/unmatched?direction=expected")
    rows = json.loads(raw or b"[]") if status < 300 else []
    return [r for r in rows if r.get("schedule_id") in ATTENTION["schedules"]]


def suite_attention(body):
    """`seed`: the late bills; `cleanup`: skip what is left of them and end their schedules (both
    void their rows), so the next desktop sees the seeded account only."""
    action = body.get("action")
    if action == "seed":
        account = find_account(body.get("account", "Everyday Checking"))
        today = datetime.date.today()
        for payee, amount, days, monthly in ATTENTION_BILLS:
            due = today - datetime.timedelta(days=days)
            payload = {"account": account["id"], "name": payee, "payee": payee, "amount": amount,
                       "autopost_policy": "wait_for_match"}
            if monthly:
                payload.update(rrule=f"FREQ=MONTHLY;BYMONTHDAY={due.day}",
                               dtstart=(today + datetime.timedelta(days=1)).isoformat())
            else:
                payload.update(once=True, dtstart=due.isoformat())
            status, _, raw = upstream("POST", "/schedules", payload)
            data = json.loads(raw or b"{}")
            if status >= 300:
                log("suite_attention", ok=False, status=status, body=data)
                return 502, {"error": "schedule failed", "status": status, "body": data}
            sid = data.get("id") or (data.get("schedule") or {}).get("id")
            ATTENTION["schedules"].append(sid)
            if monthly:
                try:
                    age_first_occurrence(sid, due)
                except Exception as exc:
                    log("suite_attention", ok=False, aged=False, error=str(exc))
                    return 502, {"error": f"ageing the occurrence failed: {exc}"}
        rows = attention_rows()
        log("suite_attention", ok=True, schedules=len(ATTENTION["schedules"]), late=len(rows))
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"schedules": ATTENTION["schedules"],
                     "rows": [{"id": r["transaction_id"], "payee": r.get("payee"),
                               "attention": r.get("attention")} for r in rows]}
    if action == "cleanup":
        left = []
        for r in attention_rows():
            st, _, raw = upstream("POST", f"/expected/{r['transaction_id']}/skip")
            if st >= 300 and st != 409:
                left.append(r["transaction_id"])
        for sid in ATTENTION["schedules"]:
            upstream("POST", f"/schedules/{sid}/end")
        ended = len(ATTENTION["schedules"])
        ATTENTION["schedules"] = []
        log("suite_attention", cleanup=True, ended=ended, left=len(left))
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"ended": ended, "left": left}
    return 400, {"error": "action is seed or cleanup"}


# The split card check's fixtures (#39): a manual pending row split into an income line and an
# expense line (a manual pending row is split in place, so nothing else in the ledger changes),
# and a one-time schedule whose occurrence was moved two days before its slot, so Coming up's
# row date and the occurrence date differ. Synthetic payees and amounts.
SPLIT = {"row": None, "schedule": None, "occurrence": None}
SPLIT_PAYEE, SPLIT_SCHEDULE_PAYEE = "Suite Split Market", "Suite Moved Delivery"


def category_paths():
    """An income and an expense category of the seeded server (a leaf when there is one)."""
    status, _, raw = upstream("GET", "/categories")
    paths = [c.get("path", "") for c in (json.loads(raw or b"[]") if status < 300 else [])]
    pick = lambda root: next((p for p in paths if p.startswith(root + ".")), root)
    return pick("income"), pick("expenses")


def suite_split(body):
    """`seed`: the split row and the moved occurrence; `cleanup`: unsplit and void the row, skip
    the occurrence and end its schedule, so the next desktop sees the seeded rows."""
    action = body.get("action")
    if action == "seed":
        account = find_account(body.get("account", "Everyday Checking"))
        income, expense = category_paths()
        today = datetime.date.today()
        status, _, raw = upstream("POST", "/transactions", {
            "account": account["id"], "category": expense, "amount": "-100.00",
            "date": today.isoformat(), "payee": SPLIT_PAYEE, "status": "pending"})
        data = json.loads(raw or b"{}")
        if status >= 300:
            log("suite_split", ok=False, step="row", status=status, body=data)
            return 502, {"error": "row failed", "status": status, "body": data}
        tid = data.get("id") or (data.get("transaction") or {}).get("id")
        SPLIT["row"] = tid
        status, _, raw = upstream("PUT", f"/transactions/{tid}/split", {"lines": [
            {"category": expense, "amount": "-130.00"}, {"category": income, "amount": "30.00"}]})
        if status >= 300:
            log("suite_split", ok=False, step="split", status=status, body=raw[:300].decode(errors="replace"))
            return 502, {"error": "split failed", "status": status}
        slot = today + datetime.timedelta(days=3)
        status, _, raw = upstream("POST", "/schedules", {
            "account": account["id"], "name": SPLIT_SCHEDULE_PAYEE, "payee": SPLIT_SCHEDULE_PAYEE,
            "amount": "-45.00", "once": True, "dtstart": slot.isoformat(),
            "autopost_policy": "wait_for_match"})
        data = json.loads(raw or b"{}")
        if status >= 300:
            log("suite_split", ok=False, step="schedule", status=status, body=data)
            return 502, {"error": "schedule failed", "status": status, "body": data}
        sid = data.get("id") or (data.get("schedule") or {}).get("id")
        SPLIT["schedule"] = sid
        status, _, raw = upstream("GET", f"/schedules/{sid}")
        instances = (json.loads(raw or b"{}") if status < 300 else {}).get("instances", [])
        if not instances:
            log("suite_split", ok=False, step="occurrence", status=status)
            return 502, {"error": "the schedule made no occurrence"}
        occ = instances[0]
        SPLIT["occurrence"] = occ["transaction_id"]
        moved = (today + datetime.timedelta(days=1)).isoformat()
        status, _, raw = upstream("PATCH", f"/transactions/{occ['transaction_id']}", {"date": moved})
        if status >= 300:
            log("suite_split", ok=False, step="override", status=status, body=raw[:300].decode(errors="replace"))
            return 502, {"error": "override failed", "status": status}
        log("suite_split", ok=True, row=tid, schedule=sid)
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"row": tid, "payee": SPLIT_PAYEE, "income": income, "expense": expense,
                     "schedule": sid, "occurrence": occ["transaction_id"],
                     "occurrence_date": occ.get("occurrence_date") or slot.isoformat(),
                     "moved_to": moved, "schedule_payee": SPLIT_SCHEDULE_PAYEE}
    if action == "cleanup":
        failed = []
        if SPLIT["row"]:
            st, _, _ = upstream("DELETE", f"/transactions/{SPLIT['row']}/split")
            st2, _, _ = upstream("POST", f"/transactions/{SPLIT['row']}/void",
                                 {"note": "suite cleanup"})
            if st >= 300 or st2 >= 300:
                failed.append(SPLIT["row"])
        if SPLIT["occurrence"]:
            st, _, _ = upstream("POST", f"/expected/{SPLIT['occurrence']}/skip")
            if st >= 300 and st != 409:
                failed.append(SPLIT["occurrence"])
        if SPLIT["schedule"]:
            st, _, _ = upstream("POST", f"/schedules/{SPLIT['schedule']}/end")
            if st >= 300:
                failed.append(SPLIT["schedule"])
        SPLIT.update(row=None, schedule=None, occurrence=None)
        log("suite_split", cleanup=True, failed=failed)
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"failed": failed}
    return 400, {"error": "action is seed or cleanup"}


# The columns check's fixture (#49): a manual pending row of today with a long category and a
# six-figure amount, so the register's and the results' columns are tested with text that does
# not fit a fixed-pixel column in a wide font. The category is made once on the shared server
# (a category in use cannot be deleted; it is reused by the next desktop); the row is voided.
COLUMNS = {"row": None}
COLUMNS_PAYEE = "Suite Wide Columns"
COLUMNS_CATEGORY = "Reimbursement from the extended household appliance service plan"
COLUMNS_AMOUNT = "123456.78"


def columns_category():
    """The long income category's path, made under the income root when it is not there yet."""
    status, _, raw = upstream("GET", "/categories")
    cats = json.loads(raw or b"[]") if status < 300 else []
    found = next((c for c in cats if c.get("name") == COLUMNS_CATEGORY), None)
    if found:
        return found["path"]
    root = next((c for c in cats if c.get("path") == "income"), None)
    status, _, raw = upstream("POST", "/categories", {
        "name": COLUMNS_CATEGORY, "type": "category_income",
        "parent_id": root["id"] if root else None})
    data = json.loads(raw or b"{}")
    if status >= 300:
        log("suite_columns", ok=False, step="category", status=status, body=data)
        return None
    return data.get("path")


def suite_columns(body):
    """`seed`: the long-category, six-figure row; `cleanup`: void it."""
    action = body.get("action")
    if action == "seed":
        account = find_account(body.get("account", "Everyday Checking"))
        category = columns_category()
        if not category:
            return 502, {"error": "category failed"}
        status, _, raw = upstream("POST", "/transactions", {
            "account": account["id"], "category": category, "amount": COLUMNS_AMOUNT,
            "date": datetime.date.today().isoformat(), "payee": COLUMNS_PAYEE, "status": "pending"})
        data = json.loads(raw or b"{}")
        if status >= 300:
            log("suite_columns", ok=False, step="row", status=status, body=data)
            return 502, {"error": "row failed", "status": status, "body": data}
        tid = data.get("id") or (data.get("transaction") or {}).get("id")
        COLUMNS["row"] = tid
        log("suite_columns", ok=True, row=tid, category=category)
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"row": tid, "payee": COLUMNS_PAYEE, "category": category,
                     "category_name": COLUMNS_CATEGORY, "amount": COLUMNS_AMOUNT}
    if action == "cleanup":
        failed = []
        if COLUMNS["row"]:
            st, _, _ = upstream("POST", f"/transactions/{COLUMNS['row']}/void",
                                {"note": "suite cleanup"})
            if st >= 300:
                failed.append(COLUMNS["row"])
        COLUMNS["row"] = None
        log("suite_columns", cleanup=True, failed=failed)
        threading.Thread(target=notify, args=({"type": "changed", "bulk": True},), daemon=True).start()
        return 200, {"failed": failed}
    return 400, {"error": "action is seed or cleanup"}


def suite_live(body):
    action = body.get("action")
    socks = live_sockets()
    if action == "drop":
        for s in socks:
            s.close(1012)  # the server restarting
    elif action == "refuse":
        LIVE["refuse"] = bool(body.get("on"))
        if LIVE["refuse"]:
            for s in socks:
                s.close(1001)
    elif action == "away":
        # The way to the server is gone: open sockets go silent without closing, and a new request
        # gets no answer.
        LIVE["away"] = bool(body.get("on"))
    elif action == "auth_required":
        # The token's hash replaced in place, as by a refresh elsewhere: the old token stops
        # working, the grant's refresh token still works.
        for s in socks:
            with LOCK:
                ACCESS.pop(s.token, None)
            s.require_auth()
    elif action == "revoke":
        with LOCK:
            for gid in list(GRANTS):
                revoke(gid, "revoked")  # closes their sockets with 4401
    else:
        return 400, {"error": "unknown action"}
    log("suite_live", action=action, sockets=len(socks))
    return 200, {"sockets": len(socks)}


def tls_server(port, cert, key, alt=None):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.load_cert_chain(os.path.join(STATE, cert), os.path.join(STATE, key))
    if alt:
        alt_ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        alt_ctx.minimum_version = ssl.TLSVersion.TLSv1_2
        alt_ctx.load_cert_chain(os.path.join(STATE, alt[0]), os.path.join(STATE, alt[1]))

        def pick(sock, _name, _ctx):
            if CONTROL["swapped"]:
                sock.context = alt_ctx
        ctx.sni_callback = pick
    srv = http.server.ThreadingHTTPServer(("0.0.0.0", port), Handler)
    srv.daemon_threads = True
    srv.socket = ctx.wrap_socket(srv.socket, server_side=True, do_handshake_on_connect=False)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv


def main():
    with open(os.path.join(STATE, "control-key"), "w") as fh:
        fh.write(CONTROL_KEY + "\n")
    threading.Thread(target=clock, daemon=True).start()
    tls_server(8443, "server.pem", "server.key", alt=("alt-server.pem", "alt-server.key"))
    tls_server(8444, "public-server.pem", "public-server.key")
    log("listening", purser_ca="https://purser.suite.test:8443", public="https://purser-public.suite.test:8444")
    http.server.ThreadingHTTPServer(("0.0.0.0", 8099), Control).serve_forever()


if __name__ == "__main__":
    main()
