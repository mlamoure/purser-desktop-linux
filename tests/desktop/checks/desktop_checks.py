#!/usr/bin/env python3
"""The desktop checks, run inside one desktop container (DESIGN.md §11): the spike gate (issue #2),
the app shell's (issue #3), live updates (issue #5), the chart kit's (issue #6), the agent
integration's (issue #8) and Bills & income (issue #11).

Launches the app, drives it through the accessibility tree (AT-SPI) and asserts on what the tree,
the app's report, the speech log, the browser log and the screenshots show. Writes
/evidence/results.json; the host's suite.py collects it.

  desktop_checks.py --desktop sway --checks chrome,signin,orca,theme,palette,keyboard,pointer,charts [--bench]
"""

from __future__ import annotations

import argparse
import datetime as dt
import functools
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import time
import traceback
import urllib.parse
import warnings

import gi

gi.require_version("Atspi", "2.0")
from gi.repository import Atspi  # noqa: E402

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bills_day import day_not_due  # noqa: E402
from event_log import records, reports_write  # noqa: E402
from scripted_agent import SUFFIX, ScriptedAgent  # noqa: E402

EVIDENCE = "/evidence"
APP = "/app/purser-desktop"
# The name the app registers on AT-SPI: its executable's name, the same in the Flatpak.
APP_NAME = "purser-desktop"
# suite.py --app flatpak runs the installed bundle instead (`flatpak run …`, JSON list).
APP_CMD = json.loads(os.environ["SUITE_APP_CMD"]) if os.environ.get("SUITE_APP_CMD") else [APP]
APP_FLATPAK = os.environ.get("SUITE_APP_FLATPAK")
# Waits stretch when the app runs emulated (the aarch64 smoke run under qemu-user).
TIMEOUT_SCALE = float(os.environ.get("SUITE_TIMEOUT_SCALE", "1"))
START_ACCOUNT = "Everyday Checking"
REGISTER = f"{START_ACCOUNT} register"
# The review ledger (SUITE_SEED_PROFILE=review) has fewer rows; review/up.py says how many.
ROWS_EXPECTED = int(os.environ.get("SUITE_ROWS", "50000"))
# The seed leaves its newest week uncleared: those imported rows are `expected`, which the web's
# views (and the register, issue #7) list under Upcoming. Whether All activity and Not cleared list
# them too is the server's release (`marks_without_a_feed`).
SEED_UPCOMING = 7
AGENT_SENTENCES = [
    "You spent $412.38 at Northwind Grocers in November",
    "The largest trip was $96.42 on November 22",
    "Nothing looks unusual",
]

# What each desktop should show (DESIGN.md §8).
CHROME_EXPECTED = {
    "sway": "no-app-title-bar",
    "hyprland": "no-app-title-bar",
    "kde": "server-side",
    "gnome": "app-header-bar",
}


# ---- small helpers -------------------------------------------------------------------------------

def log(msg: str) -> None:
    line = f"{time.strftime('%H:%M:%S')} {msg}"
    print(line, flush=True)
    with open(os.path.join(EVIDENCE, "checks.log"), "a") as fh:
        fh.write(line + "\n")


def wait_for(pred, timeout: float, interval: float = 0.2, what: str = "condition"):
    timeout *= TIMEOUT_SCALE
    deadline = time.monotonic() + timeout
    last_exc = None
    while time.monotonic() < deadline:
        try:
            v = pred()
            if v:
                return v
        except Exception as exc:  # the tree changes under us; retry
            last_exc = exc
        time.sleep(interval)
    raise TimeoutError(f"timed out after {timeout:.0f} s waiting for {what}" + (f" ({last_exc})" if last_exc else ""))


def run(cmd: str, check: bool = True, timeout: float = 60) -> str:
    p = subprocess.run(["bash", "-c", cmd], capture_output=True, text=True, timeout=timeout)
    if check and p.returncode != 0:
        raise RuntimeError(f"{cmd!r} exited {p.returncode}: {p.stderr.strip()[:400]}")
    return p.stdout


def norm_speech(s: str) -> str:
    """Speech-dispatcher splits numbers at the marks Orca inserts ('$412 .38'); undo that."""
    return re.sub(r"\s+", " ", re.sub(r"(\d) \.(\d)", r"\1.\2", s)).strip()


def speech_lines() -> list[str]:
    try:
        with open(os.path.join(EVIDENCE, "speech.log")) as fh:
            return [norm_speech(l.split("\t", 1)[-1]) for l in fh if l.strip()]
    except FileNotFoundError:
        return []


def report_events(name: str | None = None) -> list[dict]:
    ev = records(os.path.join(EVIDENCE, "app-report.jsonl"))
    return [e for e in ev if name is None or e["event"] == name]


def last_event(name: str) -> dict | None:
    ev = report_events(name)
    return ev[-1]["data"] if ev else None


def events_since(mark: int, name: str) -> list[dict]:
    return [e["data"] for e in report_events()[mark:] if e["event"] == name]


def theme_summary() -> str:
    """The theme the app last applied (its report), e.g. 'Theme portal dark accent #… · …'."""
    e = last_event("theme_applied")
    return e["summary"] if e else ""


def chrome_label() -> str:
    e = last_event("window_chrome")
    return e["chrome"] if e else ""


def register_rows() -> int | None:
    e = last_event("register_loaded")
    return e["rows"] if e else None


# ---- accessibility tree --------------------------------------------------------------------------

def app_node():
    d = Atspi.get_desktop(0)
    for i in range(d.get_child_count()):
        a = d.get_child_at_index(i)
        if a is not None and a.get_name() == APP_NAME:
            return a
    return None


def walk(node, depth=0, max_depth=10):
    yield node
    if depth >= max_depth:
        return
    for i in range(node.get_child_count()):
        c = node.get_child_at_index(i)
        if c is not None:
            yield from walk(c, depth + 1, max_depth)


def find(role: str, name_prefix: str = "", root=None):
    root = root or app_node()
    if root is None:
        return None
    for n in walk(root):
        try:
            if n.get_role_name() == role and (n.get_name() or "").startswith(name_prefix):
                return n
        except Exception:
            continue
    return None


def find_all(role: str, root=None):
    root = root or app_node()
    return [n for n in walk(root) if n.get_role_name() == role] if root else []


def status_line_node():
    """The status line's own node, so a button found in it is one of its parts."""
    return find("status bar", "Status line")


def status(prefix: str) -> str:
    """The text of the status-bar item that starts with `prefix`. Retries: while the register
    scrolls (the frame-timing run), the tree replaces objects every frame and a read can land on
    one that is gone."""
    for attempt in range(5):
        try:
            # A status-line part that opens its page is a button (L81); the others are status.
            n = (find("status bar", prefix) or find("button", prefix, status_line_node())
                 or find("push button", prefix, status_line_node()))
            return n.get_name() if n else ""
        except Exception:
            if attempt == 4:
                raise
            time.sleep(0.2)
    return ""


def list_row(listbox, index: int):
    """The list's row at `index`. A list that sorts has its column headings (buttons) in the tree
    before its rows, so a child's position is not its row's."""
    rows = [c for c in (listbox.get_child_at_index(i) for i in range(listbox.get_child_count()))
            if c is not None and c.get_role_name() == "list item"]
    return rows[index] if index < len(rows) else None


def find_text(words: str, root=None):
    """Any node whose accessible name contains `words`, whatever its role."""
    root = root or app_node()
    if root is None:
        return None
    for n in walk(root, max_depth=14):
        try:
            if words in (n.get_name() or ""):
                return n
        except Exception:
            continue
    return None


def states(node) -> list[str]:
    return [Atspi.StateType(s).value_nick for s in node.get_state_set().get_states()]


def click(node) -> None:
    action = node.get_action_iface()
    if action is None:
        raise RuntimeError(f"{node.get_name()!r} has no Action interface")
    # get_action_name is marked deprecated, but this binding has no replacement on the Action
    # interface (get_name resolves to Accessible.get_name), so silence the warning.
    with warnings.catch_warnings():
        warnings.simplefilter("ignore", DeprecationWarning)
        names = [action.get_action_name(i) for i in range(action.get_n_actions())]
    idx = names.index("click") if "click" in names else 0
    action.do_action(idx)


def dump_tree(path: str) -> None:
    out = []
    a = app_node()
    if a is None:
        out.append("app not registered")
    else:
        for n in walk(a, max_depth=12):
            try:
                depth = 0
                p = n
                while p is not None and p != a:
                    p = p.get_parent()
                    depth += 1
                out.append(f"{'  ' * depth}[{n.get_role_name()}] {n.get_name()!r} {states(n)}")
            except Exception as exc:
                out.append(f"<error {exc}>")
    with open(path, "w") as fh:
        fh.write("\n".join(out[:400]) + "\n")


# ---- desktop-specific actions --------------------------------------------------------------------

class Desktop:
    def __init__(self, name: str):
        self.name = name

    def screenshot(self, label: str) -> str:
        path = os.path.join(EVIDENCE, f"{self.name}-{label}.png")
        if self.name == "hyprland":
            # Hyprland's own start-up warning (not the app's) stays for a while after the
            # compositor starts; a fast sign-in would catch it in the first screenshots.
            run("hyprctl -i 0 dismissnotify || hyprctl dismissnotify", check=False)
            time.sleep(0.3)
        if self.name in ("sway", "hyprland"):
            run(f"grim {path}")
        elif self.name == "kde":
            run(f"spectacle --background --nonotify --fullscreen --output {path}", timeout=30)
        elif self.name == "gnome":
            run(f"python3 /suite-src/checks/gnome_screenshot.py {path}", timeout=30)
        wait_for(lambda: os.path.exists(path) and os.path.getsize(path) > 0, 15, what=f"screenshot {label}")
        return path

    def has_keyboard_injection(self) -> bool:
        return self.name in ("sway", "hyprland", "gnome")

    # X keysym names for the keys the checks press.
    KEYSYMS = {"?": "question", ".": "period", "/": "slash", "enter": "Return", "esc": "Escape",
               "[": "bracketleft", "]": "bracketright"}

    def press(self, spec: str) -> None:
        """Press a key or a chord: `j`, `Escape`, `?`, `ctrl+k`, `ctrl+.`."""
        *mods, key = spec.split("+") if spec != "+" else ["+"]
        key = self.KEYSYMS.get(key, key)
        if self.name == "gnome":
            with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "gnome-keys"), "w") as fh:
                fh.write("+".join([*mods, key]) + "\n")
        else:
            args = [a for m in mods for a in ("-M", m)] + ["-k", key] + [a for m in mods for a in ("-m", m)]
            run("wtype " + " ".join(args))
        time.sleep(0.25)

    def type_text(self, text: str) -> None:
        if self.name == "gnome":
            with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "gnome-keys"), "w") as fh:
                for ch in text:
                    fh.write(("space" if ch == " " else ch) + "\n")
        else:
            # Through stdin, so text that starts with "-" (an amount) is not read as an option.
            run(f"printf %s {shlex.quote(text)} | wtype -d 20 -")
        time.sleep(0.4)


# ---- the checks ------------------------------------------------------------------------------------

APP_PROC: list = []  # the running app, so a check can restart it


def launch_app(d: Desktop, args, extra_env: dict | None = None) -> subprocess.Popen:
    """Start the app as a person does: no arguments. With no server paired it opens on the
    Connect screen; with one, it resumes the sign-in in the keyring."""
    env = dict(os.environ)
    env.update({
        "PURSER_REPORT": os.path.join(EVIDENCE, "app-report.jsonl"),
        "PURSER_START": f"account:{START_ACCOUNT}",
        "RUST_LOG": "warn,purser_desktop=info,gpui_wgpu=info",
    })
    env.update(extra_env or {})
    cmd = list(APP_CMD)
    if APP_FLATPAK and env.get("SSL_CERT_FILE"):
        # The suite's "system trust" bundle lives in the session's runtime directory, which the
        # sandbox does not see: grant that one file, read-only, for the test run.
        cmd[-1:-1] = [f"--filesystem={env['SSL_CERT_FILE']}:ro"]
    log(f"launching {' '.join(cmd)}")
    proc = subprocess.Popen(cmd, env=env, stdout=open(os.path.join(EVIDENCE, "app.log"), "a"),
                            stderr=subprocess.STDOUT)
    APP_PROC[:] = [proc, extra_env]
    wait_for(lambda: status("Server"), 60, what="the app's window in the accessibility tree")
    # GNOME: the session left the Overview before any app started (sessions/gnome.sh, issue #21).
    return proc


HELD_KEYBOARD: list = []


def hold_keyboard(d: Desktop) -> None:
    """On the wtype desktops, make one long-lived virtual keyboard the seat's last-used one, so
    an app that starts now is sent a keymap. Otherwise the compositor sends "no keymap" (wtype's
    own keyboards come and go with each key press) and a keyboard Modifiers event then hits an
    unwrap in GPUI's Wayland client (gpui-pre-linux 0.3.16, client.rs:2119). A real keyboard
    always has a keymap; this is the suite's input setup, not the app."""
    if d.name not in ("sway", "hyprland"):
        return
    for p in HELD_KEYBOARD:
        p.kill()
    HELD_KEYBOARD[:] = [subprocess.Popen(["wtype", "-k", "Shift_L", "-s", "86400000"],
                                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)]
    time.sleep(0.5)


def relaunch(d: Desktop, args) -> subprocess.Popen:
    """Quit the app and start it again (a restart: the pairing and the keyring stay)."""
    proc, extra = APP_PROC
    proc.terminate()
    if APP_FLATPAK:
        # `flatpak run` does not pass the signal into the sandbox: stop the app itself.
        subprocess.run(["flatpak", "kill", APP_FLATPAK], capture_output=True)
    try:
        proc.wait(10)
    except subprocess.TimeoutExpired:
        proc.kill()
    wait_for(lambda: app_node() is None, 15, what="the app to leave the accessibility tree")
    hold_keyboard(d)
    return launch_app(d, args, extra)


KEYBOARD_READY: list = []


def ensure_keyboard(d: Desktop) -> None:
    """Make sure typed keys reach the signed-in app, once (not on the Connect screen: there the
    focus is in a text field and `?` is text)."""
    if d.has_keyboard_injection() and not KEYBOARD_READY:
        keyboard_ready(d, attempts=10 if d.name == "hyprland" else 5)
        KEYBOARD_READY.append(True)


def keyboard_ready(d: Desktop, attempts: int = 5) -> None:
    """Make sure typed keys reach the app before any check relies on them: `?` must open the key
    list (then Esc closes it). On GNOME the window can come up without keyboard focus while the
    Shell is still leaving the Overview; Escape again and retry."""
    for attempt in range(attempts):
        m = len(report_events())
        d.press("?")
        try:
            wait_for(lambda: any(e["event"] == "overlay" and e["data"]["open"] == "keys"
                                 for e in report_events()[m:]), 3, what="the key list")
        except TimeoutError:
            log(f"keys do not reach the app yet (attempt {attempt + 1}); Escape and retry")
            d.press("Escape")
            time.sleep(1.0)
            continue
        d.press("Escape")
        wait_for(lambda: any(e["event"] == "overlay" and e["data"]["open"] is None
                             for e in report_events()[m:]), 5, what="the key list to close")
        return
    raise TimeoutError("The app never acknowledged the keyboard readiness probe")


def check_chrome(d: Desktop, args) -> dict:
    expected = CHROME_EXPECTED[d.name]
    wait_for(chrome_label, 10, what="the app to report its window chrome")
    time.sleep(1.0)  # let the compositor's configure (decoration mode, tiling) settle
    chrome = chrome_label()
    header = find("title bar")
    buttons = [b.get_name() for b in find_all("button", header)] if header else []
    shot = d.screenshot("chrome")
    observed = ("app-header-bar" if header else
                "server-side" if "server-side" in chrome else "no-app-title-bar")
    ok = {
        "no-app-title-bar": header is None and ("server-side" in chrome or "tiled" in chrome),
        "server-side": header is None and "server-side" in chrome,
        "app-header-bar": header is not None and "header bar" in chrome and "Close" in buttons,
    }[expected]
    return {"status": "pass" if ok else "fail", "expected": expected, "observed": observed,
            "app_status": chrome, "header_bar_buttons": buttons, "evidence": [shot]}


# ---- connecting and signing in (issue #4) --------------------------------------------------------

def links() -> dict:
    with open("/suite/links.json") as fh:
        return json.load(fh)


def step_now() -> dict:
    return last_event("connect_step") or {}


def open_link(link: str) -> int:
    """Open a purser:// link as the desktop does (`gio open`: the x-scheme-handler/purser handler
    starts the app with it; the running app takes it from the second start). Returns the report
    mark before it."""
    m = mark()
    run(f"gio open {shlex.quote(link)}", timeout=30)
    wait_event(m, "link_received", what="the running app to receive the link")
    return m


def connect_control(action: str) -> dict:
    import urllib.request
    req = urllib.request.Request(f"{links()['control']}/control/{action}", method="POST", data=b"")
    with urllib.request.urlopen(req, timeout=10) as resp:
        return json.loads(resp.read())


def stub_log() -> list[dict]:
    try:
        with open("/suite-server/stub.log") as fh:
            return [json.loads(l) for l in fh if l.strip()]
    except FileNotFoundError:
        return []


def browser_log() -> list[dict]:
    try:
        with open(os.path.join(EVIDENCE, "browser.log")) as fh:
            return [json.loads(l) for l in fh if l.strip()]
    except FileNotFoundError:
        return []


def flatpak_keyring_items() -> int:
    """Sign-ins in the Flatpak's own keyring file. Inside the sandbox oo7 keeps items in an
    encrypted file under the app's data directory when the Secret portal answers; attribute
    names are stored in clear (their values are MACs), so items are counted without the key."""
    if not APP_FLATPAK:
        return 0
    path = os.path.expanduser(f"~/.var/app/{APP_FLATPAK}/data/keyrings/default.keyring")
    try:
        with open(path, "rb") as fh:
            data = fh.read()
    except FileNotFoundError:
        return 0
    header = b"GnomeKeyring\n\r\0\n"
    if not data.startswith(header):
        return -1
    from gi.repository import GLib
    body = GLib.Bytes.new(data[len(header) + 2:])  # after the major and minor version bytes
    keyring = GLib.Variant.new_from_bytes(GLib.VariantType.new("(uayutua(a{say}ay))"), body, False)
    items = keyring.unpack()[5]
    return sum(1 for attributes, _blob in items if "application" in attributes)


def keyring_items() -> int:
    """How many sign-ins of this app the keyring holds (never prints a secret): the desktop's
    Secret Service, plus the Flatpak's own keyring file when it runs as one."""
    out = run("secret-tool search --all application purser-desktop-linux 2>&1 | grep -c '^secret = ' || true",
              check=False)
    try:
        host = int(out.strip() or 0)
    except ValueError:
        return -1
    sandboxed = flatpak_keyring_items()
    return -1 if sandboxed < 0 else host + sandboxed


def set_signin_method(how: str) -> None:
    with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "suite-signin-method"), "w") as fh:
        fh.write(how + "\n")


def pair_pinned(d: Desktop) -> dict:
    """Open the Purser-CA link, check the Confirm step shows the address and the fingerprint,
    and press Trust this server. Returns facts."""
    facts = {}
    m = open_link(links()["pinned"])
    confirm = wait_event(m, "connect_step", lambda e: e["step"] in ("confirm", "link"), timeout=30,
                         what="the Confirm step")
    facts["confirm_step"] = confirm["step"] == "confirm"
    facts["confirm_shows_fingerprint"] = confirm.get("fingerprint") == "sha256:" + links()["ca_sha256"]
    heading = wait_for(lambda: find("heading", "Is this your Purser at"), 10, what="the Confirm heading")
    facts["confirm_heading"] = heading.get_name()
    fp_node = find("paragraph", "Certificate authority fingerprint")
    facts["fingerprint_spoken"] = bool(fp_node) and links()["ca_sha256"][:4] in fp_node.get_name()
    facts["replaces_note"] = bool(find_text("This replaces"))
    time.sleep(0.5)
    facts["screenshot"] = d.screenshot("connect-confirm")
    m = mark()
    click(wait_for(lambda: button("Trust this server"), 10, what="Trust this server"))
    paired = wait_event(m, "paired", timeout=10)
    facts["paired_fingerprint"] = paired.get("fingerprint") == "sha256:" + links()["ca_sha256"]
    wait_event(m, "connect_step", lambda e: e["step"] == "sign_in", what="the sign-in step")
    return facts


def sign_in_with_browser(how: str, timeout: float = 90) -> tuple[bool, dict]:
    set_signin_method(how)
    m = mark()
    b = len(browser_log())
    click(wait_for(lambda: button("Sign in with your browser"), 20, what="the sign-in button"))
    log(f"clicked 'Sign in with your browser' through AT-SPI ({how})")
    ev = wait_event(m, "signed_in", timeout=timeout, what="sign-in to finish")
    return True, {"event": ev, "browser": browser_log()[b:]}


def check_connect(d: Desktop, args) -> dict:
    """The Connect screen (DESIGN.md §3): what a fresh app shows, then links opened through the
    desktop's purser:// handler: plain http refused, a wrong fingerprint refused, system trust
    refusing Purser's own CA, a publicly trusted server accepted by address, and Purser's CA
    confirmed and pinned."""
    facts: dict = {}
    L = links()
    wait_for(lambda: step_now().get("step") == "link", 20, what="the Connect screen")
    facts["heading"] = bool(wait_for(lambda: find("heading", "Connect to your Purser"), 10))
    facts["link_field_named"] = bool(find("entry", "Connection link or server address"))
    time.sleep(0.5)
    shots = [d.screenshot("connect")]

    def refused(link, words):
        m = open_link(link)
        e = wait_event(m, "connect_step", lambda e: e["step"] == "link" and e.get("error"), timeout=30,
                       what="the refusal")
        drawn = wait_for(lambda: find_text(words), 10, what="the drawn message")
        return words in e["error"] and bool(drawn), f"{e['error']} [{drawn.get_role_name()}]"

    facts["http_refused"], facts["http_message"] = refused(L["http"], "HTTPS only")
    time.sleep(0.3)
    shots.append(d.screenshot("connect-http-refused"))
    facts["wrong_fingerprint_refused"], facts["wrong_fingerprint_message"] = refused(
        L["wrong_fp"], "did not present the certificate authority in this link")
    facts["system_trust_refuses_purser_ca"], facts["system_trust_message"] = refused(
        L["system_on_purser_ca"], "does not trust the certificate")

    m = open_link(L["public"])
    e = wait_event(m, "connect_step", lambda e: e["step"] in ("sign_in", "link"), timeout=30,
                   what="the publicly trusted server")
    facts["system_trusted_connects"] = e["step"] == "sign_in" and "system trust" in status("Server")

    pinned = pair_pinned(d)
    shots.append(pinned.pop("screenshot"))
    facts.update(pinned)  # replaces_note: the Confirm step says the public server is replaced
    facts["status_pinned"] = "pinned Purser CA" in status("Server")
    ok = all(v for k, v in facts.items() if not k.endswith("_message") and k != "confirm_heading")
    return {"status": "pass" if ok else "fail", "facts": facts,
            "evidence": shots + ["app-report.jsonl"]}


def check_signin(d: Desktop, args) -> dict:
    if step_now().get("step") != "sign_in":
        wait_for(lambda: step_now().get("step") in ("link", "sign_in"), 30, what="the Connect screen")
        if step_now().get("step") == "link":
            pair_pinned(d)
    monitor = subprocess.Popen(
        ["dbus-monitor", "--session", "type='method_call',interface='org.freedesktop.portal.OpenURI'"],
        stdout=open(os.path.join(EVIDENCE, "dbus-openuri.log"), "w"), stderr=subprocess.STDOUT)
    time.sleep(0.5)
    device = find("entry", "Device name")
    t0 = time.monotonic()
    try:
        _, got = sign_in_with_browser("password")
        wait_for(lambda: register_rows() is not None or report_events("register_failed"), 120,
                 what="the register to load")
    finally:
        time.sleep(0.5)
        monitor.terminate()
    elapsed = round(time.monotonic() - t0, 1)
    conn = status("Server")
    reg = f"{register_rows()} rows" if register_rows() is not None else json.dumps(last_event("register_failed"))
    browser = got["browser"]
    opened = next((b for b in browser if b["step"] == "opened"), None)
    q = dict(urllib.parse.parse_qsl(urllib.parse.urlsplit(opened["url"]).query)) if opened else {}
    via_portal = "org.freedesktop.portal.OpenURI" in open(os.path.join(EVIDENCE, "dbus-openuri.log")).read()
    exchange = next((e for e in reversed(stub_log()) if e["step"] == "token_exchange"), {})
    rows = register_rows() or 0
    facts = {
        "device_name_field": bool(device),
        "opened_through_openuri_portal": via_portal,
        "browser_got_authorize_url": bool(opened) and urllib.parse.urlsplit(opened["url"]).path == "/oauth/authorize",
        "client_id": q.get("client_id") == "purser-linux",
        "pkce_s256": q.get("code_challenge_method") == "S256",
        "loopback_redirect_uri": q.get("redirect_uri", "").startswith("http://127.0.0.1:"),
        "device_name_sent": q.get("device_name") == run("cat /proc/sys/kernel/hostname").strip(),
        "consent_line": any("Purser for Linux on" in (b.get("line") or "") for b in browser),
        "redirect_has_iss": any(b["step"] == "submitted" and b.get("has_iss") for b in browser),
        "redirect_delivered": any(b["step"] == "redirect_delivered" and b.get("status") == 200 for b in browser),
        "server_checks_passed": bool(exchange) and all(v for k, v in exchange.items() if k not in ("t", "step")),
        "app_signed_in": "signed in" in conn,
        "refresh_token_in_keyring": keyring_items() == 1,
        "start_account_shown": (last_event("page_shown") or {}).get("title") == START_ACCOUNT,
        "register_rows": rows,
        # The seeded rows, plus what live checks on earlier desktops wrote to the shared server.
        "register_complete": rows == activity_rows() + suite_writes(),
    }
    ok = all(v for k, v in facts.items() if k != "register_rows")
    shot = d.screenshot("signed-in")
    ensure_keyboard(d)
    return {"status": "pass" if ok else "fail", "facts": facts, "seconds": elapsed,
            "app_status": [conn, reg],
            "evidence": [shot, "browser.log", "dbus-openuri.log", "app-report.jsonl"]}


def check_oidc(d: Desktop, args) -> dict:
    """Sign out (the grant is revoked at the server), then sign in again through single sign-on:
    the app's side is the same flow as with a password."""
    facts = {}
    m = mark()
    if step_now().get("step") == "sign_in":
        # The live check ended by revoking the grant: already at the sign-in step.
        facts["started_signed_out_by_live_check"] = True
    else:
        click(wait_for(account_row, 10, what="the sidebar's account row"))
        click(wait_for(account_menu_item("Sign out"), 10, what="Sign out in the account menu"))
        wait_event(m, "connect_step", lambda e: e["step"] == "sign_in", what="the sign-in step")
        facts["revoked_at_server"] = bool(wait_for(
            lambda: any(e["step"] == "grant_revoked" and e.get("reason") == "client_revoke"
                        for e in stub_log()),
            10, what="the stub to see the revocation"))
    facts["keyring_emptied"] = wait_for(lambda: keyring_items() == 0, 10, what="the keyring to be emptied")
    try:
        _, got = sign_in_with_browser("oidc")
        wait_event(m, "session_loaded", timeout=60)
    finally:
        set_signin_method("password")
    browser = got["browser"]
    facts["browser_used_sso"] = any(b["step"] == "idp_page" for b in browser)
    facts["idp_accepted"] = any(e["step"] == "credentials" and e.get("method") == "oidc" and e.get("accepted")
                                for e in stub_log())
    facts["app_signed_in"] = "signed in" in status("Server")
    facts["same_app_flow"] = got["event"].get("how") == "browser"
    facts["refresh_token_in_keyring"] = keyring_items() == 1
    ok = all(facts.values())
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": ["browser.log"]}


def check_resume(d: Desktop, args) -> dict:
    """Restart the app: it signs in from the keyring with one refresh, no browser."""
    b = len(browser_log())
    before = sum(1 for e in stub_log() if e["step"] == "refresh")
    m = mark()
    relaunch(d, args)
    ev = wait_event(m, "signed_in", timeout=60, what="the stored sign-in")
    refreshes = [e for e in stub_log() if e["step"] == "refresh"][before:]
    facts = {
        "signed_in_from_keyring": ev.get("how") == "stored",
        "no_browser": len(browser_log()) == b,
        "one_refresh": len(refreshes) == 1 and refreshes[0].get("outcome") == "rotated",
        "no_refresh_token_reused": not any(e["step"] == "refresh" and e.get("outcome") == "reuse"
                                           for e in stub_log()),
        "app_signed_in": bool(wait_for(lambda: "signed in" in status("Server"), 20)),
    }
    ok = all(facts.values())
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": ["app-report.jsonl"]}


def check_identity(d: Desktop, args) -> dict:
    """The server presents another CA (a reinstall, or an interception): the app stops and asks
    to re-pair, never accepting it; with the right CA back, Try again signs in."""
    facts = {}
    connect_control("swap-ca")
    try:
        relaunch(d, args)
        e = wait_for(lambda: (step_now() if step_now().get("step") in ("identity_changed", "done") else None),
                     60, what="the identity check")
        facts["identity_changed_step"] = e.get("step") == "identity_changed"
        facts["names_presented_ca"] = e.get("presented") == "sha256:" + links()["alt_ca_sha256"]
        facts["names_pinned_ca"] = e.get("pinned") == "sha256:" + links()["ca_sha256"]
        facts["heading"] = bool(wait_for(lambda: find("heading", "This server's identity changed"), 10))
        facts["re_pair_offered"] = bool(button("Re-pair this server"))
        facts["status_line"] = "re-pair" in status("Server")
        time.sleep(0.5)
        shot = d.screenshot("connect-identity-changed")
    finally:
        connect_control("restore-ca")
    m = mark()
    click(wait_for(lambda: button("Try again"), 10, what="Try again"))
    facts["signed_in_again"] = wait_event(m, "signed_in", timeout=60).get("how") == "stored"
    ok = all(facts.values())
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": [shot, "app-report.jsonl"]}


def check_revoked(d: Desktop, args) -> dict:
    """The device is signed out in Purser (its grant revoked): the app returns to the sign-in step
    with the server kept, and forgets the spent sign-in."""
    connect_control("revoke")
    relaunch(d, args)
    e = wait_for(lambda: (step_now() if step_now().get("step") in ("sign_in", "done", "offline") else None),
                 60, what="the revoked sign-in")
    facts = {
        "sign_in_step": e.get("step") == "sign_in",
        "says_signed_out": "signed out" in (e.get("notice") or ""),
        "server_kept": "purser.suite.test:8443" in status("Server") and "pinned Purser CA" in status("Server"),
        "keyring_emptied": bool(wait_for(lambda: keyring_items() == 0, 10, what="the keyring to be emptied")),
        "sign_in_offered": bool(wait_for(lambda: button("Sign in with your browser"), 10)),
    }
    time.sleep(0.5)
    shot = d.screenshot("connect-revoked")
    ok = all(facts.values())
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": [shot, "app-report.jsonl"]}


def start_orca() -> None:
    if subprocess.run(["pgrep", "-x", "orca"], capture_output=True).returncode == 0:
        return
    subprocess.Popen(["orca", "--replace", f"--debug-file={EVIDENCE}/orca-debug.log"],
                     stdout=open(os.path.join(EVIDENCE, "orca.log"), "w"), stderr=subprocess.STDOUT)
    wait_for(lambda: any("Screen reader on" in l for l in speech_lines()), 30, what="Orca to start speaking")


def spoken_since(mark: int) -> str:
    return " ".join(speech_lines()[mark:])


def check_orca(d: Desktop, args) -> dict:
    start_orca()
    time.sleep(1.0)
    facts: dict = {}
    listbox = wait_for(lambda: find("list box", REGISTER), 20, what="the register list box")
    # The rows reach the tree a frame or two after the register reports them loaded.
    row = wait_for(lambda: list_row(listbox, 2), 10, what="the register's rows in the tree")
    label = row.get_name()
    parts = [p.strip() for p in label.split(", ")]
    # payee, amount, "Month D", "YYYY", cleared state
    payee, amount, date, cleared = parts[0], parts[1], ", ".join(parts[2:4]), parts[4]
    mark = len(speech_lines())
    row.grab_focus()
    log(f"focused register row through AT-SPI: {label!r}")
    wait_for(lambda: payee in spoken_since(mark), 15, what="Orca to speak the row")
    time.sleep(1.0)
    said = spoken_since(mark)
    facts["row_label"] = label
    facts["row_spoken"] = said
    facts["row_has_payee"] = payee in said
    facts["row_has_amount"] = amount.replace("minus ", "") in said
    facts["row_has_date"] = date in said
    facts["row_has_cleared_state"] = re.search(rf"\b{re.escape(cleared)}\b", said) is not None

    if d.has_keyboard_injection():
        nxt = list_row(listbox, 3).get_name()
        mark = len(speech_lines())
        d.press("j")
        log("pressed j (keyboard path)")
        try:
            wait_for(lambda: nxt.split(",")[0] in spoken_since(mark) and nxt.split(", ")[1].replace("minus ", "") in spoken_since(mark),
                     10, what="Orca to speak the next row after j")
            facts["keyboard_j_spoken"] = spoken_since(mark)
        except TimeoutError:
            facts["keyboard_j_spoken"] = None

    para = wait_for(lambda: find("paragraph", "You spent"), 10, what="the agent answer")
    mark = len(speech_lines())
    para.grab_focus()
    log("focused the agent answer through AT-SPI")
    wait_for(lambda: AGENT_SENTENCES[-1] in spoken_since(mark), 15, what="Orca to read the agent answer")
    said = spoken_since(mark)
    facts["agent_spoken"] = said
    facts["agent_all_sentences"] = all(s in said for s in AGENT_SENTENCES)
    ok = all(facts[k] for k in ("row_has_payee", "row_has_amount", "row_has_date",
                                "row_has_cleared_state", "agent_all_sentences"))
    return {"status": "pass" if ok else "fail", "facts": facts,
            "evidence": ["speech.log", "orca-debug.log"]}


# ---- theme -----------------------------------------------------------------------------------------

def count_colour(path: str, hex_colour: str, tol: int = 2) -> int:
    from PIL import Image
    want = tuple(int(hex_colour[i:i + 2], 16) for i in (1, 3, 5))
    img = Image.open(path).convert("RGB")
    img = img.reduce(2) if img.width > 2000 else img
    data = img.tobytes()
    n = 0
    for i in range(0, len(data), 3):
        if (abs(data[i] - want[0]) <= tol and abs(data[i + 1] - want[1]) <= tol
                and abs(data[i + 2] - want[2]) <= tol):
            n += 1
    return n


def theme_step(d: Desktop, label: str, change, expect, timeout: float = 20) -> dict:
    """Make a desktop theme change and wait for the app's theme status to show `expect` (a string,
    or a function called after the change that returns it, e.g. from an independent portal read)."""
    before = theme_summary()
    t0 = time.monotonic()
    change()
    target = expect() if callable(expect) else expect
    after = wait_for(lambda: target in theme_summary() and theme_summary(), timeout,
                     what=f"the applied theme to contain {target!r}")
    latency = round(time.monotonic() - t0, 2)
    time.sleep(0.6)
    shot = d.screenshot(f"theme-{label}")
    applied = [e for e in report_events("theme_applied") if e["data"]["summary"] == after]
    accent = applied[-1]["data"]["accent"] if applied else None
    surface = applied[-1]["data"]["surface"] if applied else None
    pixels = {"accent": count_colour(shot, accent) if accent else 0,
              "surface": count_colour(shot, surface) if surface else 0}
    return {"label": label, "before": before, "expected": target, "after": after, "seconds": latency,
            "accent": accent, "surface": surface, "pixels_in_screenshot": pixels, "screenshot": shot}


def omarchy_switch(theme_name: str):
    def change():
        state = os.path.expanduser("~/.local/state/omarchy/current")
        nxt = os.path.join(state, "next-theme")
        shutil.rmtree(nxt, ignore_errors=True)
        shutil.copytree(f"/suite-src/fixtures/omarchy-themes/{theme_name}", nxt)
        # Exactly what omarchy-theme-set does: replace the directory, then record the name.
        shutil.rmtree(os.path.join(state, "theme"), ignore_errors=True)
        os.rename(nxt, os.path.join(state, "theme"))
        with open(os.path.join(state, "theme.name"), "w") as fh:
            fh.write(theme_name + "\n")
    return change


def portal_read() -> tuple[bool | None, str | None]:
    """Read color-scheme and accent-color from the portal directly, independently of the app."""
    def read(key):
        out = run("gdbus call --session --dest org.freedesktop.portal.Desktop --object-path "
                  "/org/freedesktop/portal/desktop --method org.freedesktop.portal.Settings.ReadOne "
                  f"org.freedesktop.appearance {key}", check=False)
        return out.strip()
    scheme = read("color-scheme")
    dark = True if "uint32 1" in scheme else False if "uint32 2" in scheme else None
    m = re.search(r"\(([-\d.e]+), ([-\d.e]+), ([-\d.e]+)\)", read("accent-color"))
    accent = None
    if m and all(0.0 <= float(v) <= 1.0 for v in m.groups()):
        accent = "#" + "".join(f"{round(float(v) * 255):02x}" for v in m.groups())
    return dark, accent


def portal_step(d: Desktop, label: str, change, dark: bool) -> dict:
    """Change the desktop's setting, read the portal directly, and expect the app to show the
    portal's new colour scheme and accent live."""
    def expectation():
        def ready():
            p_dark, p_accent = portal_read()
            if p_dark is not dark:
                return None
            return f"portal {'dark' if dark else 'light'}" + (f" accent {p_accent}" if p_accent else " no accent")
        return wait_for(ready, 15, what="the portal to report the change")
    return theme_step(d, label, change, expectation)


def gsettings(scheme: str, accent: str):
    return lambda: run(f"gsettings set org.gnome.desktop.interface color-scheme {scheme} && "
                       f"gsettings set org.gnome.desktop.interface accent-color {accent}")


def kde_scheme(scheme: str, accent_rgb: str):
    # What System Settings does: record the accent, then apply the scheme (tinted with it). An
    # accent-only `plasma-apply-colorscheme --accent-color` is not picked up live by
    # xdg-desktop-portal-kde (found in this spike); a scheme application is.
    return lambda: run(f"kwriteconfig6 --file kdeglobals --group General --key AccentColor '{accent_rgb}' && "
                       f"plasma-apply-colorscheme {scheme}")


def check_theme(d: Desktop, args) -> dict:
    steps = []
    if d.name == "hyprland":
        steps.append(theme_step(d, "omarchy-catppuccin-latte", omarchy_switch("catppuccin-latte"),
                                "omarchy catppuccin-latte"))
        steps.append(theme_step(d, "omarchy-tokyo-night", omarchy_switch("tokyo-night"),
                                "omarchy tokyo-night"))
        expect_monospace = True
    elif d.name in ("gnome", "sway"):
        # On wlroots desktops xdg-desktop-portal-gtk serves color-scheme but no accent-color;
        # the app then keeps its own accent (recorded as portal_served_accent, not a failure).
        steps.append(portal_step(d, "portal-dark-purple", gsettings("prefer-dark", "purple"), True))
        steps.append(portal_step(d, "portal-light-orange", gsettings("prefer-light", "orange"), False))
        expect_monospace = False
    elif d.name == "kde":
        steps.append(portal_step(d, "portal-dark-pink", kde_scheme("BreezeDark", "233,58,154"), True))
        steps.append(portal_step(d, "portal-light-green", kde_scheme("BreezeLight", "39,174,96"), False))
        expect_monospace = False
    else:
        return {"status": "skip", "reason": f"no theme driver for {d.name}"}
    ok = all(s["pixels_in_screenshot"]["accent"] > 50 and s["pixels_in_screenshot"]["surface"] > 10000
             for s in steps)
    restarted = len(report_events("started")) != 1
    portal = report_events("portal_settings")
    accent_from_portal = any(e["data"]["accent"] for e in portal)
    return {"status": "pass" if ok and not restarted else "fail", "steps": steps,
            "portal_served_accent": accent_from_portal,
            "app_restarted": restarted, "monospace_ui_expected": expect_monospace,
            "evidence": [s["screenshot"] for s in steps]}


def check_bench(d: Desktop, args) -> dict:
    path = os.path.join(EVIDENCE, "bench.json")
    wait_for(lambda: os.path.exists(path), 300, interval=1, what="the frame-timing run to finish")
    with open(path) as fh:
        result = json.load(fh)
    adapter = run("grep -E 'Selected GPU adapter' /evidence/app.log | head -1", check=False).strip()
    compositor = run("grep -iE 'render(er)? ?node|Using .*renderer|NVIDIA|Intel' /evidence/compositor.log | head -3",
                     check=False).strip()
    hz = int(os.environ.get("SUITE_OUTPUT_HZ") or 60)
    budget_ms = round(1000.0 / hz, 2)
    ok = (result["rows"] == activity_rows() and result["fling"]["p95_ms"] <= budget_ms * 1.1
          and result["jumps"]["p95_ms"] <= budget_ms * 1.1)
    gpu_ok = "NVIDIA" in adapter or "GeForce" in adapter
    # The gate is 60 Hz; a faster output only measures the headroom 60 Hz pacing hides.
    verdict = ("pass" if ok and gpu_ok else "fail") if hz == 60 else "info"
    load1, _, _ = os.getloadavg()  # the host's: a loaded machine skews frame pacing
    return {"status": verdict, "output_hz": hz,
            "host_load_1min": round(load1, 1), "host_cpus": os.cpu_count(),
            "budget": f"p95 frame interval <= {budget_ms} ms (+10%) at {hz} Hz",
            "app_gpu_adapter": adapter, "compositor_renderer": compositor,
            "result": result, "evidence": ["bench.json", "app.log", "compositor.log", "outputs.json"]}


def check_scaling(d: Desktop, args) -> dict:
    """Fractional scaling: the output goes to 1.5x and the app must follow without a restart."""
    if d.name != "sway":
        return {"status": "skip", "reason": "fractional scaling is driven on the Sway output"}
    run("swaymsg -q 'output HEADLESS-1 scale 1.5'")
    ev = wait_for(lambda: [e for e in report_events("window_scale") if e["data"]["scale"] == 1.5], 15,
                  what="the app to report scale 1.5")
    time.sleep(0.8)
    shot = d.screenshot("scale-1.5")
    still = bool(find("list box", REGISTER)) and bool(register_rows())
    run("swaymsg -q 'output HEADLESS-1 scale 1'")
    return {"status": "pass" if still else "fail", "app_reported": ev[-1]["data"],
            "tree_intact": still, "evidence": [shot]}


# ---- the app shell (issue #3) ------------------------------------------------------------------------

# The palette's shared names (server #1334) that must be there on the account page.
# In view when the palette opens: the pages, the Accounts list and Search. The accounts come next,
# past the list's end when there are many pages; typing a name brings one up.
PALETTE_NAMES = ["Overview", "Needs attention", "Bills & income", "Transactions", "Spending",
                 "Investments", "Budgets", "Import", "Settings", "Accounts", "Search…"]


def mark() -> int:
    return len(report_events())


def wait_event(m: int, name: str, pred=lambda d: True, timeout: float = 10, what: str = "") -> dict:
    return wait_for(lambda: next((d for d in events_since(m, name) if pred(d)), None), timeout,
                    what=what or f"the app to report {name}")


def dialog(name: str):
    return find("dialog", name)


def button(name: str, root=None):
    return find("button", name, root)


def inside(container_fn, role: str, name: str):
    """`role` named `name` inside the container `container_fn` finds, or None while the container
    is not there: never fall back to the whole window (a bare "Close" would find the header bar's
    window button and close the app)."""
    def find_it():
        box = container_fn()
        return find(role, name, box) if box is not None else None
    return find_it


def open_palette(d: Desktop) -> None:
    m = mark()
    if d.has_keyboard_injection():
        d.press("ctrl+k")
    else:
        click(wait_for(lambda: button("Commands"), 10, what="the Commands button"))
    wait_event(m, "overlay", lambda e: e["open"] == "palette", what="the palette to open")
    wait_for(lambda: dialog("Command palette"), 10, what="the palette dialog in the tree")


def close_overlay_by_button(name: str) -> None:
    m = mark()
    click(wait_for(inside(lambda: dialog(name), "button", "Close"), 10, what=f"Close in {name}"))
    wait_event(m, "overlay", lambda e: e["open"] is None, what=f"{name} to close")


def check_palette(d: Desktop, args) -> dict:
    """Ctrl+K (or the Commands button) opens the palette: an accessible search field over a list
    box of the shared commands; a choice runs where the focus was; Esc or Close dismisses it."""
    facts: dict = {}
    ensure_keyboard(d)
    open_palette(d)
    time.sleep(0.5)
    shot = d.screenshot("palette")
    box = dialog("Command palette")
    # Only inside the dialog: the sidebar has items with the same names.
    options = [n.get_name() for n in find_all("list item", box)] if box is not None else []
    facts["entry_named"] = box is not None and bool(find("entry", "Command palette", box))
    facts["options_shown"] = options
    facts["shared_names_present"] = all(n in options for n in PALETTE_NAMES)
    # An account by its name, as a person looks for one (typed, else set through AT-SPI).
    m = mark()
    if d.has_keyboard_injection():
        d.type_text(START_ACCOUNT)
    elif not set_text(find("entry", "Command palette", box), START_ACCOUNT):
        raise RuntimeError("the palette's field takes no text through AT-SPI")
    facts["account_found_by_name"] = bool(wait_for(
        inside(lambda: dialog("Command palette"), "list item", START_ACCOUNT), 10,
        what="the account in the palette"))
    if d.has_keyboard_injection():
        d.press("Escape")  # clears what was typed
        d.press("Escape")
        wait_event(m, "overlay", lambda e: e["open"] is None, what="Esc to close the palette")
        m = mark()
        d.press("ctrl+k")
        wait_event(m, "overlay", lambda e: e["open"] == "palette", what="the palette again")
        # Filter and choose: go to Overview, then to Bills & income, and run its page command
        # "New scheduled transaction" (the Overview's one page command, Sync now, needs a bank
        # connection, which the suite's server has none of).
        m = mark()
        d.type_text("overview")
        d.press("Return")
        facts["went_to_overview"] = bool(wait_event(m, "page_shown", lambda e: e["route"] == "overview"))
        m = mark()
        d.press("ctrl+k")
        d.type_text("bills")
        d.press("Return")
        wait_event(m, "page_shown", lambda e: e["route"] == "bills")
        m = mark()
        d.press("ctrl+k")
        d.type_text("new scheduled")
        d.press("Return")
        facts["page_command_ran"] = bool(wait_event(m, "bills_sheet", lambda e: e["open"] == "new"))
        m = mark()
        d.press("Escape")
        wait_event(m, "bills_sheet", lambda e: e["open"] is None)
        # Back to the Overview, where the next checks expect to start.
        m = mark()
        d.press("ctrl+k")
        d.type_text("overview")
        d.press("Return")
        wait_event(m, "page_shown", lambda e: e["route"] == "overview")
        # Esc dismisses it.
        m = mark()
        d.press("ctrl+k")
        wait_event(m, "overlay", lambda e: e["open"] == "palette")
        d.press("Escape")
        facts["esc_closes"] = bool(wait_event(m, "overlay", lambda e: e["open"] is None))
    else:
        close_overlay_by_button("Command palette")
        facts["close_button_closes"] = True
    ok = facts["entry_named"] and facts["shared_names_present"] and facts["account_found_by_name"] and all(
        v for k, v in facts.items() if k in ("went_to_overview", "page_command_ran", "esc_closes", "close_button_closes"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": [shot, "app-report.jsonl"]}


def app_log_file() -> str:
    """The app's log file: in the Flatpak, under its own state directory."""
    if APP_FLATPAK:
        state = os.path.expanduser(f"~/.var/app/{APP_FLATPAK}/.local/state")
    else:
        state = os.environ.get("XDG_STATE_HOME") or os.path.expanduser("~/.local/state")
    return os.path.join(state, "purser", "logs", "purser.log")


def check_logs(d: Desktop, args) -> dict:
    """Copy logs (DESIGN.md §13): the app keeps its log file; from the palette, the command puts
    the bug-report text on the clipboard (the report's logs_copied event: its size and first
    line) and the status line says so. The palette is run from the keyboard: its entries (a
    gpui-component list) answer a mouse click but expose no accessible click action, so where the
    suite cannot type (KDE) only the log file is checked."""
    facts: dict = {}
    path = app_log_file()
    facts["log_file_written"] = os.path.exists(path) and os.path.getsize(path) > 0
    if not d.has_keyboard_injection():
        if not facts["log_file_written"]:
            return {"status": "fail", "facts": facts}
        return {"status": "skip", "facts": facts,
                "reason": f"no keyboard injection on {d.name}; palette entries have no accessible click"}
    ensure_keyboard(d)
    open_palette(d)
    m = mark()
    d.type_text("copy logs")
    d.press("Return")
    copied = wait_event(m, "logs_copied", what="the logs to be copied")
    facts["report_header"] = (copied.get("first_line") or "").startswith("Purser for Linux ")
    facts["copied_bytes"] = copied.get("bytes", 0)
    facts["status_says_so"] = bool(wait_for(lambda: status("Logs copied"), 5, what="the notice"))
    ok = facts["log_file_written"] and facts["report_header"] and facts["copied_bytes"] > 0 \
        and facts["status_says_so"]
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": ["app-report.jsonl"]}


def check_keyboard(d: Desktop, args) -> dict:
    """A keyboard-only walkthrough (DESIGN.md §6): pages from the palette, j/k and the agent keys
    on the focused item, n, Ctrl+., ?, Esc and /, each confirmed by the app's report."""
    if not d.has_keyboard_injection():
        return {"status": "skip", "reason": f"no keyboard injection on {d.name} in the suite yet"}
    if d.name == "hyprland":
        KEYBOARD_READY.clear()
    ensure_keyboard(d)
    steps = {}

    def step(name, keys, event, pred=lambda e: True, text=None):
        m = mark()
        for k in keys:
            d.press(k)
        if text is not None:
            d.type_text(text)
            d.press("Return")
        try:
            steps[name] = wait_event(m, event, pred, what=name)
        except TimeoutError as exc:
            steps[name] = {"error": str(exc)}

    step("palette to Bills & income", ["ctrl+k"], "page_shown", lambda e: e["route"] == "bills", text="bills")
    m_n = mark()
    step("n is New scheduled transaction (its sheet)", ["n"], "bills_sheet", lambda e: e["open"] == "new")
    # `n` pressed as the page appears may come before the page has its accounts: the form then
    # opens once they arrive (#61), and the app says it waited.
    steps["n came before the accounts (info)"] = {"waited": bool(events_since(m_n, "bills_new_waiting"))}
    step("Esc closes the sheet", ["Escape"], "bills_sheet", lambda e: e["open"] is None)
    step("p asks about the page", ["p"], "agent_ask", lambda e: e["kind"] == "Page")
    step("Esc closes the Ask popover", ["Escape"], "overlay", lambda e: e["open"] is None)
    # The panel docks where it leaves the register its compact row, and is open there until the
    # person closes it; in a narrower window it starts closed and opens over the page, where Esc
    # closes it too (L55).
    if button("Hide panel") is not None:
        step("ctrl+. hides the panel", ["ctrl+."], "agent_panel", lambda e: e["open"] is False)
    else:
        m_mode = mark()
        step("ctrl+. shows it over the page", ["ctrl+."], "agent_panel", lambda e: e["open"] is True)
        try:
            steps["it lies over the page"] = wait_event(m_mode, "agent_panel_mode",
                                                        lambda e: e["overlay"] is True, what="the overlay")
        except TimeoutError as exc:
            steps["it lies over the page"] = {"error": str(exc)}
        step("Esc closes it", ["Escape"], "agent_panel", lambda e: e["open"] is False)
    step("ctrl+. shows it", ["ctrl+."], "agent_panel", lambda e: e["open"] is True)
    step("ctrl+. back to the page", ["ctrl+."], "agent_panel", lambda e: e["open"] is False)
    step("? lists every key", ["?"], "overlay", lambda e: e["open"] == "keys")
    shot = None
    if "error" not in steps["? lists every key"]:
        time.sleep(0.5)
        shot = d.screenshot("keys")
    step("Esc closes the key list", ["Escape"], "overlay", lambda e: e["open"] is None)
    step("/ then text searches every account", ["/"], "page_shown",
         lambda e: e["route"] == "search", text="coffee")
    m_account = mark()
    step("palette back to the account", ["ctrl+k"], "page_shown", lambda e: e["route"] == "account",
         text="everyday")
    try:
        wait_event(m_account, "register_loaded", timeout=180, what="the register to load")
    except TimeoutError as exc:
        steps["register loaded"] = {"error": str(exc)}
    step("j j a asks about the focused row", ["j", "j", "a"], "agent_ask",
         lambda e: e["kind"] == "Ask" and ", " in e["anchor"])
    step("Esc closes the Ask popover (back to the register)", ["Escape"], "overlay", lambda e: e["open"] is None)
    ok = all("error" not in v for v in steps.values()) and bool(dialog("All keys")) is False
    return {"status": "pass" if ok else "fail", "steps": steps,
            "evidence": [x for x in [shot, "app-report.jsonl"] if x]}


def check_pointer(d: Desktop, args) -> dict:
    """Every command's pointer path, through the accessibility tree's click actions (the same
    handlers a mouse click runs), confirmed by the app's report."""
    steps = {}

    def step(name, node_fn, event, pred=lambda e: True):
        m = mark()
        last = None
        for _ in range(3):  # a click can land on a node the app just replaced: find it again
            try:
                click(wait_for(node_fn, 10, what=name))
                steps[name] = wait_event(m, event, pred, timeout=4, what=name)
                return
            except Exception as exc:
                last = exc
                time.sleep(0.5)
        steps[name] = {"error": f"{type(last).__name__}: {last}"}

    nav = lambda: find("list box", "Pages and accounts")
    step("sidebar: Bills & income", inside(nav, "list item", "Bills & income"), "page_shown",
         lambda e: e["route"] == "bills")
    step("page: New scheduled transaction", lambda: button("New scheduled transaction"), "bills_sheet",
         lambda e: e["open"] == "new")
    step("sheet: Cancel", inside(lambda: dialog("New scheduled transaction"), "button", "Cancel"), "bills_sheet",
         lambda e: e["open"] is None)
    step("agent bar: Ask about this page", lambda: button("Ask about this page"), "agent_ask",
         lambda e: e["kind"] == "Page")
    step("Ask popover: Cancel", inside(lambda: dialog("Ask "), "button", "Cancel"), "overlay",
         lambda e: e["open"] is None)
    # The Ask popover leaves the panel as it was: an earlier check (the keyboard walkthrough) may
    # have hidden it, so show it first when it is hidden.
    if button("Show panel"):
        step("agent bar: Show panel (it was hidden)", lambda: button("Show panel"), "agent_panel",
             lambda e: e["open"] is True)
    step("agent bar: Hide panel", lambda: button("Hide panel"), "agent_panel", lambda e: e["open"] is False)
    step("agent bar: Show panel", lambda: button("Show panel"), "agent_panel", lambda e: e["open"] is True)
    step("panel: Close", inside(lambda: find("landmark", "Agent panel"), "button", "Close"), "agent_panel",
         lambda e: e["open"] is False)
    step("status line: All keys", lambda: button("All keys"), "overlay", lambda e: e["open"] == "keys")
    step("All keys: Close", inside(lambda: dialog("All keys"), "button", "Close"), "overlay",
         lambda e: e["open"] is None)
    step("sidebar: Commands", lambda: button("Commands"), "overlay", lambda e: e["open"] == "palette")
    step("palette: Close", inside(lambda: dialog("Command palette"), "button", "Close"), "overlay",
         lambda e: e["open"] is None)
    step("sidebar: All accounts", inside(nav, "list item", "All accounts"), "page_shown",
         lambda e: e["route"] == "accounts")
    step("sidebar: the account", inside(nav, "list item", START_ACCOUNT), "page_shown",
         lambda e: e["route"] == "account")
    step("agent bar: Show panel again", lambda: button("Show panel"), "agent_panel", lambda e: e["open"] is True)
    ok = all("error" not in v for v in steps.values())
    return {"status": "pass" if ok else "fail", "steps": steps, "evidence": ["app-report.jsonl"]}


# ---- the chart kit (issue #6) ------------------------------------------------------------------------

# The app's synthetic chart reads (app/src/charts/synthetic), mounted read-only: the stub answers
# with them while the suite's Purser release predates the chart reads (#1333).
CHART_READS = "/charts"
AMOUNT = re.compile(r"[-+]?\$[0-9,]+\.[0-9]{2}")


def money(s: str) -> str:
    """A decimal string as the app shows it: `$1,819.16`, `-$45.10` (cents, half away from zero)."""
    from decimal import ROUND_HALF_UP, Decimal
    d = Decimal(s).quantize(Decimal("0.01"), rounding=ROUND_HALF_UP)
    return f"{'-' if d < 0 else ''}${abs(d):,.2f}"


def read_amounts(name: str) -> set[str]:
    """Every amount the read sent, as shown: `$1,819.16`, `+$1,819.16`, `-$45.10`."""
    from decimal import Decimal, InvalidOperation
    out: set[str] = set()

    def walk_json(v):
        if isinstance(v, dict):
            for x in v.values():
                walk_json(x)
        elif isinstance(v, list):
            for x in v:
                walk_json(x)
        elif isinstance(v, str) and re.fullmatch(r"-?[0-9]+(\.[0-9]+)?", v):
            try:
                m = money(v)
            except InvalidOperation:
                return
            out.update({m, m.lstrip("-"), "+" + m.lstrip("-")})
    with open(os.path.join(CHART_READS, name)) as fh:
        walk_json(json.load(fh))
    return out


def chart_figures(names: list[str], read: str) -> dict:
    allowed = read_amounts(read)
    shown = [a for n in names for a in AMOUNT.findall(n or "")]
    return {"shown": shown, "all_from_the_read": bool(shown) and all(a in allowed for a in shown),
            "not_from_the_read": [a for a in shown if a not in allowed]}


def chart_loaded(m: int, chart: str, timeout: float = 30) -> dict:
    return wait_event(m, "chart_loaded", lambda e: e["chart"] == chart, timeout=timeout,
                      what=f"the {chart} chart to load")


def check_charts(d: Desktop, args) -> dict:
    """The chart kit on the account page and the Overview: the chart reads drawn (every amount on
    screen is one the read sent), Orca reads the chart's one-line summary and the focused day,
    the arrows step and Enter filters the register to that day, and the pointer opens a day
    (through the accessibility tree's click, the handler a mouse click runs)."""
    facts: dict = {}
    nav = lambda: find("list box", "Pages and accounts")
    with open(os.path.join(CHART_READS, "balance.json")) as fh:
        balance = json.load(fh)
    lowest = money(balance["tiles"]["lowest"]["value"])

    # The account page's Balance chart. When the page is already shown, use it.
    events = report_events()
    shown = [i for i, e in enumerate(events) if e["event"] == "page_shown"]
    if shown and events[shown[-1]]["data"].get("route") == "account":
        m = shown[-1]
    else:
        m = mark()
        click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    loaded = chart_loaded(m, "balance")
    # The register first: a filter applies to the rows it has, and the screenshot is steady.
    register = wait_for(lambda: next((e["event"] for e in report_events()[m:]
                                      if e["event"] in ("register_loaded", "register_failed")), None),
                        300, what="the register to load")
    facts["register_loaded"] = register == "register_loaded"
    # The suite's windows fold the chart (#50, L55) unless a person shows it: show it here, and
    # fold it again after the projection, so the checks after this one see the page as a
    # person with this window does.
    show = probe(lambda: find_named("Show chart, "))
    if show is not None:
        m_show = mark()
        click(show)
        wait_event(m_show, "chart_shown", lambda e: e["shown"] is True, what="Show chart to act")
        time.sleep(0.5)
    facts["balance_source"] = loaded["source"]
    facts["balance_path"] = loaded["path"]
    plot = wait_for(lambda: find("list box", "Balance,"), 20, what="the Balance chart's plot")
    summary = plot.get_name()
    facts["summary"] = summary
    facts["summary_says_the_lowest"] = f"lowest {lowest} on" in summary

    # Orca reads the summary when the chart gets the focus.
    start_orca()
    time.sleep(1.0)
    # Start from the register, so the chart's focus is a change Orca announces. Through the
    # sidebar first: a chart just shown has Orca's attention already (its plot's selection
    # appears; L55) while the app's focus stays on the register, so focusing the register
    # alone would change nothing Orca hears.
    side = find("list box", "Pages and accounts")
    if side is not None:
        side.grab_focus()
        time.sleep(0.8)
    register = find("list box", REGISTER)
    if register is not None:
        register.grab_focus()
        time.sleep(1.0)
    m_speech = len(speech_lines())
    plot.grab_focus()
    log("focused the Balance chart through AT-SPI")
    try:
        wait_for(lambda: lowest in spoken_since(m_speech), 15, what="Orca to read the chart's summary")
    except TimeoutError:
        pass
    time.sleep(1.0)
    said = spoken_since(m_speech)
    facts["orca_said"] = said
    facts["orca_read_the_summary"] = "Balance" in said and lowest in said
    point = wait_for(lambda: find("list item", "", plot), 10, what="the focused day")
    point_label = point.get_name()
    facts["focused_day"] = point_label
    facts["orca_read_the_focused_day"] = point_label.split(",")[0] in said

    # The keyboard: → steps a day (Orca reads it), Enter filters the register to that day.
    if d.has_keyboard_injection():
        m = mark()
        m_speech = len(speech_lines())
        d.press("Right")
        try:
            step = wait_event(m, "chart_step", what="the chart to step a day")
            facts["right_stepped_to"] = step["label"]
            wait_for(lambda: step["label"].split(",")[0] in spoken_since(m_speech), 10,
                     what="Orca to read the next day")
            facts["orca_read_the_next_day"] = True
        except TimeoutError as exc:
            facts["orca_read_the_next_day"] = f"no: {exc}"
        m = mark()
        d.press("Return")
        try:
            opened = wait_event(m, "chart_opened", what="Enter to open the day")
            filtered = wait_event(m, "register_filtered", what="the register to filter")
            facts["enter_filters_the_register"] = filtered["day"] == opened["opened"]
        except TimeoutError as exc:
            facts["enter_filters_the_register"] = f"no: {exc}"

    # The pointer: a click on a day opens it (and the register shows that day).
    m = mark()
    point = wait_for(lambda: find("list item", "", find("list box", "Balance,")), 10, what="the focused day")
    click(point)
    try:
        opened = wait_event(m, "chart_opened", what="a click to open the day")
        filtered = wait_event(m, "register_filtered", what="the register to filter")
        facts["click_filters_the_register"] = filtered["day"] == opened["opened"]
    except TimeoutError as exc:
        facts["click_filters_the_register"] = f"no: {exc}"
    facts["balance_figures"] = chart_figures([summary, point_label], "balance.json")
    time.sleep(0.5)
    shots = [d.screenshot("charts-account")]

    # The balance projection (issue #36): after the reference screenshot, so a pinned card or a
    # moved day never reaches it.
    projection = check_projection(d, balance)
    facts["projection"] = projection["facts"]
    shots += projection["shots"]
    hide = probe(lambda: find_named("Hide chart, "))
    if hide is not None:
        m_hide = mark()
        click(hide)
        wait_event(m_hide, "chart_shown", lambda e: e["shown"] is False, what="Hide chart to act")


    facts["balance_from_the_server"] = facts["balance_source"] == "server"
    # The Overview's Net worth and Spending this month.
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    chart_loaded(m, "net-worth")
    chart_loaded(m, "spending")
    nw = wait_for(lambda: find("list box", "Net worth,"), 20, what="the Net worth chart")
    sp = wait_for(lambda: find("list box", "Spending by category,"), 20, what="the Spending chart")
    facts["net_worth_summary"] = nw.get_name()
    facts["spending_summary"] = sp.get_name()
    nw_point = find("list item", "", nw)
    sp_point = find("list item", "", sp)
    facts["net_worth_figures"] = chart_figures([nw.get_name(), nw_point.get_name() if nw_point else ""],
                                               "net-worth.json")
    facts["spending_figures"] = chart_figures([sp.get_name(), sp_point.get_name() if sp_point else ""],
                                              "spending.json")
    # The screenshot is a reference: wait for the other cards' reads too (Needs attention's late
    # bills and Coming up say "Loading …" until theirs land, a moment after the charts).
    try:
        wait_for(lambda: find_text("Loading") is None or None, 15, what="the Overview's cards")
    except TimeoutError:
        pass  # the reference comparison shows what was still loading
    time.sleep(0.5)
    shots.append(d.screenshot("charts-overview"))
    if d.name == "sway":
        # Exercise a tiled laptop window. Keep the reference resolution for later checks.
        try:
            run("swaymsg output HEADLESS-1 mode 900x600")
            wait_for(lambda: json.loads(run("swaymsg -t get_outputs -r"))[0]["rect"]["width"] == 900,
                     5, what="narrow display")
            time.sleep(0.5)
            shots.append(d.screenshot("charts-overview-narrow"))
            if hide := button("Hide panel"):
                click(hide)
                wait_for(lambda: button("Show panel"), 5, what="the uncovered chart")
                shots.append(d.screenshot("charts-overview-uncovered"))
                # The page's end: Recent transactions, whose amounts ran off the card (issue #32).
                pointer = Pointer(d)
                try:
                    pointer.move(600, 300)
                    time.sleep(0.2)
                    pointer.scroll(60)
                    wait_for(lambda: 0 < button("All transactions").get_component_iface().get_extents(
                        Atspi.CoordType.WINDOW).y < 600, 5, what="Recent transactions in view")
                    time.sleep(0.8)
                    shots.append(d.screenshot("charts-overview-narrow-recent"))
                    pointer.scroll(-60)
                finally:
                    pointer.close()
                click(button("Show panel"))
                wait_for(lambda: button("Hide panel"), 5, what="the restored panel")
        finally:
            run("swaymsg output HEADLESS-1 mode 1600x1000")
    # Back to the account page, which the live check uses next.
    click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    required = ["register_loaded", "balance_from_the_server", "summary_says_the_lowest", "orca_read_the_summary", "orca_read_the_focused_day",
                "click_filters_the_register"]
    if d.has_keyboard_injection():
        required += ["orca_read_the_next_day", "enter_filters_the_register"]
    ok = all(facts.get(k) is True for k in required) and projection["ok"] and all(
        facts[k]["all_from_the_read"] for k in ("balance_figures", "net_worth_figures", "spending_figures"))
    return {"status": "pass" if ok else "fail", "facts": facts,
            "evidence": shots + ["speech.log", "app-report.jsonl"]}


# ---- the balance projection (issue #36) ------------------------------------------------------------

def scheduled_words(balance: dict) -> dict[int, list[str]]:
    """Per scheduled day (its point's index), what its card must say of each occurrence: the
    payee (the description when there is none) and the description when it differs."""
    out: dict[int, list[str]] = {}
    for m in balance["markers"]:
        if m["kind"] != "scheduled" or m.get("index") is None:
            continue
        words = []
        for e in balance["points"][m["index"]]["events"] or []:
            payee = e.get("payee")
            words.append(payee or e["label"])
            if payee and e["label"] != payee:
                words.append(e["label"])
        out[m["index"]] = words
    return out


def sway_window_origin() -> tuple[float, float] | None:
    """The app's surface's top-left corner in Sway's layout (logical pixels)."""
    def walk_nodes(n):
        yield n
        for c in n.get("nodes", []) + n.get("floating_nodes", []):
            yield from walk_nodes(c)
    tree = json.loads(run("swaymsg -t get_tree"))
    for n in walk_nodes(tree):
        if "purser" in (n.get("app_id") or "").lower():
            return (n["rect"]["x"] + n["window_rect"]["x"], n["rect"]["y"] + n["window_rect"]["y"])
    return None


class VirtualPointer:
    """checks/pointer.py: a pointer on the seat only while the check points."""

    def __init__(self):
        outs = [o for o in json.loads(run("swaymsg -t get_outputs")) if o.get("active")]
        width = max(o["rect"]["x"] + o["rect"]["width"] for o in outs)
        height = max(o["rect"]["y"] + o["rect"]["height"] for o in outs)
        self.proc = subprocess.Popen([sys.executable, "/suite-src/checks/pointer.py"], text=True,
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=open(os.path.join(EVIDENCE, "pointer.log"), "a"))
        ready = self.proc.stdout.readline().strip()
        if ready != "ready":
            raise RuntimeError(f"the virtual pointer did not start: {ready!r}")
        self.proc.stdin.write(f"size {width} {height}\n")
        self.proc.stdin.flush()
        time.sleep(0.5)  # the app binds the seat's new pointer

    def send(self, cmd: str) -> None:
        self.proc.stdin.write(cmd + "\n")
        self.proc.stdin.flush()
        answer = self.proc.stdout.readline().strip()
        if answer != "ok":
            raise RuntimeError(f"pointer {cmd!r}: {answer!r}")
        time.sleep(0.2)

    def move(self, x: float, y: float) -> None:
        self.send(f"move {x:.0f} {y:.0f}")

    def click(self, x: float, y: float) -> None:
        self.move(x, y)
        self.send("press")
        self.send("release")

    def close(self) -> None:
        try:
            self.proc.stdin.write("quit\n")
            self.proc.stdin.flush()
            self.proc.wait(10)
        except Exception:
            self.proc.kill()


def check_projection(d: Desktop, balance: dict) -> dict:
    """The balance projection's scheduled days (issue #36, DESIGN.md §9, L49), on the account
    page's Balance chart: `]` and `[` step between the scheduled days and Orca reads the day's
    card (its payees and descriptions); Enter pins a scheduled day's card and Esc lets it go;
    on Sway a real (virtual) pointer snaps to a scheduled day within 12 px and not at 13 px,
    a click pins the day, moving away keeps it, and a press outside the plot lets it go."""
    facts: dict = {}
    shots: list[str] = []
    words = scheduled_words(balance)
    facts["scheduled_days"] = sorted(words)
    required: list[str] = []
    plot = lambda: find("list box", "Balance,")
    facts["summary_tells_the_keys"] = "Press [ and ] to jump between scheduled days" in (plot().get_name() or "")
    required.append("summary_tells_the_keys")
    drawn: dict[int, list[float]] = {}

    if d.has_keyboard_injection():
        plot().grab_focus()
        time.sleep(0.5)
        start = (last_event("chart_step") or {}).get("item")
        m, ms = mark(), len(speech_lines())
        d.press("]")
        try:
            step = wait_event(m, "chart_step", what="] to step to a scheduled day")
            item = step["item"]
            facts["bracket_right_to"] = {"from": start, "to": item, "label": step["label"]}
            later = [i for i in words if start is None or i > start]
            facts["bracket_right_steps_to_the_next_scheduled_day"] = bool(later) and item == min(later)
            facts["card_says_each_payee_and_description"] = all(w in step["label"] for w in words.get(item, ["?"]))
            first = words[item][0]
            try:
                wait_for(lambda: first in spoken_since(ms), 10, what="Orca to read the day's card")
                facts["orca_read_the_card"] = all(w in spoken_since(ms) for w in words[item])
            except TimeoutError as exc:
                facts["orca_read_the_card"] = f"no: {exc}"
            if step["drawn"]["at"]:
                drawn[item] = step["drawn"]["at"]
                facts["plot"] = step["drawn"]["plot"]
            m = mark()
            d.press("[")
            back = wait_event(m, "chart_step", what="[ to step back")
            earlier = [i for i in words if i < item]
            facts["bracket_left_steps_to_the_previous_scheduled_day"] = bool(earlier) and back["item"] == max(earlier)
            if back["drawn"]["at"]:
                drawn[back["item"]] = back["drawn"]["at"]
            m = mark()
            d.press("]")
            wait_event(m, "chart_step", lambda e: e["item"] == item, what="] to step forward again")
            m = mark()
            d.press("Return")
            pin = wait_event(m, "chart_pinned", what="Enter to pin the day's card")
            facts["enter_pins_the_card"] = pin["pinned"] is True and pin["item"] == item
            opened = wait_event(m, "chart_opened", what="Enter to open the day too")
            facts["enter_still_opens_the_day"] = opened["item"] == item
            time.sleep(0.5)
            shots.append(d.screenshot("projection-pinned"))
            m = mark()
            d.press("Escape")
            unpin = wait_event(m, "chart_pinned", what="Esc to let the card go")
            facts["escape_lets_it_go"] = unpin["pinned"] is False
        except TimeoutError as exc:
            facts["keys_error"] = str(exc)
        required += ["bracket_right_steps_to_the_next_scheduled_day", "card_says_each_payee_and_description",
                     "orca_read_the_card", "bracket_left_steps_to_the_previous_scheduled_day",
                     "enter_pins_the_card", "enter_still_opens_the_day", "escape_lets_it_go"]
    else:
        facts["keys_info"] = f"no keyboard injection on {d.name}: the keys run in-process (cargo test)"

    if d.name == "sway" and len(drawn) >= 2:
        # A real pointer: Sway has no input devices, so the check adds a virtual one.
        origin = sway_window_origin()
        facts["window_origin"] = origin
        (a, (ax, ay)), (b, (bx, by)) = sorted(drawn.items())[:2]
        spacing = (bx - ax) / (b - a)
        facts["day_px"] = spacing
        pointer = None
        try:
            if origin is None or not 0 < spacing < 24:
                raise RuntimeError(f"cannot point: origin {origin}, {spacing} px a day")
            pointer = VirtualPointer()
            ox, oy = origin
            target, (tx, ty) = b, (bx, by)
            # Past half a day towards the day before (nearer than the scheduled day), within 12 px.
            off = (spacing / 2 + 12) / 2
            pointer.move(ox + tx - 80, oy + ty)
            m = mark()
            pointer.move(ox + tx - off, oy + ty)
            hover = wait_event(m, "chart_hover", what="the pointer to read a day")
            facts["snaps_within_12_px"] = {"offset": round(off, 1), "item": hover["item"], "target": target}
            facts["pointer_snaps_to_the_scheduled_day"] = hover["item"] == target
            m = mark()
            pointer.move(ox + tx - 13, oy + ty)
            hover = wait_event(m, "chart_hover", what="the pointer 13 px away to read a day")
            facts["pointer_13_px_away_reads_the_nearest_day"] = hover["item"] != target
            m = mark()
            pointer.click(ox + tx - off, oy + ty)
            pin = wait_event(m, "chart_pinned", what="a click to pin the day")
            facts["click_pins_the_card"] = pin["pinned"] is True and pin["item"] == target
            m = mark()
            pointer.move(ox + tx - 80, oy + ty)
            time.sleep(1.0)
            facts["moving_away_keeps_it"] = not events_since(m, "chart_pinned") and not events_since(m, "chart_hover")
            px, py, pw, ph = facts.get("plot") or step["drawn"]["plot"]
            m = mark()
            # Under the plot, beside the row of marks: outside the chart's plot.
            pointer.click(ox + px + pw / 2, oy + py + ph + 30)
            unpin = wait_event(m, "chart_pinned", what="a press elsewhere to let the card go")
            facts["press_elsewhere_lets_it_go"] = unpin["pinned"] is False
        except (TimeoutError, RuntimeError) as exc:
            facts["pointer_error"] = str(exc)
        finally:
            if pointer is not None:
                pointer.close()
        required += ["pointer_snaps_to_the_scheduled_day", "pointer_13_px_away_reads_the_nearest_day",
                     "click_pins_the_card", "moving_away_keeps_it", "press_elsewhere_lets_it_go"]
    elif d.name != "sway":
        facts["pointer_info"] = f"no pointer the suite can drive on {d.name}: snapping and pointer pins run in-process"
    ok = all(facts.get(k) is True for k in required)
    if not ok:
        facts["missing"] = [k for k in required if facts.get(k) is not True]
    return {"ok": ok, "facts": facts, "shots": shots}


# ---- Bills & income (issue #11) ---------------------------------------------------------------------

def find_exact(role: str, name: str, root=None):
    root = root or app_node()
    if root is None:
        return None
    for n in walk(root, max_depth=16):
        try:
            if n.get_role_name() == role and (n.get_name() or "") == name:
                return n
        except Exception:
            continue
    return None


def bills_row(payee: str):
    """The schedule row whose accessible name starts with the payee."""
    box = find("list box", "Scheduled transactions")
    if box is None:
        return None
    for n in walk(box, max_depth=16):
        try:
            if n.get_role_name() == "list item" and (n.get_name() or "").startswith(f"{payee}, "):
                return n
        except Exception:
            continue
    return None


def in_row(payee: str, role: str, name: str):
    def find_it():
        row = bills_row(payee)
        return find_exact(role, name, row) if row is not None else None
    return find_it


def occurrences(payee: str) -> list:
    group = find("panel", f"Occurrences of {payee}") or find("grouping", f"Occurrences of {payee}")
    if group is None:
        return []
    return [n for n in walk(group, max_depth=12) if n.get_role_name() == "list item"]


def row_more(payee: str):
    """A schedule row's ⋯ button (L59): "More actions for <payee>"."""
    return in_row(payee, "button", f"More actions for {payee}")


def first_occurrence_more(payee: str):
    """The ⋯ button of the first occurrence that has actions ("More actions for <payee>, <date>")."""
    def find_it():
        for occ in occurrences(payee):
            b = find("button", f"More actions for {payee}, ", occ)
            if b is not None:
                return b
        return None
    return find_it


def open_row_menu(more_fn, what: str) -> dict:
    """Press a ⋯ button through the tree; wait for its menu (the app's event and the tree's
    menu). Returns the event, which lists the menu's entries."""
    m = mark()
    tap(more_fn, f"the ⋯ of {what}")
    ev = wait_event(m, "bills_menu", lambda e: e.get("open") is True, what=f"the menu of {what}")
    wait_for(lambda: find("menu", "More actions for"), 10, what="the menu in the tree")
    return ev


def menu_item(label: str):
    """An item of the open ⋯ menu, by its exact words."""
    def find_it():
        menu = find("menu", "More actions for")
        return find_exact("menu item", label, menu) if menu is not None else None
    return find_it


def account_row():
    """The row at the sidebar's foot that names the signed-in person and opens the account menu
    (never the account page's "Account options for …" button)."""
    return button("Account, signed in as ")


def account_menu_item(label: str):
    """An item of the open account menu (Your account, About Purser, Sign out), by its exact
    words."""
    def find_it():
        menu = find_exact("menu", "Account")
        return find_exact("menu item", label, menu) if menu is not None else None
    return find_it


def focus_node(node) -> None:
    """Move the keyboard focus to a node, as assistive technology does (Component.grab_focus)."""
    comp = node.get_component_iface()
    if comp is None or not comp.grab_focus():
        raise RuntimeError(f"{node.get_name()!r} did not take the focus")


def fill(d: Desktop, field_fn, text: str, what: str) -> None:
    """Put the focus in a text field (through the tree) and type, replacing its words."""
    node = wait_for(field_fn, 10, what=what)
    focus_node(node)
    wait_for(lambda: "focused" in states(node), 5, what=f"{what} to take the focus")
    time.sleep(0.3)
    d.press("ctrl+a")
    d.press("BackSpace")
    d.type_text(text)


def tap(node_fn, what: str) -> None:
    """Click a node, finding it again when the app replaced it between the lookup and the click
    (a redraw gives buttons new accessible objects)."""
    last = None
    for _ in range(4):
        try:
            click(wait_for(node_fn, 10, what=what))
            return
        except RuntimeError as exc:
            last = exc
            time.sleep(0.5)
    raise RuntimeError(f"{what}: {last}")


def choose_status(label: str) -> bool:
    """Show status through its choice: open it, click the option."""
    combo = wait_for(lambda: find("combo box", "Show status"), 10, what="Show status")
    click(combo)
    try:
        # The popup's rows are unnamed; each holds a label with the option's words.
        opt = wait_for(lambda: find_exact("label", label), 5, what=f"the {label} option")
    except TimeoutError:
        return False
    click(opt.get_parent())  # the row is what takes the click
    return True


def check_bills(d: Desktop, args) -> dict:
    """Bills & income against the test server: create (typed in the form's sheet, or made on the
    server where the suite cannot type), edit, pause and resume, Show status, the occurrences
    (Skip, Override, Reset, Enter), a change made elsewhere glowing live with the agent's name,
    and End with its confirmation. Each row action is chosen from its row's ⋯ menu (L59). Cleanup ends the schedule and voids what it entered, so the
    next desktop starts from the seeded rows."""
    facts: dict = {}
    evidence = ["app-report.jsonl", "../server/stub.log"]
    payee = f"Suite Bills {d.name}"
    edited = f"{payee} edited"
    day = day_not_due(dt.date.today())  # a schedule due today is entered at once (#158)
    entered: list[str] = []
    typing = d.has_keyboard_injection()
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}

    def act(name, node_fn, event, pred=lambda e: True, timeout=10):
        m = mark()
        tap(node_fn, name)
        return wait_event(m, event, pred, timeout=timeout, what=name)

    def act_menu(more_fn, item, event, pred=lambda e: True, timeout=10):
        """A row's action: open its ⋯ menu, choose the item (L59)."""
        open_row_menu(more_fn, item)
        return act(item, menu_item(item), event, pred, timeout)

    failure = None
    try:
        m = mark()
        click(wait_for(inside(lambda: find("list box", "Pages and accounts"), "list item", "Bills & income"),
                       10, what="the sidebar's Bills & income"))
        facts["loaded"] = bool(wait_event(m, "bills_loaded", timeout=30, what="the schedules"))

        # 1. Create.
        if typing:
            if d.name == "hyprland":
                KEYBOARD_READY.clear()
            ensure_keyboard(d)
            act("New scheduled transaction", lambda: button("New scheduled transaction"), "bills_sheet",
                lambda e: e["open"] == "new")
            sheet = lambda: dialog("New scheduled transaction")
            fill(d, inside(sheet, "combo box", "Payee"), payee, "the Payee field")
            fill(d, inside(sheet, "entry", "Amount (negative = money out)"), "-45.00", "the Amount field")
            fill(d, inside(sheet, "entry", "Day of month (1–28)"), str(day), "the day field")
            evidence.append(d.screenshot("bills-form"))
            saved = act("Create", inside(sheet, "button", "Create"), "bills_saved", timeout=20)
            facts["created_in_app"] = saved["ok"] and saved["method"] == "POST"
            sid = (saved.get("id") or "")
        else:
            sid = control("/_suite/schedule", {"payee": payee, "rrule": f"FREQ=MONTHLY;BYMONTHDAY={day}"})["id"]
            facts["created_on_server_info"] = "no keyboard injection on this desktop"
        facts["row_shown"] = bool(wait_for(lambda: bills_row(payee), 15, what="the new row"))

        # 2. Edit: the payee where the suite can type, else the auto-enter box.
        act_menu(row_more(payee), "Edit…", "bills_sheet", lambda e: e["open"] == "edit")
        sheet = lambda: find("dialog", "Edit ")
        if typing:
            fill(d, inside(sheet, "combo box", "Payee"), edited, "the Payee field")
            name = edited
        else:
            tap(inside(sheet, "check box", "Enter automatically on the due date"), "the auto-enter box")
            name = payee
        saved = act("Save", inside(sheet, "button", "Save"), "bills_saved", timeout=20)
        facts["edited"] = saved["ok"] and saved["method"] == "PATCH"
        facts["edited_row_shown"] = bool(wait_for(lambda: bills_row(name), 15, what="the edited row"))

        # 3. Pause (it leaves Active), Show status All, Resume.
        a = act_menu(row_more(name), "Pause", "bills_action")
        facts["paused"] = a["ok"] and a["verb"] == "pause"
        wait_for(lambda: bills_row(name) is None, 10, what="the paused row to leave Active")
        facts["show_status_all"] = choose_status("All")
        if facts["show_status_all"]:
            wait_for(lambda: bills_row(name), 15, what="the paused row under All")
            a = act_menu(row_more(name), "Resume", "bills_action")
            facts["resumed"] = a["ok"] and a["verb"] == "resume"

        # 4. Occurrences: Skip, Override (typed), Reset, Enter.
        o = act_menu(row_more(name), "Show occurrences", "bills_occurrences",
                     lambda e: e["open"] is True, timeout=15)
        facts["occurrences_shown"] = o["instances"] >= 2
        m_skip = mark()
        a = act_menu(first_occurrence_more(name), "Skip", "bills_occurrence_action")
        facts["skipped"] = a["ok"] and a["verb"] == "skip"
        # The next actions go to the occurrence that is now first: wait for the list without it.
        skipped = a["transaction"]
        wait_event(m_skip, "bills_detail",
                   lambda e: skipped not in e["instances"], timeout=15, what="the occurrences after Skip")
        time.sleep(0.5)
        if typing:
            open_row_menu(first_occurrence_more(name), "an occurrence")
            tap(menu_item("Override…"), "Override…")
            fill(d, lambda: find("entry", "Override amount"), "-47.50", "the override amount")
            a = act("Save the override", lambda: find_exact("button", "Save"), "bills_occurrence_action")
            facts["overridden"] = a["ok"] and a["verb"] == "override"
            a = act_menu(first_occurrence_more(name), "Reset", "bills_occurrence_action")
            facts["reset"] = a["ok"] and a["verb"] == "reset"
            time.sleep(0.5)
        a = act_menu(first_occurrence_more(name), "Enter", "bills_occurrence_action")
        facts["entered"] = a["ok"] and a["verb"] == "enter"
        entered.append(a["transaction"])
        evidence.append(d.screenshot("bills-occurrences"))

        # 5. A change made elsewhere (the agent's claimed request) glows on the open page.
        if sid:
            # The app's own Enter re-reads the schedules: a slow re-read would show this change
            # before its notice names the agent, so the server is idle first (as in the live check).
            facts["live_idle_wait_info"] = server_idle()
            m = mark()
            c = control("/_suite/schedule-change", {"id": sid, "patch": {"amount": "-49.00"}, "agent": True})
            ev = wait_for(lambda: next((e for e in timed_events(m, "bills_live")
                                        if any(k.endswith(sid) for k in e["data"]["glowing"])), None),
                          10, what="the change to glow")
            facts["live_latency_s"] = round(ev["t"] - c["committed"], 3)
            facts["live_within_1s"] = facts["live_latency_s"] <= LIVE_BUDGET_S
            facts["live_by_agent"] = any(k.endswith(sid) for k in ev["data"].get("by_agent", []))
            time.sleep(0.6)  # the glowing frame is on screen (it lasts about four seconds)
            evidence.append(d.screenshot("bills-live"))

        # 6. End asks first; Cancel keeps it, End ends it.
        confirm = lambda: find_text("This is permanent; history stays.")
        open_row_menu(row_more(name), "End…")
        tap(menu_item("End…"), "End…")
        m = mark()
        tap(lambda: find_exact("button", "Cancel", confirm()) if confirm() else None, "the confirmation's Cancel")
        facts["end_cancelled"] = wait_event(m, "bills_confirm", lambda e: e["open"] is False)["ended"] is False
        open_row_menu(row_more(name), "End… again")
        tap(menu_item("End…"), "End… again")
        a = act("the confirmation's End", lambda: find_exact("button", "End", confirm()) if confirm() else None,
                "bills_action")
        facts["ended"] = a["ok"] and a["verb"] == "end"
        wait_for(lambda: bills_row(name) and bills_row(name).get_name().endswith(", ended"), 10,
                 what="the row to read ended")
        # An ended row's menu offers only its occurrences (no Edit…, no End…).
        menu = open_row_menu(row_more(name), "the ended row")
        facts["ended_row_menu_only_occurrences"] = menu.get("entries") == ["occurrences"]
        # Its occurrences are still shown from step 4: the item says it hides them.
        act("Hide occurrences", menu_item("Hide occurrences"), "bills_occurrences",
            lambda e: e["open"] is False)
    except Exception as exc:
        failure = f"{type(exc).__name__}: {exc}"
        evidence.append(d.screenshot("bills-failure"))
    finally:
        try:
            facts["cleanup_info"] = control("/_suite/schedules-cleanup", {"prefix": "Suite Bills ", "void": entered})
        except Exception as exc:
            facts["cleanup_info"] = f"cleanup failed: {exc}"
        # Leave the page as the next checks expect: they open Bills & income afresh (Active).
        try:
            tap(inside(lambda: find("list box", "Pages and accounts"), "list item", "Overview"), "Overview")
        except Exception as exc:
            facts["left_page_info"] = f"could not go to Overview: {exc}"
    ok = failure is None and all(v for k, v in facts.items() if not k.endswith(("_s", "_info")))
    return {"status": "pass" if ok else "fail", "error": failure, "facts": facts, "evidence": evidence}


REFERENCE_TOLERANCE = 0.01  # share of pixels allowed to differ: the status line's timings, a clock (runs differ by under 0.4%)
CHANNEL_TOLERANCE = 24      # per-channel difference below which a pixel counts as the same


def check_references(d: Desktop, args) -> dict:
    """Compare this run's screenshots with the approved references for this desktop
    (tests/desktop/references/<desktop>/, refreshed with `suite.py --approve`)."""
    from PIL import Image, ImageChops
    ref_dir = f"/suite-src/references/{d.name}"
    if not os.path.isdir(ref_dir):
        return {"status": "skip", "reason": f"no approved references for {d.name}"}
    compared, failures, missing = {}, [], []
    for ref in sorted(f for f in os.listdir(ref_dir) if f.endswith(".png")):
        shot = os.path.join(EVIDENCE, ref)
        if not os.path.exists(shot):
            missing.append(ref)
            continue
        a = Image.open(os.path.join(ref_dir, ref)).convert("RGB")
        b = Image.open(shot).convert("RGB")
        if a.size != b.size:
            failures.append(ref)
            compared[ref] = {"size": [a.size, b.size]}
            continue
        diff = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > CHANNEL_TOLERANCE else 0)
        share = sum(1 for v in diff.tobytes() if v) / (a.size[0] * a.size[1])
        compared[ref] = round(share, 4)
        if share > REFERENCE_TOLERANCE:
            failures.append(ref)
            diff.save(os.path.join(EVIDENCE, ref.replace(".png", "-diff.png")))
    ok = not failures and not missing
    return {"status": "pass" if ok else "fail", "tolerance": REFERENCE_TOLERANCE,
            "differing_pixel_share": compared, "failed": failures, "missing": missing}


# ---- the agent integration (issue #8) ---------------------------------------------------------------

def find_named(name: str, root=None):
    """Any node whose name starts with `name`, whatever its role."""
    root = root or app_node()
    if root is None:
        return None
    for n in walk(root, max_depth=14):
        try:
            if (n.get_name() or "").startswith(name):
                return n
        except Exception:
            continue
    return None


def set_text(node, text: str) -> bool:
    """Type into a text field through AT-SPI (desktops the suite cannot type on)."""
    try:
        editable = node.get_editable_text_iface()
        if editable is not None and editable.set_text_contents(text):
            return True
    except Exception:
        pass
    return False


def ask_via(d: Desktop, tool: str, text: str) -> dict:
    """Open the Ask popover with an agent bar tool (the focused row is the anchor), write the
    message and send it; returns the app's agent_request_sent event."""
    m = mark()
    click(wait_for(lambda: button(tool), 10, what=f"the {tool} button"))
    wait_event(m, "overlay", lambda e: e["open"] == "ask", what="the Ask popover")
    # By role: the panel's earlier messages are articles named "Your message: …".
    box = wait_for(lambda: find("entry", "Your message"), 10, what="the message field")
    if d.has_keyboard_injection():
        d.type_text(text)
        d.press("ctrl+Return")
    else:
        if not set_text(box, text):
            raise RuntimeError("could not write the message through AT-SPI")
        time.sleep(0.5)
        send = wait_for(lambda: find("button", "Send to ") or find("button", "Ask, "), 10, what="Send")
        click(send)
    return wait_event(m, "agent_request_sent", timeout=20, what="the request to be sent")


def agent_works(agent: ScriptedAgent) -> list[dict]:
    """The scripted agent handles what is queued. It writes to Purser itself, not through the
    stub, so the stub is told to send the notice the server sends for such a write."""
    done = agent.run_once()
    control("/_suite/notice", {})
    return done


def check_agent(d: Desktop, args) -> dict:
    """The agent integration against a scripted agent (checks/scripted_agent.py): asked while
    the agent is away, a change request waits in the queue (chip); the agent then changes the
    row, which lights up with the agent's name and its old payee, a Request done card appears
    and the row is pinned; a question is answered in the panel (the orca check reads it)."""
    agent = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    facts: dict = {}
    shots = []
    summary = wait_for(lambda: last_event("agent_summary"), 40, what="the agent summary")
    facts["state_at_start"] = summary["state"]

    # A change request on the first rows while the agent is away: it waits in the queue.
    # The pointer check ends by opening the account again: its register reloads (50,000 rows).
    def loaded_register():
        box = find("list box", REGISTER)
        return box if box is not None and list_row(box, 0) is not None else None
    listbox = wait_for(loaded_register, 180, what="the register")
    list_row(listbox, 0).grab_focus()
    time.sleep(0.5)
    if d.has_keyboard_injection():
        d.press("shift+j")  # Shift+J adds the next row to the selection
        time.sleep(0.3)
    m = mark()
    sent = ask_via(d, "Have Agent change", "Mark these reviewed")
    facts["change_sent"] = sent
    facts["change_queued"] = sent["status"] == "queued"
    facts["anchors"] = sent["anchors"]
    q = wait_event(m, "agent_summary", lambda e: e["queued"] >= 1, timeout=20, what="the queue count")
    facts["queue_chip"] = wait_for(lambda: find("button", f"{q['queued']} queued"), 10, what="the queue chip") is not None
    time.sleep(0.5)
    shots.append(d.screenshot("agent-queued"))

    # The agent comes back and does it: the row glows, Request done, a pin.
    m = mark()
    done = agent_works(agent)
    facts["agent_did"] = done
    change = next(x for x in done if x["mode"] == "change")
    try:
        return agent_after_change(d, agent, listbox, summary, change, m, facts, shots)
    finally:
        # Put the payee back: the next desktop's screenshots show this row.
        agent.call("PATCH", f"/transactions/{change['transaction']}", {"payee": change["old"]})
        control("/_suite/notice", {})


def agent_after_change(d, agent, listbox, summary, change, m, facts, shots) -> dict:
    glow = wait_event(m, "row_glow", lambda e: e["id"] == change["transaction"], timeout=50,
                      what="the changed row to light up")
    shots.append(d.screenshot("agent-glow"))
    facts["glow_has_agent_name"] = glow.get("agent") == summary["name"]
    facts["glow_previous_payee"] = (glow.get("previous") or {}).get("payee") == change["old"]
    finished = wait_event(m, "agent_request_done", timeout=50, what="Request done")
    facts["request_done_changed"] = finished["changed"]
    facts["request_done_card"] = wait_for(lambda: find_named("Request done"), 10, what="the card") is not None
    facts["pin"] = wait_for(lambda: find("button", "Open agent request about"), 50, what="the pin") is not None
    facts["row_spoken_as_changed"] = wait_for(
        lambda: find_named(change["new"], listbox), 10, what="the renamed row") is not None
    shots.append(d.screenshot("agent-done"))

    # A question, answered while the agent is connected; the answer opens in the panel.
    list_row(listbox, 3).grab_focus()
    time.sleep(0.5)
    m = mark()
    asked = ask_via(d, "Ask Agent", "How does this compare")
    agent_works(agent)
    answered = wait_event(m, "agent_thread",
                          lambda e: e["id"] == asked["id"] and "Nothing looks unusual" in (e.get("answer") or ""),
                          timeout=50, what="the answer in the panel")
    facts["question_answered"] = answered["status"] == "answered"
    facts["answer_paragraph"] = wait_for(lambda: find("paragraph", "You spent"), 10, what="the answer") is not None
    shots.append(d.screenshot("agent-answer"))
    ok = (facts["state_at_start"] == "disconnected" and facts["change_queued"] and facts["queue_chip"]
          and facts["glow_has_agent_name"] and facts["glow_previous_payee"] and facts["request_done_changed"] >= 1
          and facts["request_done_card"] and facts["pin"] and facts["question_answered"]
          and facts["answer_paragraph"])
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": [*shots, "app-report.jsonl"]}


# ---- live updates (issue #5) -------------------------------------------------------------------------

STUB = "https://purser.suite.test:8443"
# A write must reach an open register within this long of committing (the issue's acceptance).
LIVE_BUDGET_S = 1.0


def control(path: str, body: dict) -> dict:
    """The stub's test controls (a server-side write, the socket's fate); never the app's path."""
    import ssl
    import urllib.request
    ctx = ssl.create_default_context(cafile="/suite/ca.pem")
    with open("/suite/control-key") as fh:
        key = fh.read().strip()
    req = urllib.request.Request(STUB + path, data=json.dumps(body).encode(), method="POST",
                                 headers={"Content-Type": "application/json", "X-Suite-Control": key})
    with urllib.request.urlopen(req, context=ctx, timeout=30) as resp:
        return json.loads(resp.read())


@functools.cache
def marks_without_a_feed() -> bool:
    """Whether this server marks an account without a bank feed (server #1665, after 2026.12.9): its
    uncleared rows then carry the mark "not_cleared", and All activity and Not cleared list them.
    Read from the mark on a seeded row, not from a count, so the counts stay the suite's own."""
    api = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    account = next(a for a in api.call("GET", "/accounts") if a["name"] == START_ACCOUNT)["id"]
    row = api.call("GET", f"/transactions?account={account}&status=expected&limit=1")["items"][0]
    return row.get("clearing_status") == "not_cleared"


def activity_rows() -> int:
    """How many of the seeded rows All activity lists."""
    return ROWS_EXPECTED if marks_without_a_feed() else ROWS_EXPECTED - SEED_UPCOMING


def suite_writes() -> int:
    try:
        return control("/_suite/writes", {})["count"]
    except Exception:
        return 0


def timed_events(m: int, name: str) -> list[dict]:
    return [e for e in report_events()[m:] if e["event"] == name]


def live_wait(m: int, name: str, pred=lambda d: True, timeout: float = 10, what: str = "") -> dict:
    """As wait_event, for events whose data may be empty ({}): returns the whole event."""
    return wait_for(lambda: next((e for e in timed_events(m, name) if pred(e["data"])), None), timeout,
                    what=what or f"the app to report {name}")


def live_state() -> str:
    e = last_event("live_state")
    return e["state"] if e else ""


# How long the app must have had no request running on the server before a timed write: the
# write's 1 s then measures live delivery, not a page's opening reads still running ahead of the
# live re-reads on the suite's one-process server (#55: the transfer candidates take seconds).
SERVER_QUIET_S = 1.0


def server_idle(timeout: float = 90) -> float:
    """Wait until none of the app's requests is running on the server and none has for
    `SERVER_QUIET_S`; returns how long that took. A server still busy after `timeout` is timed
    anyway (the latency then shows it, with the stub log's `proxy` lines)."""
    start = time.monotonic()
    try:
        wait_for(lambda: (q := control("/_suite/idle", {}))["inflight"] == 0
                 and q["quiet_s"] >= SERVER_QUIET_S, timeout, interval=0.1, what="the server to be idle")
    except TimeoutError:
        pass
    return round(time.monotonic() - start, 3)


def write_and_wait(payee: str, amount: str, timeout: float, agent: bool = False) -> dict:
    """Write on the server and wait for the open register to show the new row. Returns the
    latency from the commit to the app's merge, and the merge event, and how long the server
    took to be idle before the write (`idle_wait_s`)."""
    idle_wait = server_idle()
    m = mark()
    w = control("/_suite/write", {"payee": payee, "amount": amount, "agent": agent})
    tid = w["id"]
    ev = wait_for(lambda: next((e for e in timed_events(m, "register_live")
                                if reports_write(e["data"], tid, agent)), None),
                  timeout, what=f"the write {tid} to reach the register")
    return {"id": tid, "latency_s": round(ev["t"] - w["committed"], 3), "event": ev["data"],
            "idle_wait_s": idle_wait}


def check_live(d: Desktop, args) -> dict:
    """A server-side write appears in the open register within a second (and glows); the socket
    reconnects with its ETags; auth_required is answered with a refreshed token on the same
    socket; a refused upgrade falls back to polling every 30 s; a revoked grant closes the socket
    and returns the app to sign-in."""
    facts: dict = {}
    evidence = ["app-report.jsonl", "../server/stub.log"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first (signed in, register loaded)"}
    try:
        wait_for(lambda: live_state() == "open", 20, what="the live socket to open")
        # Earlier checks may have reopened the account page: let its full read finish first, so
        # the timing below measures live delivery, not a page load.
        shown = [i for i, e in enumerate(report_events()) if e["event"] == "page_shown"
                 and e["data"].get("title") == START_ACCOUNT]
        if shown:
            wait_for(lambda: events_since(shown[-1], "register_loaded"), 180, what="the register to load")
        facts["socket_open"] = True
        facts["status_line_on"] = status("Live updates") == "Live updates: on"

        # 1. A server-side write reaches the open register within a second, and glows.
        w = write_and_wait("Contoso Coffee", "-4.75", 10)
        facts["write_latency_s"] = w["latency_s"]
        facts["write_idle_wait_info"] = w["idle_wait_s"]
        facts["write_within_1s"] = w["latency_s"] <= LIVE_BUDGET_S
        # What a screen reader hears for the row, when it is scrolled into view (the register is a
        # virtual list: only visible rows are in the tree). Informational: earlier checks move it.
        try:
            row = wait_for(lambda: next((n.get_name() for n in find_all("list item", find("list box", REGISTER))
                                         if "just changed" in (n.get_name() or "")), None),
                           3, what="the changed row in the accessibility tree")
        except TimeoutError:
            row = None
        facts["row_spoken_info"] = row
        evidence.append(d.screenshot("live-glow"))

        # 2. A write by the agent's claimed request carries the agent's name.
        a = write_and_wait("Fabrikam Fuel", "-30.00", 10, agent=True)
        facts["agent_write_tagged"] = a["id"] in a["event"].get("by_agent", [])
        facts["agent_write_latency_s"] = a["latency_s"]
        facts["agent_write_idle_wait_info"] = a["idle_wait_s"]
        evidence.append(d.screenshot("live-agent"))

        # 3. The server restarts: the app reconnects and asks with its ETags (nothing changed).
        m = mark()
        control("/_suite/live", {"action": "drop"})
        live_wait(m, "live_state", lambda e: e["state"] == "reconnecting", what="the drop")
        live_wait(m, "live_state", lambda e: e["state"] == "open", timeout=15, what="the reconnect")
        # The session's two reads and the register, each answered `unchanged` to its last ETag.
        wait_for(lambda: len(events_since(m, "live_unchanged")) >= 3, 10,
                 what="unchanged answers to the last ETags")
        facts["reconnected_with_etags"] = True
        facts["no_refetch_after_reconnect"] = not any(not e["first"] for e in events_since(m, "live_answer"))

        # 4. auth_required: the app refreshes and sends the new token within the 30 s window,
        #    on the same socket; updates keep coming.
        # In a standalone live run, sign-in can be recent enough for the client
        # to resend its current token (TOKEN_FRESH in shell/state.rs). Exercise
        # rotation only after that window, before starting any timed checks.
        issued = max((e["t"] for e in report_events()
                      if e["event"] in ("signed_in", "token_refreshed")), default=0)
        time.sleep(max(0, min(26, issued + 26 - time.time())))
        m = mark()
        control("/_suite/live", {"action": "auth_required"})
        live_wait(m, "live_auth_required", what="auth_required")
        live_wait(m, "token_refreshed", timeout=10, what="the refresh")
        live_wait(m, "live_reauthenticated", timeout=10, what="the new token accepted")
        facts["reauthenticated_on_same_socket"] = not any(
            e["state"] != "open" for e in events_since(m, "live_state"))
        w = write_and_wait("Litware Books", "-18.20", 10)
        facts["write_after_reauth_within_1s"] = w["latency_s"] <= LIVE_BUDGET_S
        facts["write_after_reauth_latency_info"] = w["latency_s"]

        # 5. A proxy refuses the upgrade: polling every 30 s, and the status line says so; the
        #    socket comes back when the proxy lets it through.
        m = mark()
        control("/_suite/live", {"action": "refuse", "on": True})
        live_wait(m, "live_state", lambda e: e["state"] == "unavailable", timeout=15, what="the fallback")
        facts["status_line_unavailable"] = "unavailable" in status("Live updates")
        evidence.append(d.screenshot("live-unavailable"))
        p = write_and_wait("Northwind Grocers", "-22.10", 40)
        facts["polled_write_latency_s"] = p["latency_s"]
        facts["polled_within_35s"] = p["latency_s"] <= 35
        m = mark()
        control("/_suite/live", {"action": "refuse", "on": False})
        live_wait(m, "live_state", lambda e: e["state"] == "open", timeout=40, what="the socket back")
        facts["socket_back_after_proxy"] = True

        # 5b. The way to the server is lost and nothing closes the socket (issue #173): the status
        #     line stops saying "on" within a minute, a page opened meanwhile says the server
        #     cannot be reached, and both recover by themselves.
        m = mark()
        control("/_suite/live", {"action": "away", "on": True})
        lost = time.time()
        sidebar_go("Budgets", "budgets")
        live_wait(m, "live_state", lambda e: e["state"] == "reconnecting", timeout=60,
                  what="the silent socket noticed")
        facts["silent_noticed_s"] = round(time.time() - lost, 1)
        facts["status_line_reconnecting"] = "reconnecting" in status("Live updates")
        wait_for(lambda: find_text("Purser could not reach your server"), 30,
                 what="the page saying the server cannot be reached")
        facts["page_says_unreachable_s"] = round(time.time() - lost, 1)
        evidence.append(d.screenshot("live-lost"))
        m = mark()
        control("/_suite/live", {"action": "away", "on": False})
        live_wait(m, "live_state", lambda e: e["state"] == "open", timeout=45, what="the socket back")
        wait_for(lambda: find_text("Purser could not reach your server") is None, 20,
                 what="the page's answer")
        facts["status_line_on_again"] = status("Live updates") == "Live updates: on"
        evidence.append(d.screenshot("live-back"))
        # A tab that reads once, over REST, comes back too.
        sidebar_go("Investments", "investments")
        m = mark()
        control("/_suite/live", {"action": "drop"})
        control("/_suite/live", {"action": "away", "on": True})
        live_wait(m, "live_state", lambda e: e["state"] == "reconnecting", what="the drop")
        click(wait_for(lambda: button("Performance") or find("page tab", "Performance")
                       or find("toggle button", "Performance") or find("radio button", "Performance"),
                       10, what="the Performance tab"))
        wait_for(lambda: find_text("Purser could not reach your server"), 30,
                 what="Performance saying the server cannot be reached")
        evidence.append(d.screenshot("live-lost-performance"))
        m = mark()
        control("/_suite/live", {"action": "away", "on": False})
        live_wait(m, "live_state", lambda e: e["state"] == "open", timeout=45, what="the socket back")
        wait_for(lambda: find_text("Purser could not reach your server") is None, 20,
                 what="Performance's answer")
        facts["performance_came_back"] = True
        evidence.append(d.screenshot("live-back-performance"))
        sidebar_go(START_ACCOUNT, "account")

        # 6. The grant is revoked: the socket closes with 4401, the refresh is refused, and the
        #    app returns to sign-in with the server kept.
        m = mark()
        control("/_suite/live", {"action": "revoke"})
        live_wait(m, "live_unauthorized", what="the 4401 close")
        live_wait(m, "access_ended", timeout=10, what="the refresh refused")
        # The status line and the sign-in form can reach AT-SPI in separate frames.
        wait_for(lambda: "not signed in" in status("Server") and
                 find("button", "Sign in with your browser"), 10, what="the sign-in step")
        facts["revocation_closes_socket"] = True
        facts["back_to_sign_in_server_kept"] = "purser.suite.test:8443" in status("Server")
        facts["status_line_off"] = status("Live updates") == "Live updates: off"
        evidence.append(d.screenshot("live-revoked"))
    finally:
        try:
            control("/_suite/live", {"action": "away", "on": False})
            control("/_suite/live", {"action": "refuse", "on": False})
            # Leave the shared server as the next desktop expects it: the seeded rows only.
            facts["writes_removed_info"] = control("/_suite/cleanup", {})
        except Exception as exc:
            facts["writes_removed_info"] = f"cleanup failed: {exc}"
    ok = all(v for k, v in facts.items() if not k.endswith(("_s", "_info")))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


def check_attention(d: Desktop, args) -> dict:
    """Needs attention (#10) against the test server: two late bills seeded on the shared
    account appear with every type the server counts as a heading; the one-time bill is
    cancelled by keyboard (its number keys) where the suite can type, the monthly one skipped by
    pointer (its buttons through the accessibility tree); each write lands (200) and the count
    follows, in the page and in the sidebar's Needs attention item. The monthly bill's Edit
    schedule opens its schedule's form on Bills & income (L35). The seeded bills are removed at
    the end, so the next desktop sees the seeded account only."""
    facts: dict = {}
    evidence = ["app-report.jsonl", "../server/stub.log"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    nav = lambda: find("list box", "Pages and accounts")
    seeded = control("/_suite/attention", {"action": "seed"})
    facts["seeded_late_info"] = seeded.get("rows")
    try:
        m = mark()
        click(wait_for(inside(nav, "list item", "Needs attention"), 10, what="the sidebar item"))
        wait_event(m, "page_shown", lambda e: e["route"] == "needs-attention", what="the page")

        def late(e, n):
            return any(t["key"] == "late_bills" and (t["count"] or 0) >= n for t in e["types"])
        first = wait_event(m, "attention_summary", lambda e: late(e, 2) and e["account"] == "",
                           timeout=40, what="the seeded late bills in the summary")
        facts["late_bills_counted"] = True
        counted = first["counted"]
        box = lambda: find("list box", "Needs attention")
        # Every type the server counts has its heading (a list item named by its title), and
        # both seeded bills are listed (the bills arrive in their own read, after the summary).
        bills = [p for p, _, _ in ATTENTION_PAYEES]
        names_now = lambda: [n.get_name() or "" for n in find_all("list item", box())]
        try:
            wait_for(lambda: all(any(n.startswith(b) for n in names_now()) for b in bills), 20,
                     what="both seeded bills listed")
            facts["both_bills_listed"] = True
        except TimeoutError:
            facts["both_bills_listed"] = False
        names = names_now()
        missing = [t["title"] for t in first["types"] if not any(n.startswith(t["title"]) for n in names)]
        facts["a_heading_per_type"] = not missing
        facts["headings_missing_info"] = missing
        sidebar = lambda: (find("list item", "Needs attention", nav()) or None)
        facts["sidebar_count_shown"] = f"{counted} item" in (sidebar().get_name() or "")
        evidence.append(d.screenshot("attention"))

        # Keyboard: the first bill focused (a click focuses its card), 3 is Cancel planned
        # payment, which opens its panel; 1 there confirms.
        def cancelled(m2, payee):
            return wait_event(m2, "attention_action", lambda e: e["path"].endswith("/skip") and e["status"] == 200,
                              timeout=20, what=f"{payee} cancelled")
        def tap(node_fn, what, m0, action):
            """Click until the app reports the press: a click can land on a node the app just
            replaced (a bill leaving the list redraws it)."""
            for _ in range(3):
                try:
                    click(wait_for(node_fn, 15, what=what))
                    return wait_event(m0, "attention_press", lambda e: e.get("action") == action,
                                      timeout=4, what=what)
                except Exception:
                    time.sleep(0.5)
            raise TimeoutError(f"{what}: no press reported")

        water, gym = bills
        if d.has_keyboard_injection():
            ensure_keyboard(d)
            m2 = mark()
            # Focus the card through AT-SPI (a click lands at its centre, which may be a button).
            wait_for(inside(box, "list item", water), 10, what="the first bill").grab_focus()
            time.sleep(0.5)
            d.press("3")
            wait_event(m2, "attention_press", lambda e: e.get("action") == "Cancel planned payment",
                       what="3 pressed the third button")
            # The panel reads the row before it offers its button: wait for it.
            wait_for(inside(lambda: region(f"Cancel planned payment: {water}"), "button",
                            "Cancel planned payment"), 15, what="the loaded panel")
            d.press("1")
            cancelled(m2, water)
            facts["keyboard_cancelled"] = True
        else:
            facts["keyboard_info"] = f"no keyboard injection on {d.name}: both by pointer"
            m2 = mark()
            tap(lambda: button(f"Cancel planned payment: {water}"), "the button", m2, "Cancel planned payment")
            tap(inside(lambda: region(f"Cancel planned payment: {water}"), "button", "Cancel planned payment"),
                "the panel's button", mark(), "Cancel planned payment")
            cancelled(m2, water)
        # Edit schedule on the monthly bill opens its schedule's form on Bills & income (the
        # web's /schedules?edit=, L35); the form's Cancel closes it and the sidebar goes back.
        # Whether the button is drawn outside the list's view decides which path a click takes:
        # a press for a control out of view must reach it through its own listener, not as a
        # synthetic mouse press at its centre (#28). The server's order decides it; record it.
        facts["edit_schedule_out_of_view_info"] = out_of_view(
            wait_for(lambda: button(f"Edit schedule: {gym}"), 15, what="Edit schedule"), box())
        m4 = mark()
        tap(lambda: button(f"Edit schedule: {gym}"), "Edit schedule", m4, "Edit schedule")
        link = wait_event(m4, "bills_edit_link", lambda e: True, timeout=20, what="the schedule link followed")
        facts["edit_schedule_info"] = link
        facts["edit_schedule_opened"] = link.get("opened") is True
        wait_event(m4, "bills_sheet", lambda e: e.get("open") == "edit", what="the schedule's form")
        time.sleep(0.6)
        evidence.append(d.screenshot("attention-edit-schedule"))
        m5 = mark()
        click(wait_for(inside(lambda: dialog(f"Edit {gym}"), "button", "Cancel"), 10, what="the form's Cancel"))
        wait_event(m5, "bills_sheet", lambda e: e.get("open") is None, what="the form closed")
        click(wait_for(inside(nav, "list item", "Needs attention"), 10, what="the sidebar item"))
        wait_event(m5, "page_shown", lambda e: e["route"] == "needs-attention", what="Needs attention again")
        # Pointer: the monthly bill's Skip this payment, then the panel's.
        skip = "Skip this payment"
        m3 = mark()
        tap(lambda: button(f"{skip}: {gym}"), "the second bill's button", m3, skip)
        tap(inside(lambda: region(f"{skip}: {gym}"), "button", skip), "the panel's button", mark(), skip)
        cancelled(m3, gym)
        facts["pointer_cancelled"] = True
        # The count follows: the page's summary and the sidebar's item.
        after = wait_event(m2, "attention_summary", lambda e: e["account"] == "" and e["counted"] == counted - 2,
                           timeout=20, what="the count to drop by two")
        facts["count_followed"] = bool(after)
        wait_for(lambda: f"{counted - 2} item" in (sidebar().get_name() or "") or counted - 2 == 0, 10,
                 what="the sidebar's count")
        facts["sidebar_count_followed"] = True
        evidence.append(d.screenshot("attention-after"))
    finally:
        try:
            facts["cleanup_info"] = control("/_suite/attention", {"action": "cleanup"})
        except Exception as exc:
            facts["cleanup_info"] = f"cleanup failed: {exc}"
    ok = all(v for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


def out_of_view(node, container):
    """True when `node` lies outside `container`'s drawn area (scrolled out of a list's view),
    None when either has no extents."""
    try:
        a = node.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        b = container.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    except Exception:
        return None
    return a.y + a.height <= b.y or a.y >= b.y + b.height


def region(name: str):
    """A panel (a named region: AT-SPI says landmark or section) named `name`."""
    root = app_node()
    if root is None:
        return None
    for n in walk(root, max_depth=16):
        try:
            if n.get_role_name() in ("landmark", "section", "panel") and n.get_name() == name:
                return n
        except Exception:
            continue
    return None


# The stub's seeded late bills (tests/desktop/server/stub/stub.py ATTENTION_BILLS): the first
# one-time, the second monthly.
ATTENTION_PAYEES = [("Suite Water Utility", "-48.10", 9), ("Suite Gym Annual", "-120.00", 7)]


# ---- the Accounts list (issue #12) -------------------------------------------------------------------

def accounts_list():
    return find("list box", "Accounts,")


def check_accounts(d: Desktop, args) -> dict:
    """The Accounts list: groups with their counts and exact subtotals read from the server and
    spoken; Show hidden reads again; a group header folds and unfolds; a server-side write
    changes a balance in place and glows; an account opens its page. Pointer paths through the
    accessibility tree, confirmed by the app's report."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    nav = lambda: find("list box", "Pages and accounts")
    try:
        m = mark()
        click(wait_for(inside(nav, "list item", "All accounts"), 10, what="All accounts"))
        loaded = wait_event(m, "accounts_loaded", lambda e: e["source"] == "server", timeout=30,
                            what="the accounts to load")
        facts["groups_info"] = loaded["groups"]
        banking = next((g for g in loaded["groups"] if g["key"] == "banking"), None)
        facts["banking_group_read"] = bool(banking and banking["count"] >= 1 and banking["subtotal"])
        names = wait_for(lambda: [n.get_name() for n in find_all("list item", accounts_list())]
                         if accounts_list() is not None else None, 10, what="the accounts list")
        facts["spoken_info"] = names[:6]
        facts["group_header_spoken"] = any(n.startswith("Banking, ") and n.endswith(", expanded")
                                           for n in names)
        facts["account_spoken"] = any(n.startswith(f"{START_ACCOUNT}, Checking, ") for n in names)
        time.sleep(0.5)
        evidence.append(d.screenshot("accounts"))

        # Show hidden reads hidden accounts too; off again for the screenshots that follow.
        for on in (True, False):
            m = mark()
            click(wait_for(lambda: find("check box", "Show hidden"), 10, what="Show hidden"))
            wait_event(m, "accounts_loaded", lambda e: e["show_hidden"] is on, timeout=15,
                       what=f"Show hidden {on}")
        facts["show_hidden_reads_again"] = True

        # A group header folds its accounts, and unfolds them.
        for open_after in (False, True):
            m = mark()
            click(wait_for(inside(accounts_list, "list item", "Banking, "), 10, what="the Banking header"))
            wait_event(m, "accounts_group", lambda e: e["group"] == "banking" and e["open"] is open_after,
                       what=f"Banking open={open_after}")
        facts["group_folds"] = True

        # A server-side write changes the account's balance in place, and it glows.
        if live_state() == "open":
            m = mark()
            w = control("/_suite/write", {"payee": "Fourth Coffee", "amount": "-6.40", "status": "posted"})
            ev = live_wait(m, "accounts_live", lambda e: not e["caught_up"] and e["glowing"], timeout=10,
                           what="the balance to change on the Accounts list")
            facts["balance_latency_s"] = round(ev["t"] - w["committed"], 3)
            facts["balance_glows"] = True
            try:
                facts["glow_spoken_info"] = wait_for(
                    lambda: next((n.get_name() for n in find_all("list item", accounts_list())
                                  if "just changed" in (n.get_name() or "")), None), 3,
                    what="the changed row in the tree")
            except TimeoutError:
                facts["glow_spoken_info"] = None
            evidence.append(d.screenshot("accounts-live"))
        else:
            facts["balance_glows_info"] = f"skipped: live socket {live_state() or 'not open'}"

        # An account opens its page.
        m = mark()
        click(wait_for(inside(accounts_list, "list item", f"{START_ACCOUNT}, "), 10, what="the account"))
        facts["account_opens"] = bool(wait_event(m, "page_shown", lambda e: e["route"] == "account",
                                                 what="the account page"))
    finally:
        # The next desktop must see the seeded rows only: a write left behind fails the check.
        try:
            left = control("/_suite/cleanup", {})
            facts["writes_removed_info"] = left
            facts["no_writes_left"] = left.get("left") == 0
        except Exception as exc:
            facts["writes_removed_info"] = f"cleanup failed: {exc}"
            facts["no_writes_left"] = False
    ok = all(v for k, v in facts.items() if not k.endswith(("_s", "_info")))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- the sidebar's groups (issue #51) ----------------------------------------------------------------

def check_sidebar_groups(d: Desktop, args) -> dict:
    """The sidebar's group headings set off from each other (DESIGN.md L54): the suite's server
    has one account, so the app is restarted on its own synthetic data (several groups, Credit
    cards' negative subtotal, Investments' sub-groups) for a screenshot that is an approved
    reference, then restarted as it was (the pairing and the keyring stay)."""
    facts: dict = {}
    evidence = []
    proc, extra = APP_PROC
    try:
        relaunch_with = {**(extra or {}), "PURSER_SYNTHETIC": "1", "PURSER_SYNTHETIC_ROWS": "200",
                         "PURSER_START": "accounts"}
        APP_PROC[1] = relaunch_with
        relaunch(d, args)
        nav = lambda: find("list box", "Pages and accounts")
        names = wait_for(lambda: [n.get_name() for n in find_all("list item", nav())]
                         if nav() is not None else None, 15, what="the sidebar's list")
        facts["groups_info"] = [n for n in names if n.endswith(("expanded", "collapsed"))]
        facts["several_groups"] = len(facts["groups_info"]) >= 3
        facts["credit_cards_spoken"] = any(n.startswith("Credit cards, -") for n in names)
        time.sleep(1.0)
        evidence.append(d.screenshot("sidebar-groups"))
    finally:
        APP_PROC[1] = extra
        m = mark()
        relaunch(d, args)
        facts["restarted_on_the_server"] = bool(wait_for(lambda: "signed in" in status("Server"), 30,
                                                          what="the app signed in again"))
        # The checks that follow read the latest agent summary (agent: "disconnected"): wait for
        # the restarted app's own, so the synthetic app's ("never") is not the latest.
        facts["agent_summary_info"] = wait_event(m, "agent_summary", timeout=40,
                                                 what="the restarted app's agent summary")["state"]
    ok = all(v for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- the account page and register (issue #7) ------------------------------------------------------

def register_box():
    return find("list box", REGISTER)


def named_exactly(name: str, root=None):
    """Any node whose name is exactly `name` ("All" is not "All accounts")."""
    root = root or app_node()
    if root is None:
        return None
    for n in walk(root, max_depth=14):
        try:
            if (n.get_name() or "") == name:
                return n
        except Exception:
            continue
    return None


def check_sorting(d: Desktop, box, query: list, event: str, shot: str) -> dict:
    """The headers of the list `box()` (server #1589): Payee and Amount sort on a press and say so,
    Date returns to the usual order; the rows are the server's own sorted read, in its order. With a
    server that does not sort, the headers are plain words."""
    api = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    read = lambda more: api.call("GET", "/transactions?" + urllib.parse.urlencode([*query, ("limit", "50"), *more]))
    if "next_cursor" not in read([]):
        return {"plain_headers_without_a_sorting_server": find("button", "Sort by ") is None}
    facts: dict = {}
    head = lambda name: named_exactly(f"Sort by {name}")
    usual = "Sort by Date, sorted descending"
    facts["the_usual_order_is_said"] = bool(wait_for(lambda: named_exactly(usual), 10, what="Date's header"))
    for column, direction, said in (("payee", "asc", "ascending"), ("amount", "desc", "descending")):
        name = column.capitalize()
        m = mark()
        click(wait_for(lambda: head(name), 10, what=f"{name}'s header"))
        wait_event(m, event, timeout=60, what=f"the list sorted by {column}")
        facts[f"{column}_says_its_order"] = bool(
            wait_for(lambda: named_exactly(f"Sort by {name}, sorted {said}"), 10, what=f"{name}'s order"))
        server = read([("sort", column), ("direction", direction)])["items"]
        time.sleep(0.8)
        names = [n.get_name() or "" for n in find_all("list item", box())]
        # Search says money in with "plus", the register without.
        mism = [(n, r.get("payee"), r["date"]) for n, r in zip(names, server)
                if not (long_day(r["date"]) in n and spoken_amount(r).removeprefix("plus ") in n)]
        facts[f"{column}_rows_are_the_servers"] = bool(names) and not mism
        facts[f"{column}_mismatch_info"] = mism[:5]
        facts[f"{column}_rows_say_no_balance"] = not any(", balance " in n for n in names)
        d.screenshot(f"{shot}-by-{column}")
    m = mark()
    click(wait_for(lambda: head("Date"), 10, what="Date's header"))
    wait_event(m, "register_loaded" if event == "register_read" else event, timeout=60, what="the usual order")
    facts["date_returns_to_the_usual_order"] = bool(
        wait_for(lambda: named_exactly(usual), 10, what="Date's header"))
    return facts


def check_register(d: Desktop, args) -> dict:
    """The account page against the test server: the register reads the first page only and
    says "Showing 1–200 of N"; the views, Status, Needs review and Show voided read again; a
    row's menu starts with the agent's items; its History opens in the side sheet; Add
    transaction opens and cancels; the keyboard reaches the rows, the menu and the search where
    the suite can type. Pointer paths through the accessibility tree, confirmed by the app's
    report. Read-only: nothing is written to the shared server."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    nav = lambda: find("list box", "Pages and accounts")
    # From another page, so the account page opens afresh (an earlier check may have left it open).
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
    m = mark()
    click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    loaded = wait_event(m, "register_loaded", timeout=120, what="the register's first page")
    facts["first_page_seconds_s"] = loaded.get("seconds")
    if loaded.get("kept"):
        # The account was open before (L56): its kept rows show at once, then its first page is
        # read again; the count is the fresh read's.
        facts["reopened_at_once"] = loaded["seconds"] < 0.1
        loaded = wait_event(m, "register_refreshed", timeout=120, what="the first page read again")
        facts["refresh_seconds_info"] = loaded.get("seconds")
    facts["rows"] = loaded["rows"] == activity_rows() + suite_writes()
    showing = wait_for(lambda: find_text("Showing 1–200 of "), 15, what="the page footer")
    facts["footer_counts_per_page"] = (showing.get_name() or "").startswith(
        f"Showing 1–200 of {activity_rows() + suite_writes():,} transactions")
    box = wait_for(register_box, 10, what="the register")
    rows = wait_for(lambda: find_all("list item", register_box()) or None, 15, what="register rows")
    first = rows[0].get_name() or ""
    facts["row_spoken_info"] = first
    facts["row_spoken_with_position"] = bool(first) and "Loading" not in first
    # The register is the page's one scroll region (#50): its rows are in view.
    rows[0].grab_focus()
    time.sleep(0.8)
    evidence.append(d.screenshot("register"))

    def toggle(name: str, event_pred, what: str):
        m = mark()
        click(wait_for(lambda: named_exactly(name) or find_named(name + ",") or find_named(name + " "), 10, what=what))
        return wait_event(m, "register_read", event_pred, timeout=30, what=what) \
            if event_pred else None

    # The views and filters read again (each its own first page).
    not_cleared = toggle("Not cleared", lambda e: e["view"] == "unmatched", "Not cleared")
    facts["not_cleared_view"] = not_cleared["rows"] == (SEED_UPCOMING if marks_without_a_feed() else 0)
    upcoming = toggle("Upcoming", lambda e: e["view"] == "upcoming", "Upcoming")
    facts["upcoming_lists_the_uncleared_imports"] = upcoming["rows"] == SEED_UPCOMING
    m = mark()
    click(wait_for(lambda: named_exactly("All activity"), 10, what="All activity"))
    wait_event(m, "register_loaded", timeout=30, what="All activity")
    toggle("Pending", lambda e: e["view"] == "pending", "Pending")
    facts["status_pending"] = True
    m = mark()
    click(wait_for(lambda: named_exactly("All"), 10, what="All"))
    wait_event(m, "register_loaded", timeout=30, what="All")
    toggle("Needs review", lambda e: e["view"] == "all" and e["filtered"], "Needs review")
    m = mark()
    click(wait_for(lambda: named_exactly("Needs review") or find_named("Needs review, "), 10,
                   what="Needs review off"))
    wait_event(m, "register_loaded", timeout=30, what="Needs review off")
    facts["needs_review_toggles"] = True

    # The headers sort (#1589).
    api = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    account = next(a for a in api.call("GET", "/accounts") if a["name"] == START_ACCOUNT)["id"]
    statuses = [("status", "pending"), ("status", "posted"), ("status", "unmatched")]
    facts |= check_sorting(d, register_box, [("account", account), *statuses], "register_read", "register")

    # A row's menu: the agent's items first; History in the side sheet.
    # A row's accessible "click" opens it, as Enter does: its menu.
    m = mark()
    row = wait_for(lambda: find("list item", "", register_box()), 10, what="a register row")
    click(row)
    wait_event(m, "row_menu", lambda e: e.get("open") is True, what="the row's menu")
    menu = wait_for(lambda: find("menu", "More actions for"), 10, what="the menu")
    items = [n.get_name() for n in find_all("menu item", menu)]
    facts["menu_items_info"] = items
    facts["menu_agent_first"] = len(items) > 2 and items[0].startswith("Ask ") and items[1].startswith("Have ")
    time.sleep(0.3)
    evidence.append(d.screenshot("register-menu"))
    m = mark()
    click(wait_for(lambda: find("menu item", "History", menu), 10, what="History"))
    wait_event(m, "row_sheet", lambda e: e.get("sheet") == "history", what="the History sheet")
    sheet = wait_for(lambda: find("dialog", "History"), 10, what="the History sheet")
    facts["history_lines"] = bool(wait_for(lambda: find_all("list item", sheet) or None, 15,
                                           what="the history's lines"))
    evidence.append(d.screenshot("register-history"))
    m = mark()
    click(wait_for(inside(lambda: find("dialog", "History"), "button", "Close"), 10, what="Close"))
    wait_event(m, "row_sheet", lambda e: e.get("closed") is True, what="the sheet to close")

    # Add transaction opens its form and cancels.
    m = mark()
    click(wait_for(lambda: find_named("Add transaction, "), 10, what="Add transaction"))
    wait_event(m, "add_transaction", lambda e: e.get("open") is True, what="the Add form")
    facts["add_form"] = bool(wait_for(lambda: find("dialog", "Add transaction"), 10, what="the form"))
    click(wait_for(inside(lambda: find("dialog", "Add transaction"), "button", "Cancel"), 10, what="Cancel"))

    # The keyboard: j moves, Enter opens the menu, Esc closes it; `/` searches.
    if d.has_keyboard_injection():
        ensure_keyboard(d)
        wait_for(lambda: find("list item", "", register_box()), 10, what="a row").grab_focus()
        time.sleep(0.3)
        m = mark()
        d.press("j")
        d.press("enter")
        facts["keyboard_menu"] = bool(wait_event(m, "row_menu", lambda e: e.get("open") is True,
                                                 what="Enter to open the menu"))
        d.press("esc")

        # Ctrl+A: every row the filters match, counted and added by the server (#1590); j leaves it.
        m = mark()
        d.press("ctrl+a")
        said = wait_event(m, "selection_total", lambda e: e["all"], timeout=60, what="the selection's total")["words"]
        query = urllib.parse.urlencode([("account", account), *statuses])
        server = api.call("POST", f"/transactions/selection/totals?{query}", {})
        facts["select_all_info"] = said
        facts["select_all_counts_every_row"] = said.startswith(f"All {server['count']:,} selected")
        facts["select_all_total_is_the_servers"] = all(money(t["total"]) in said for t in server["totals"])
        time.sleep(0.5)
        evidence.append(d.screenshot("register-select-all"))
        d.press("j")

        # A payee completes in Add transaction (#1591): Down announces it, Enter takes it.
        d.press("n")
        sheet = lambda: find("dialog", "Add transaction")
        wait_for(inside(sheet, "combo box", "Payee"), 10, what="the Payee field")
        d.type_text("contoso")
        time.sleep(1.0)
        d.press("Down")
        moved = wait_for(lambda: find_text(", 1 of "), 10, what="the payee moved to, announced")
        payee = (moved.get_name() or "").split(", 1 of ")[0]
        facts["payee_announced_info"] = moved.get_name()
        evidence.append(d.screenshot("payee-list"))
        d.press("Return")
        typed = lambda: Atspi.Text.get_text(find("combo box", "Payee", sheet()), 0, -1)
        facts["payee_taken"] = bool(payee) and bool(wait_for(lambda: typed() == payee, 10,
                                                             what="the payee in its field"))
        d.press("esc")

        wait_for(lambda: find("list item", "", register_box()), 10, what="a row").grab_focus()
        time.sleep(0.3)
        m = mark()
        d.press("/")
        d.type_text("Contoso")
        searched = wait_event(m, "register_read", lambda e: e["filtered"], timeout=30, what="the search")
        facts["keyboard_search_info"] = searched["rows"]
        facts["keyboard_search"] = 0 < searched["rows"] < ROWS_EXPECTED
        d.press("ctrl+a")
        d.press("BackSpace")
        wait_event(m, "register_loaded", timeout=30, what="the search cleared")
        d.press("esc")
    else:
        facts["keyboard_info"] = "skipped: the suite cannot type on this desktop"
    # Leave the account page as a fresh visit shows it (the checks after this one use its chart).
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
    m = mark()
    click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    wait_event(m, "register_loaded", timeout=120, what="the register again")
    ok = all(v for k, v in facts.items() if not k.endswith(("_s", "_info")))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}



# ---- the account page's one scroll region (issue #50) ---------------------------------------------------

def chart_choice_files() -> list[str]:
    """Where the app keeps the chart's remembered choice: its config directory, natively or in
    the Flatpak's own."""
    base = os.environ.get("XDG_CONFIG_HOME") or os.path.expanduser("~/.config")
    files = [os.path.join(base, "purser-desktop", "account-page.toml")]
    if APP_FLATPAK:
        files.append(os.path.expanduser(f"~/.var/app/{APP_FLATPAK}/config/purser-desktop/account-page.toml"))
    return files


def fixed_parts() -> dict:
    """Where the account page's fixed parts are (window coordinates): the title, the register's
    top (its column heads) and the footer."""
    title = wait_for(lambda: find("heading", START_ACCOUNT), 10, what="the page title")
    footer = wait_for(lambda: find_text("Showing 1–"), 10, what="the footer")
    _, ty, _, th = extents(title)
    _, ry, _, _ = extents(wait_for(register_box, 10, what="the register"))
    _, fy, _, fh = extents(footer)
    return {"title": (ty, th), "register_top": ry, "footer": (fy, fh)}


def first_row_name() -> str:
    rows = find_all("list item", register_box())
    return (rows[0].get_name() or "") if rows else ""


def check_layout(d: Desktop, args) -> dict:
    """The account page's one scroll region (#50, L55) against the test server: a fresh visit
    with no choice made starts with the chart folded (the suite's windows are too short for it
    and eight register rows); the title, the register's column heads and the footer stay in view
    and keep their bounds while the wheel over the register (Sway and Hyprland, through a virtual
    pointer) and the keys (where the suite can type) move the register; the chart folds and
    unfolds by `g` and by the header's button (its click action), the register taking its room;
    the choice (shown) survives a restart. It ends with the chart hidden by choice, as the window
    alone would have it (the charts check shows it and hides it again). The agent panel (L55)
    docks after the restart beside a register at least its compact row wide (every suite window);
    on Sway, in a narrow floating window, it closes, opens over the page, which keeps its bounds,
    and Esc closes it; back in the tiling, Show panel docks it again."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    nav = lambda: find("list box", "Pages and accounts")
    # No choice made yet: the window decides. The page reads the file when it opens.
    for f in chart_choice_files():
        if os.path.exists(f):
            os.remove(f)
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
    m = mark()
    click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    wait_event(m, "register_loaded", timeout=120, what="the register's first page")
    wait_for(lambda: find("list item", "", register_box()), 15, what="register rows")
    # The window decides once the chart is drawn with its read (its real height). A register
    # kept from an earlier visit (L56) shows its rows before the chart's read lands.
    wait_event(m, "chart_loaded", timeout=120, what="the chart's read")
    time.sleep(1.0)
    first = events_since(m, "chart_shown")
    facts["chart_states_info"] = first
    facts["short_window_starts_folded"] = bool(first) and first[-1]["shown"] is False \
        and first[-1]["short_window"] is True and first[-1]["chosen"] is False
    facts["no_chart_while_folded"] = find("list box", "Balance,") is None
    facts["show_chart_button"] = find_named("Show chart, ") is not None
    evidence.append(d.screenshot("layout-folded"))

    fixed = fixed_parts()
    facts["fixed_info"] = fixed
    end = status_line_top()
    facts["footer_in_view"] = fixed["footer"][0] + fixed["footer"][1] <= end
    facts["title_in_view"] = fixed["title"][0] >= 0

    # The wheel over the register moves its rows, and nothing else.
    origin = app_window_origin(d)
    if origin is not None:
        pointer = Pointer(d)
        try:
            x, y, w, h = extents(register_box())
            before = first_row_name()
            pointer.move(origin[0] + x + w // 2, origin[1] + y + h // 2)
            time.sleep(0.3)
            pointer.scroll(10)
            try:
                wait_for(lambda: first_row_name() not in ("", before), 5, what="the register to scroll")
                facts["wheel_moves_the_register"] = True
            except TimeoutError:
                facts["wheel_moves_the_register"] = False
            facts["wheel_rows_info"] = [before, first_row_name()]
            facts["wheel_keeps_the_fixed_parts"] = fixed_parts() == fixed
            pointer.scroll(-10)
            time.sleep(0.5)
        finally:
            pointer.close()
    else:
        facts["wheel_info"] = f"skipped: no pointer the suite can drive on {d.name}"

    # The keys move the register's focus and rows, never the page.
    typing = d.has_keyboard_injection()
    if typing:
        ensure_keyboard(d)
        wait_for(lambda: find("list item", "", register_box()), 10, what="a row").grab_focus()
        time.sleep(0.3)
        before = first_row_name()
        for _ in range(12):
            d.press("j")
        d.press("Next")  # Page Down
        time.sleep(0.8)
        facts["keys_move_the_register"] = first_row_name() != before
        facts["keys_keep_the_fixed_parts"] = fixed_parts() == fixed
        d.press("Home")
        time.sleep(0.5)

        # `g` shows the chart: the register gives it room; again, it folds.
        m = mark()
        d.press("g")
        ev = wait_event(m, "chart_shown", lambda e: e["shown"] is True, what="g to show the chart")
        facts["key_shows_the_chart"] = ev["chosen"] is True and bool(
            wait_for(lambda: find("list box", "Balance,"), 10, what="the chart"))
        shown = fixed_parts()
        # (Where the parts above the register scroll, the chart comes into view: the title may
        # scroll away. The footer stays.)
        facts["shown_info"] = shown
        facts["chart_takes_room_from_the_register"] = shown["register_top"] > fixed["register_top"] \
            and shown["footer"] == fixed["footer"]
        m = mark()
        d.press("g")
        wait_event(m, "chart_shown", lambda e: e["shown"] is False, what="g to fold the chart")
        facts["key_folds_the_chart"] = probe(lambda: find("list box", "Balance,")) is None \
            and fixed_parts() == fixed
    else:
        facts["keys_info"] = f"skipped: the suite cannot type on {d.name}"

    # The pointer path: the header's button (its click action), both ways, ending shown.
    for want in (True, False, True):
        name = "Show chart, " if want else "Hide chart, "
        m = mark()
        click(wait_for(lambda: find_named(name), 10, what=name.rstrip(", ")))
        wait_event(m, "chart_shown", lambda e, want=want: e["shown"] is want, what=f"{name}to act")
    facts["button_folds_and_unfolds"] = bool(wait_for(lambda: find("list box", "Balance,"), 10,
                                                      what="the chart"))
    time.sleep(1.0)
    evidence.append(d.screenshot("layout-chart"))
    facts["choice_remembered_info"] = [open(f).read().strip() for f in chart_choice_files() if os.path.exists(f)]
    facts["choice_written"] = any("show_chart = true" in t for t in facts["choice_remembered_info"])

    # A restart keeps the choice: shown, though the window alone would fold it.
    m = mark()
    relaunch(d, args)
    wait_for(lambda: "signed in" in status("Server"), 60, what="the stored sign-in")
    wait_event(m, "register_loaded", timeout=180, what="the register after the restart")
    ev = wait_event(m, "chart_shown", what="the chart's state after the restart")
    facts["choice_survives_a_restart"] = ev["shown"] is True and ev["chosen"] is True
    facts["chart_after_restart"] = bool(wait_for(lambda: find("list box", "Balance,"), 20, what="the chart"))
    # Hidden by choice for the checks after this one: the register keeps its rows.
    m = mark()
    click(wait_for(lambda: find_named("Hide chart, "), 10, what="Hide chart"))
    wait_event(m, "chart_shown", lambda e: e["shown"] is False, what="Hide chart to act")
    facts["ends_hidden"] = probe(lambda: find("list box", "Balance,")) is None

    # The agent panel (L55). After the restart nothing is chosen: the panel is open where it
    # docks, leaving the register at least its narrowest complete row (the compact one), and
    # closed where it would lie over the page. Every suite window docks it; on Sway a narrow
    # floating window leaves less, and there the panel opens over the page, the register keeps
    # its bounds under it, and Esc closes it.
    register_now = lambda: extents(wait_for(register_box, 10, what="the register"))
    docked = button("Hide panel") is not None
    facts["panel_open_at_start_info"] = docked
    mode = last_event("agent_panel_mode")
    facts["panel_mode_info"] = mode
    if docked:
        row = mode["row"] if mode else 0.0
        facts["docked_with_a_complete_row"] = bool(mode) and mode["overlay"] is False \
            and register_now()[2] >= row - 2
    if d.name == "sway":
        m = mark()
        narrow_window(d, True)
        try:
            if docked:
                wait_event(m, "agent_panel", lambda e: e["open"] is False,
                           what="the panel to close as the window narrows")
            time.sleep(1.0)
            before = register_now()
            m = mark()
            click(wait_for(lambda: button("Show panel"), 10, what="Show panel"))
            over = wait_event(m, "agent_panel_mode", what="the panel's mode")
            facts["narrow_mode_info"] = over
            facts["panel_lies_over_the_page"] = over["overlay"] is True
            time.sleep(1.0)
            facts["register_keeps_its_bounds_under_it"] = register_now() == before
            evidence.append(d.screenshot("layout-panel-over"))
            m = mark()
            d.press("Escape")
            facts["esc_closes_it"] = bool(
                wait_event(m, "agent_panel", lambda e: e["open"] is False, what="the panel to close"))
        finally:
            narrow_window(d, False)
        # Back in the tiling, Show panel docks it again, as the later checks have it.
        time.sleep(1.0)
        m = mark()
        click(wait_for(lambda: button("Show panel"), 10, what="Show panel"))
        facts["it_docks_again"] = wait_event(m, "agent_panel_mode", what="the panel's mode")["overlay"] is False
    else:
        facts["panel_over_the_page_info"] = (
            f"the suite cannot narrow the window on {d.name}: the panel over the page runs in-process")
    if typing:
        KEYBOARD_READY.clear()
        ensure_keyboard(d)
    ok = all(v is True for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- Search every account (issue #37) -----------------------------------------------------------------

SEARCH_QUERY = "Contoso Coffee"
SEARCH_FIELD = "Search transactions in every account"


def search_results():
    return find("list box", "Results for ")


def open_search_page() -> None:
    """The palette's "Search…" (by its entry's click action: every desktop): the Search page with
    an empty field."""
    m = mark()
    click(wait_for(lambda: button("Commands"), 10, what="the Commands button"))
    wait_event(m, "overlay", lambda e: e["open"] == "palette", what="the palette to open")
    entry = wait_for(inside(lambda: dialog("Command palette"), "list item", "Search…"), 10,
                     what="Search… in the palette")
    m = mark()
    click(entry)
    wait_event(m, "page_shown", lambda e: e["route"] == "search", what="the Search page")


def run_search(d: Desktop, q: str, typed: bool) -> dict:
    """Search for `q` in the page's field (typed where the suite can type, else set through
    AT-SPI) and wait for the first page of results."""
    m = mark()
    field = wait_for(lambda: find("entry", SEARCH_FIELD), 10, what="the search field")
    if typed:
        field.grab_focus()
        time.sleep(0.3)
        d.type_text(q)
    elif not set_text(field, q):
        raise RuntimeError("the search field takes no text through AT-SPI")
    return wait_event(m, "search_results", lambda e: e["q"] == q, timeout=60, what="the results")


def check_search(d: Desktop, args) -> dict:
    """Search every account (#37) against the test server: the palette's "Search…" opens the page
    with its field; a search lists the rows the server answers to the same read (no account, the
    All activity statuses, `q`), in its order, each spoken with its date, the server's amount and
    its account; Orca reads a result row; a result's click opens its account's register at that
    row, selected; where the suite can type, the keyboard path: Enter from the field to the
    results, j, Esc back to the field, Enter, End and Enter open the oldest result, found deep in
    the 50,000-row register by its position. Read-only."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    api = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    keyboard = d.has_keyboard_injection()
    if keyboard:
        ensure_keyboard(d)

    # A search: the server's rows, in its order.
    open_search_page()
    read = run_search(d, SEARCH_QUERY, keyboard)
    query = urllib.parse.urlencode([("status", "pending"), ("status", "posted"), ("status", "unmatched"),
                                    ("limit", "200"),
                                    ("offset", "0"), ("q", SEARCH_QUERY)])
    server = api.call("GET", f"/transactions?{query}")
    facts["total_is_the_servers"] = read["total"] == server["total"] and server["total"] > 0
    facts["total_info"] = read["total"]
    wait_for(search_results, 15, what="the results list")
    names = wait_for(lambda: [n.get_name() or "" for n in find_all("list item", search_results())] or None,
                     15, what="result rows in the tree")
    rows = server["items"][: len(names)]
    mism = [(n, r.get("payee"), long_day(r["date"]), spoken_amount(r)) for n, r in zip(names, rows)
            if not ((r.get("payee") or "") in n and long_day(r["date"]) in n and spoken_amount(r) in n)]
    facts["rows_are_the_servers"] = bool(rows) and not mism
    facts["rows_mismatch_info"] = mism
    facts["rows_name_their_account"] = all(", in " in n for n in names)
    facts["first_row_info"] = names[0]
    time.sleep(0.5)
    evidence.append(d.screenshot("search"))

    # The headers sort (#1589).
    statuses = [("status", "pending"), ("status", "posted"), ("status", "unmatched")]
    facts |= check_sorting(d, search_results, [*statuses, ("q", SEARCH_QUERY)], "search_results", "search")

    # Orca reads a result: payee, amount, date and its account.
    start_orca()
    row = wait_for(lambda: (find_all("list item", search_results()) or [None] * 3)[2], 10,
                   what="a result in the tree")
    label = row.get_name() or ""
    parts = [p.strip() for p in label.split(", ")]
    payee, amount, date = parts[0], parts[1], ", ".join(parts[2:4])
    account = next((p[3:] for p in parts if p.startswith("in ")), "")
    m_speech = len(speech_lines())
    row.grab_focus()
    wait_for(lambda: payee in spoken_since(m_speech), 15, what="Orca to speak the result")
    time.sleep(1.0)
    said = spoken_since(m_speech)
    facts["orca_spoken_info"] = said
    facts["orca_reads_payee"] = payee in said
    facts["orca_reads_amount"] = amount.replace("minus ", "").replace("plus ", "") in said
    facts["orca_reads_date"] = date in said
    facts["orca_reads_account"] = bool(account) and account in said

    # A click (the accessibility tree's) opens the result in its account's register, selected.
    m = mark()
    row = wait_for(lambda: (find_all("list item", search_results()) or [None] * 2)[1], 10, what="a result")
    click(row)
    opened = wait_event(m, "item_opened", lambda e: e.get("page") == "search", what="the result to open")
    revealed = wait_event(m, "row_revealed", lambda e: e["id"] == opened["id"], timeout=60,
                          what="the row selected in its register")
    facts["click_opens_the_row"] = revealed["id"] == opened["id"]
    facts["click_how_info"] = revealed.get("how")
    time.sleep(0.5)
    evidence.append(d.screenshot("search-opened"))

    # The keyboard path, where the suite can type.
    if keyboard:
        open_search_page()
        run_search(d, SEARCH_QUERY, True)
        m = mark()
        d.press("Return")
        facts["enter_goes_to_results"] = bool(wait_event(m, "search_focus", lambda e: e["on"] == "results",
                                                         what="Enter to the results"))
        d.press("j")
        m = mark()
        d.press("Escape")
        facts["esc_goes_to_field"] = bool(wait_event(m, "search_focus", lambda e: e["on"] == "field",
                                                     what="Esc back to the field"))
        d.press("Return")
        d.press("End")
        time.sleep(1.0)
        m = mark()
        d.press("Return")
        opened = wait_event(m, "item_opened", lambda e: e.get("page") == "search", timeout=30,
                            what="Enter to open the oldest result")
        revealed = wait_event(m, "row_revealed", lambda e: e["id"] == opened["id"], timeout=90,
                              what="the oldest result selected in its register")
        facts["keyboard_opens_the_row"] = True
        facts["deep_row_found_by_position"] = revealed.get("how") == "position"
        facts["deep_row_info"] = revealed.get("row")
    else:
        facts["keyboard_info"] = "skipped: the suite cannot type on this desktop"

    # Leave the account page as a fresh visit shows it, as the register check does.
    nav = lambda: find("list box", "Pages and accounts")
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
    m = mark()
    click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    wait_event(m, "register_loaded", timeout=120, what="the register again")
    ok = all(v for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}

# ---- the Overview (issue #9) --------------------------------------------------------------------------

MONTH_NAMES = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
               "October", "November", "December"]


def long_day(iso: str) -> str:
    """`2026-12-13` as the app speaks a row's date: `December 13, 2026`."""
    y, m, d = (int(x) for x in iso[:10].split("-"))
    return f"{MONTH_NAMES[m - 1]} {d}, {y}"


def spoken_amount(row: dict) -> str:
    """A list row's amount as the app speaks it, from the server's row: a transfer read across
    accounts from its outgoing side (money out), money in with "plus", money out "minus"."""
    from decimal import Decimal
    d = Decimal(row.get("amount") or "0")
    if row.get("is_transfer") and row.get("transfer_account_path") and not row.get("split_account_path") and d > 0:
        d = -d
    if d > 0:
        return f"plus {money(str(d))}"
    if d < 0:
        return f"minus {money(str(-d))}"
    return money("0")


def check_overview(d: Desktop, args) -> dict:
    """The Overview (#9) against the test server: every part's read lands; Recent transactions
    and Coming up list the rows the server answers to the same reads, in the same order, each
    with its date and the amount the server sent; Coming up's forecast line names the lowest
    point of the checking account's balance read; the Needs attention card has a tab (or its one
    heading) for every problem or decide type the server counts; a recent row opens its account
    by pointer (the accessibility tree's click), and `a` on Coming up's first row asks about it
    where the suite can type."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    api = ScriptedAgent(os.environ["SUITE_PURSER"], os.environ["SUITE_AGENT_TOKEN"])
    nav = lambda: find("list box", "Pages and accounts")
    m = mark()
    click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
    wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")

    # Every read lands (the expected rows once the ledger day is known).
    reads = ["overview-connections", "overview-potential", "overview-budgets", "overview-schedules",
             "overview-accounts", "overview-names", "overview-categories", "overview-recent",
             "overview-expected"]
    landed = {}
    for name in reads:
        try:
            landed[name] = wait_event(m, "overview_read", lambda e, n=name: e["read"] == n, timeout=40,
                                      what=f"the {name} read")
        except TimeoutError:
            landed[name] = None
    failed = {k: (v["error"] if v else "never read") for k, v in landed.items() if not v or not v["ok"]}
    facts["every_read_landed"] = not failed
    facts["reads_failed_info"] = failed

    def compare(box_name: str, rows: list[dict], key: str) -> None:
        box = wait_for(lambda: find("list box", box_name), 20, what=f"the {box_name} list")
        names = [n.get_name() or "" for n in find_all("list item", box)][: len(rows)]
        facts[f"{key}_info"] = names
        facts[f"{key}_count_is_the_servers"] = len(names) == len(rows)
        mism = [(n, long_day(r["date"]), spoken_amount(r)) for n, r in zip(names, rows)
                if not (n.startswith(long_day(r["date"])) and spoken_amount(r) in n)]
        facts[f"{key}_rows_are_the_servers"] = not mism
        facts[f"{key}_mismatch_info"] = mism

    # Recent transactions: the server's answer to the app's own read.
    if landed.get("overview-recent"):
        recent = api.call("GET", landed["overview-recent"]["path"])["items"]
        if recent:
            compare("Recent transactions,", recent, "recent")
        else:
            facts["recent_info"] = "the server has no pending or posted rows"
    # Coming up: the soonest expected rows (the list is newest first: its end when they do not
    # all fit), soonest first.
    if landed.get("overview-expected"):
        path = landed["overview-expected"]["path"]
        page = api.call("GET", path)
        if page["total"] > 8:
            page = api.call("GET", f"{path}&offset={page['total'] - 8}")
        expected = list(reversed(page["items"]))
        if expected:
            compare("Expected transactions,", expected, "coming")
        else:
            facts["coming_info"] = "the server expects nothing in the next 30 days"
    # The forecast line: the stub's balance read (the synthetic one until the suite's server has
    # the chart reads) names its lowest point.
    with open(os.path.join(CHART_READS, "balance.json")) as fh:
        lowest = money(json.load(fh)["tiles"]["lowest"]["value"])
    line = None
    try:
        line = wait_for(lambda: next((n.get_name() for n in find_all("list item", find("list box", "Expected transactions,"))
                                      if f"lowest {lowest} on" in (n.get_name() or "")
                                      or f"stays above {lowest}" in (n.get_name() or "")), None),
                        30, what="the forecast line")
    except Exception:
        pass
    facts["forecast_line_info"] = line
    facts["forecast_line_names_the_lowest"] = line is not None

    # Needs attention: a tab for every problem or decide type the server counts.
    summary = last_event("attention_summary")
    types = [t for t in (summary or {}).get("types", []) if t.get("level") in ("problem", "decide")]
    card = lambda: region("Needs attention")
    def named(title: str) -> bool:
        root = card()
        return root is not None and any(title in (n.get_name() or "") for n in walk(root, max_depth=12))
    missing = [t["title"] for t in types if not named(t["title"])]
    facts["a_tab_per_type"] = summary is not None and not missing
    facts["tabs_missing_info"] = missing
    time.sleep(0.5)
    evidence.append(d.screenshot("overview"))

    # Keyboard: Coming up's first row, focused, is what `a` asks about (Enter opening its
    # account runs in-process: a visit here would start a second 50,000-row register read).
    if d.has_keyboard_injection() and facts.get("coming_count_is_the_servers"):
        ensure_keyboard(d)
        first = find("list item", "", find("list box", "Expected transactions,"))
        first.grab_focus()
        time.sleep(0.5)
        m = mark()
        d.press("a")
        try:
            asked = wait_event(m, "agent_ask", lambda e: e["kind"] == "Ask", what="a on a Coming up row")
            facts["a_asks_about_the_row"] = asked["anchor_kind"] in ("transaction", "schedule_item")
            facts["asked_info"] = asked["anchor"]
        except TimeoutError as exc:
            facts["a_asks_about_the_row"] = f"no: {exc}"
        m = mark()
        d.press("Escape")
        wait_event(m, "overlay", lambda e: e["open"] is None, what="Esc closes the Ask popover")

    # Pointer: a recent row opens its account. The accessibility tree's click presses the
    # row's centre, so the row is focused first (as a screen reader moves to it), which scrolls
    # its part into view; a click can land on a node the app just replaced, so try again.
    if facts.get("recent_count_is_the_servers"):
        m = mark()
        last = None
        for _ in range(3):
            try:
                row = wait_for(lambda: find("list item", "", find("list box", "Recent transactions,")), 10,
                               what="a recent row")
                row.grab_focus()
                time.sleep(0.8)
                click(row)
                last = wait_event(m, "page_shown", lambda e: e["route"] == "account", timeout=5,
                                  what="the account page")
                break
            except Exception as exc:
                last = f"no: {exc}"
        facts["click_opens_the_account"] = True if isinstance(last, dict) else last
    # Back to the account page, which the agent, orca and live checks use next (as the charts
    # check leaves it).
    if (last_event("page_shown") or {}).get("route") != "account":
        click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
    ok = all(v is True for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- the split card and Coming up's occurrence (#39) ----------------------------------------------

def app_window_origin(d: Desktop):
    """The app window's top-left in the compositor's layout (Sway, Hyprland), for pointer moves."""
    app_ids = ("io.github.mlamoure.Purser", "purser-desktop")
    if d.name == "sway":
        def nodes(n):
            yield n
            for c in n.get("nodes", []) + n.get("floating_nodes", []):
                yield from nodes(c)
        tree = json.loads(run("swaymsg -t get_tree"))
        w = next(n for n in nodes(tree) if n.get("app_id") in app_ids)
        return w["rect"]["x"] + w["window_rect"]["x"], w["rect"]["y"] + w["window_rect"]["y"]
    if d.name == "hyprland":
        w = next(c for c in json.loads(run("hyprctl clients -j")) if c.get("class") in app_ids)
        return w["at"][0], w["at"][1]
    return None


def layout_size(d: Desktop):
    """The compositor's layout (its one output) in logical pixels."""
    if d.name == "sway":
        o = next(o for o in json.loads(run("swaymsg -t get_outputs")) if o.get("active"))
        return o["rect"]["x"] + o["rect"]["width"], o["rect"]["y"] + o["rect"]["height"]
    m = json.loads(run("hyprctl monitors -j"))[0]
    scale = m.get("scale") or 1
    return m["x"] + int(m["width"] / scale), m["y"] + int(m["height"] / scale)


class Pointer:
    """A virtual pointer on Sway or Hyprland (checks/wl_pointer.py), alive until closed: the
    headless seat has no pointer otherwise, so nothing could be hovered."""

    def __init__(self, d: Desktop):
        self.d = d
        self.size = layout_size(d)
        self.proc = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(__file__), "wl_pointer.py")],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                     text=True)
        line = self.proc.stdout.readline().strip()
        if line != "ready":
            raise RuntimeError(f"wl_pointer did not start: {line!r} {self.proc.stderr.read()[:300]!r}")

    def move(self, x: int, y: int) -> None:
        self.proc.stdin.write(f"move {x} {y} {self.size[0]} {self.size[1]}\n")
        self.proc.stdin.flush()
        if self.proc.stdout.readline().strip() != "moved":
            raise RuntimeError("wl_pointer did not move")

    def scroll(self, clicks: int) -> None:
        self.proc.stdin.write(f"scroll {clicks}\n")
        self.proc.stdin.flush()
        if self.proc.stdout.readline().strip() != "scrolled":
            raise RuntimeError("wl_pointer did not scroll")

    def close(self) -> None:
        try:
            self.proc.stdin.close()
            self.proc.wait(timeout=5)
        except Exception:
            self.proc.kill()


def hover_along(d: Desktop, node_fn, opened, while_open=lambda: None):
    """With a virtual pointer, scroll the page so the row `node_fn()` finds is in view, then rest
    the pointer at points along it (the split's text is somewhere in the row) until `opened()`
    returns something; None where there is no pointer (only Sway and Hyprland) or nothing
    opened. The pointer leaves with the call."""
    origin = app_window_origin(d)
    if origin is None:
        return None
    pointer = Pointer(d)
    try:
        e = node_fn().get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        pointer.move(origin[0] + e.x + e.width // 2, origin[1] + pointer.size[1] // 2)
        # The Overview's last part sits below the fold on a small output: wheel down until the
        # row is in view.
        for _ in range(12):
            if origin[1] + e.y + e.height < pointer.size[1] - 24:
                break
            pointer.scroll(5)
            time.sleep(0.6)
            e = node_fn().get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        log(f"hover: the row at x={e.x} y={e.y} w={e.width} h={e.height}, window at {origin}, "
            f"output {pointer.size}")
        # Across the whole row in small steps: the columns move with the window's width and font.
        for x in range(e.x + 8, e.x + e.width - 8, 14):
            pointer.move(origin[0] + x, origin[1] + e.y + e.height // 2)
            try:
                found = wait_for(opened, 0.6, interval=0.1, what="the card on hover")
            except TimeoutError:
                continue
            log(f"hover: the card opened at x={x}")
            while_open()
            return found
        now = node_fn().get_component_iface().get_extents(Atspi.CoordType.WINDOW)
        log(f"hover: no card along the row, which is now at y={now.y}")
        d.screenshot("hover-nothing-opened")
        return None
    finally:
        pointer.close()


def check_split(d: Desktop, args) -> dict:
    """The split card (#39, server decision 210) against the test server: the stub seeds a
    manual pending row split into an income line and an expense line, and a one-time schedule
    whose occurrence was moved two days before its slot. On the Overview and in the register the
    split row's accessible name carries the grouped card (Income and Expenses with their
    subtotals, the bank total); keyboard focus opens the card (the app's `split_card` event),
    Orca reads it, Esc closes it (where the suite can type), and the pointer resting on the
    split's cell opens it (Sway and Hyprland, through a virtual pointer: checks/wl_pointer.py).
    Coming up's row, asked about with `a` (where the suite can type), carries its occurrence's
    date, not the row's. The cleanup unsplits and voids the row and ends the schedule."""
    facts: dict = {}
    evidence = ["app-report.jsonl", "speech.log"]
    server = status("Server")
    if "signed in" not in server or "not signed in" in server:
        return {"status": "fail", "error": "needs the signin check first"}
    start_orca()
    seed = control("/_suite/split", {"action": "seed"})
    facts["seed_info"] = seed
    payee, row_id = seed["payee"], seed["row"]
    card_words = ("Split into 2 lines", "Income plus $30.00", "Expenses minus $130.00",
                  "Paid from Everyday Checking minus $100.00")
    try:
        nav = lambda: find("list box", "Pages and accounts")
        m, ms = mark(), len(speech_lines())
        click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
        wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")

        # Recent transactions: the split row's name is the card in words.
        recent = lambda: find("list box", "Recent transactions,")
        def split_row():
            box = recent()
            # The row arrives once with its category, then split (two writes): wait for the split.
            return next((n for n in find_all("list item", box)
                         if payee in (n.get_name() or "") and "Split into" in (n.get_name() or "")), None) \
                if box is not None else None
        row = wait_for(split_row, 40, what="the split row in Recent transactions")
        # The names (categories, accounts) are reads of their own: let them land.
        try:
            row = wait_for(lambda: (lambda r: r if r is not None and all(w in (r.get_name() or "") for w in card_words)
                                    else None)(split_row()), 15, what="the row's name with the card")
        except TimeoutError:
            row = split_row() or row
        name = row.get_name()
        facts["overview_name_info"] = name
        facts["overview_name_has_the_card"] = all(w in name for w in card_words)

        # Keyboard focus opens the card; Orca reads it (what it said since the Overview opened:
        # its speech can come before the focus event the check waits for).
        m = mark()
        row.grab_focus()
        opened = wait_event(m, "split_card", lambda e: e["page"] == "overview" and e["open"] == row_id,
                            timeout=15, what="the card on keyboard focus")
        facts["overview_card_on_focus"] = opened["by"] == "keyboard"
        try:
            wait_for(lambda: "Paid from Everyday Checking" in spoken_since(ms), 15, what="Orca to read the card")
        except TimeoutError:
            pass
        said = spoken_since(ms)
        facts["orca_info"] = said[:800]
        # Speech normalizes the signs and the numbers: the card's words and figures, piece by piece.
        facts["orca_reads_the_card"] = all(w in said for w in (
            "Split into 2 lines", "Income", "$30.00", "Expenses", "$130.00", "Paid from Everyday Checking",
            "$100.00"))
        time.sleep(0.5)
        evidence.append(d.screenshot("split-card-overview"))
        if d.has_keyboard_injection():
            ensure_keyboard(d)
            m = mark()
            d.press("Escape")
            try:
                wait_event(m, "split_card", lambda e: e["page"] == "overview" and e["open"] is None
                           and e["closed"] == row_id, what="Esc to close the card")
                facts["esc_closes_the_card"] = True
            except TimeoutError as exc:
                facts["esc_closes_the_card"] = f"no: {exc}"

        # Coming up: the moved occurrence, asked about, carries its occurrence's date.
        coming = lambda: find("list box", "Expected transactions,")
        def occurrence_row():
            box = coming()
            return next((n for n in find_all("list item", box)
                         if seed["schedule_payee"] in (n.get_name() or "")), None) if box is not None else None
        occ = wait_for(occurrence_row, 40, what="the moved occurrence in Coming up")
        facts["coming_name_info"] = occ.get_name()
        if d.has_keyboard_injection():
            occ.grab_focus()
            # The schedule's read lands just after the row: give it a moment.
            time.sleep(1.5)
            m = mark()
            d.press("a")
            try:
                asked = wait_event(m, "agent_ask", lambda e: e["kind"] == "Ask", what="a on the occurrence")
                target = asked.get("target") or {}
                facts["anchor_info"] = target
                facts["anchor_carries_the_occurrence_date"] = (
                    target.get("kind") == "schedule_item" and target.get("schedule_id") == seed["schedule"]
                    and target.get("occurrence_date") == seed["occurrence_date"]
                    and seed["occurrence_date"] != seed["moved_to"])
            except TimeoutError as exc:
                facts["anchor_carries_the_occurrence_date"] = f"no: {exc}"
            m = mark()
            d.press("Escape")
            wait_event(m, "overlay", lambda e: e["open"] is None, what="Esc closes the Ask popover")
        else:
            facts["anchor_info"] = "the suite cannot type here: `a` runs in-process (app/tests/overview_page.rs)"

        # Pointer: with the focus elsewhere, resting on the split's category opens its card.
        if d.name in ("sway", "hyprland"):
            # Another recent row takes the focus, so the keyboard's card closes.
            other = next(n for n in find_all("list item", recent()) if payee not in (n.get_name() or ""))
            other.grab_focus()
            time.sleep(0.5)
            m = mark()
            opened = hover_along(d, split_row, lambda: next(
                (e for e in events_since(m, "split_card")
                 if e["page"] == "overview" and e["open"] == row_id and e["by"] == "pointer"), None),
                while_open=lambda: (time.sleep(0.5), evidence.append(d.screenshot("split-card-hover"))))
            facts["overview_card_on_hover"] = opened is not None
        else:
            facts["hover_info"] = "no pointer the suite can move on this desktop: hover runs in-process"

        # The register: the same card on the account page.
        m = mark()
        click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
        def register_row():
            box = find("list box", REGISTER)
            if box is None:
                return None
            return next((n for n in find_all("list item", box)
                         if payee in (n.get_name() or "") and "Split into" in (n.get_name() or "")), None)
        rrow = wait_for(register_row, 180, what="the split row in the register")
        try:
            rrow = wait_for(lambda: (lambda r: r if r is not None and all(w in (r.get_name() or "") for w in card_words)
                                     else None)(register_row()), 15, what="the register row's name with the card")
        except TimeoutError:
            rrow = register_row() or rrow
        rname = rrow.get_name()
        facts["register_name_info"] = rname
        facts["register_name_has_the_card"] = all(w in rname for w in card_words)
        m = mark()
        rrow.grab_focus()
        try:
            opened = wait_event(m, "split_card", lambda e: e["page"] == "account" and e["open"] == row_id,
                                timeout=15, what="the register's card on keyboard focus")
            facts["register_card_on_focus"] = opened["by"] == "keyboard"
        except TimeoutError as exc:
            facts["register_card_on_focus"] = f"no: {exc}"
        time.sleep(0.5)
        evidence.append(d.screenshot("split-card-register"))
    finally:
        try:
            facts["cleanup_info"] = control("/_suite/split", {"action": "cleanup"})
            # Let the register take the cleanup in (its bulk notice re-reads the held pages) before
            # the next check times its own writes against it.
            try:
                wait_for(lambda: (box := find("list box", REGISTER)) is not None and not any(
                    payee in (n.get_name() or "") and "Split into" in (n.get_name() or "")
                    for n in find_all("list item", box)), 20, what="the register to drop the split")
            except TimeoutError:
                pass
            time.sleep(3)
        except Exception as exc:
            facts["cleanup_info"] = f"cleanup failed: {exc}"
    ok = all(v is True for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- columns in the UI font (issue #49) ----------------------------------------------------------------

def row_cells(since: int, list_name: str, row_id: str) -> dict | None:
    """The cells a row of `list_name` last reported since `since` (the app's `row_cells` event: the
    bounds its first rows were laid out with, in window coordinates, PURSER_REPORT only)."""
    found = [e for e in events_since(since, "row_cells") if e["list"] == list_name and e["id"] == row_id]
    return found[-1]["cells"] if found else None


def cell_problems(cells: dict, order: tuple[str, ...]) -> list[str]:
    """What is wrong with a row's layout: a date or an amount not whole on one line, the category
    button past its column, a cell past the row's edge or running into the next."""
    problems = []
    for name in ("date", "amount"):
        c = cells.get(name)
        if c is None:
            problems.append(f"no {name} cell")
            continue
        if c["text_w"] > c["w"] + 0.5:
            problems.append(f"{name} clipped: its text is {c['text_w']:.1f} px in {c['w']:.1f} px")
        if c["h"] >= 1.5 * c["line_h"]:
            problems.append(f"{name} on {round(c['h'] / c['line_h'])} lines")
    cat, button = cells.get("category"), cells.get("category_button")
    if cat and button and button["x"] + button["w"] > cat["x"] + cat["w"] + 0.5:
        problems.append("the category button runs past its column")
    spans = sorted((cells[n]["x"], cells[n]["x"] + cells[n]["w"], n) for n in order if n in cells)
    missing = [n for n in order if n not in cells and n != "balance"]
    if missing:
        problems.append(f"no {', '.join(missing)} cell")
    row = cells.get("row")
    if row:
        for left, right, n in spans:
            if left < row["x"] - 0.5 or right > row["x"] + row["w"] + 0.5:
                problems.append(f"{n} runs past its row ({left:.0f}..{right:.0f} in "
                                f"{row['x']:.0f}..{row['x'] + row['w']:.0f})")
    for (_, right, a), (left, _, b) in zip(spans, spans[1:]):
        if right > left + 0.5:
            problems.append(f"{a} runs {right - left:.1f} px into {b}")
    return problems


REGISTER_CELLS = ("date", "payee", "category", "amount", "balance", "actions")
RESULT_CELLS = ("date", "payee", "category", "amount", "account")


def check_columns(d: Desktop, args) -> dict:
    """The register's and the results' columns in this desktop's UI font (#49): the stub seeds a
    row of today with a long category and a six-figure amount; in the register (the agent panel
    open, a narrow list, then closed, the whole row) and in Search every account, the row's cells
    as the app laid them out (its `row_cells` report) show the date and the amount whole on one
    line, the category button inside its column (an ellipsis), every cell inside the row and none
    running into the next.
    On Hyprland the UI font is JetBrains Mono (Omarchy's monospace). The cleanup voids the row."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    server = status("Server")
    if "signed in" not in server or "not signed in" in server:
        return {"status": "fail", "error": "needs the signin check first"}
    # A row reports its cells when they change: an account page already open draws the seeded
    # row (and reports it) before the page is reopened below, so read from the seed on.
    seeded = mark()
    seed = control("/_suite/columns", {"action": "seed"})
    facts["seed_info"] = seed
    payee, row_id, category = seed["payee"], seed["row"], seed["category_name"]
    nav = lambda: find("list box", "Pages and accounts")
    try:
        m = mark()
        click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
        wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
        m = mark()
        click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
        wait_event(m, "register_loaded", timeout=180, what="the register")

        def seeded_row():
            box = find("list box", REGISTER)
            return next((n for n in find_all("list item", box)
                         if payee in (n.get_name() or "") and category in (n.get_name() or "")), None) \
                if box is not None else None
        row = wait_for(seeded_row, 60, what="the seeded row with its category in the register")
        row.grab_focus()
        time.sleep(1.0)

        def register_cells(since: int, what: str) -> dict:
            cells = wait_for(lambda: row_cells(since, "register", row_id), 15, what=what)
            time.sleep(0.5)  # the names and the scroll settle: take the last report
            return row_cells(since, "register", row_id) or cells

        cells = register_cells(seeded, "the register row's cells")
        problems = cell_problems(cells, REGISTER_CELLS)
        facts["register_cells_info"] = cells
        facts["register_narrow_info"] = "balance" not in cells
        facts["register_problems_info"] = problems
        facts["register_cells_fit"] = not problems
        evidence.append(d.screenshot("columns-register"))

        # The other width: the agent panel closed (or opened) changes the list's width, and with
        # it whether the balance column shows.
        hide, show = button("Hide panel"), button("Show panel")
        toggle, back = (hide, "Show panel") if hide is not None else (show, "Hide panel")
        if toggle is not None:
            m2 = mark()
            click(toggle)
            wait_event(m2, "agent_panel", lambda e: True, what="the agent panel to toggle")
            time.sleep(1.0)
            other = register_cells(m2, "the register row's cells at the other width")
            problems2 = cell_problems(other, REGISTER_CELLS)
            facts["register_other_width_info"] = other
            facts["register_other_problems_info"] = problems2
            facts["register_other_width_fits"] = not problems2
            evidence.append(d.screenshot("columns-register-wide"))
            m3 = mark()
            click(wait_for(lambda: button(back), 10, what=back))
            wait_event(m3, "agent_panel", lambda e: True, what="the agent panel back")

        # Search every account: the same row as a result.
        open_search_page()
        m = mark()
        run_search(d, payee, typed=d.has_keyboard_injection())
        result = wait_for(lambda: row_cells(m, "search", row_id), 20, what="the result's cells")
        time.sleep(0.5)
        result = row_cells(m, "search", row_id) or result
        problems = cell_problems(result, RESULT_CELLS)
        facts["search_cells_info"] = result
        facts["search_problems_info"] = problems
        facts["search_cells_fit"] = not problems
        evidence.append(d.screenshot("columns-search"))
    finally:
        try:
            facts["cleanup_info"] = control("/_suite/columns", {"action": "cleanup"})
        except Exception as exc:
            facts["cleanup_info"] = f"cleanup failed: {exc}"
        # Leave the account page open, as the checks after this one expect (from another page, so
        # it opens again even when the check stopped on it).
        try:
            m = mark()
            click(wait_for(inside(nav, "list item", "Overview"), 10, what="Overview in the sidebar"))
            wait_event(m, "page_shown", lambda e: e["route"] == "overview", what="the Overview")
            m = mark()
            click(wait_for(inside(nav, "list item", START_ACCOUNT), 10, what="the account in the sidebar"))
            wait_event(m, "register_loaded", timeout=180, what="the register again")
            wait_for(lambda: (box := find("list box", REGISTER)) is not None and not any(
                payee in (n.get_name() or "") for n in find_all("list item", box)), 20,
                what="the register to drop the seeded row")
        except Exception as exc:
            facts["return_info"] = f"no: {exc}"
        time.sleep(3)
    ok = all(v is True for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


# ---- presses on controls scrolled out of view (issue #38) --------------------------------------------

# GPUI answers an accessibility click on a control with no listener of its own with a mouse press
# at the middle of the control's bounds; scrolled out of its region's view, that press lands on
# whatever is drawn there instead (#28). The checks below make the window short, so each area's
# scrolled region hides a control, and press that control through the accessibility tree.

# The window's content height (window coordinates, to the status line's lower edge) while the
# checks press controls out of view: every area's scrolled region then hides the control pressed.
SHORT_WINDOW = 250

# Desktops where the suite can resize the window as a person does (GNOME's keyboard resize, Sway's
# floating window). Hyprland's and KWin's would need their own scripting.
RESIZABLE = ("gnome", "sway")
WAYLAND_APP_ID = "io.github.mlamoure.Purser"
WINDOW_BOTTOM: list = []  # the content's bottom before the window was made short


def extents(node) -> tuple[int, int, int, int]:
    e = node.get_component_iface().get_extents(Atspi.CoordType.WINDOW)
    return e.x, e.y, e.width, e.height


def status_line_top() -> int:
    return extents(wait_for(lambda: find("status bar", "Live updates"), 10, what="the status line"))[1]


def content_bottom() -> int:
    n = wait_for(lambda: find("status bar", "Live updates"), 10, what="the status line")
    _, y, _, h = extents(n)
    return y + h


def top_of(node_fn, what: str):
    """The top edge of a control, as where a scrolled region above it ends."""
    return lambda: extents(wait_for(node_fn, 10, what=what))[1]


def bottom_of(node_fn, what: str):
    """The bottom edge of a region."""
    def edge():
        _, y, _, h = extents(wait_for(node_fn, 10, what=what))
        return y + h
    return edge


NARROW_WINDOW = 1000  # px: a register too narrow for the whole row, at the suite's fonts


def narrow_window(d: Desktop, narrow: bool) -> None:
    """On Sway, make the window narrow (`NARROW_WINDOW`), a floating window, or put it back into
    the tiling."""
    crit = f'[app_id="{WAYLAND_APP_ID}"]'
    if narrow:
        run(f"swaymsg '{crit} floating enable, resize set width {NARROW_WINDOW} px height 900 px, "
            "move position center'")
    else:
        run(f"swaymsg '{crit} floating disable'")


def short_window(d: Desktop, short: bool) -> None:
    """Make the window short (`SHORT_WINDOW`), or give it back its size, as a person does: on
    GNOME the keyboard resize (Alt+F8, then each arrow moves the bottom edge 10 pixels), on Sway
    a floating window of that size (and back into the tiling)."""
    before = content_bottom()
    if d.name == "sway":
        crit = f'[app_id="{WAYLAND_APP_ID}"]'
        if short:
            run(f"swaymsg '{crit} floating enable, resize set width 1200 px height {SHORT_WINDOW} px, "
                "move position center'")
        else:
            run(f"swaymsg '{crit} floating disable'")
    elif d.name == "gnome":
        if short:
            WINDOW_BOTTOM[:] = [before]
            steps, key = max(0, (before - SHORT_WINDOW) // 10), "Up"
        else:
            steps, key = (max(0, round((WINDOW_BOTTOM[0] - before) / 10)), "Down") if WINDOW_BOTTOM else (0, "")
        if steps == 0:
            return
        d.press("alt+F8")
        d.press("Down")  # the first arrow picks the edge: the bottom one
        for _ in range(steps):
            # One at a time: Mutter takes only the first of arrows that arrive together.
            with open(os.path.join(os.environ["XDG_RUNTIME_DIR"], "gnome-keys"), "w") as fh:
                fh.write(f"{key}\n")
            time.sleep(0.12)
        time.sleep(0.3)
        d.press("Return")
    else:
        raise RuntimeError(f"the suite cannot resize the window on {d.name}")
    wait_for(lambda: content_bottom() != before, 10, what="the window to change size")
    time.sleep(0.8)


def probe(fn, tries: int = 5):
    """`fn()`, tried again when the tree changes under it (a node gone in the middle of a walk,
    as while a page replaces its rows)."""
    for attempt in range(tries):
        try:
            return fn()
        except Exception:
            if attempt == tries - 1:
                raise
            time.sleep(0.3)


def press_hidden(facts: dict, area: str, node_fn, region_end, what: str, done) -> bool:
    """Check that the control lies (at its middle) at or below where its scrolled region ends,
    press it through the accessibility tree, and wait for `done(mark)`. Records
    `{area}_out_of_view` and `{area}_pressed`."""
    x, y, w, h = probe(lambda: extents(wait_for(node_fn, 10, what=what)))
    end = probe(region_end)
    facts[f"{area}_out_of_view"] = y + h / 2 >= end
    facts[f"{area}_where_info"] = {"control_middle_y": y + h / 2, "region_ends_y": end}
    m = mark()
    tap(node_fn, what)
    try:
        done(m)
        facts[f"{area}_pressed"] = True
    except TimeoutError as exc:
        facts[f"{area}_pressed"] = False
        facts[f"{area}_error_info"] = str(exc)
    return facts[f"{area}_pressed"]


def palette_go(d: Desktop, words: str, route: str) -> None:
    """Go to a page through the command palette (its sidebar row may be out of view)."""
    m = mark()
    d.press("ctrl+k")
    wait_event(m, "overlay", lambda e: e["open"] == "palette", what="the palette")
    d.type_text(words)
    d.press("Return")
    wait_event(m, "page_shown", lambda e: e["route"] == route, timeout=20, what=f"the {route} page")


def sidebar_go(name: str, route: str) -> None:
    """Go to a page by a click on its sidebar row (KDE takes no keys from the suite)."""
    m = mark()
    click(wait_for(inside(lambda: find("list box", "Pages and accounts"), "list item", name), 10,
                   what=f"the sidebar's {name}"))
    wait_event(m, "page_shown", lambda e: e["route"] == route, timeout=20, what=f"the {route} page")


def check_offscreen(d: Desktop, args) -> dict:
    """Presses on controls scrolled out of view (#38): with the window short, a control below the
    end of its scrolled region in the sidebar, the Accounts list, Bills & income (its list and the
    schedule form) and the agent panel is pressed through the accessibility tree, as a screen
    reader or voice control does, and the app reports the press."""
    facts: dict = {}
    evidence = ["app-report.jsonl"]
    if d.name not in RESIZABLE:
        return {"status": "skip", "reason": f"the suite cannot resize the window on {d.name}"}
    if "signed in" not in status("Server"):
        return {"status": "fail", "error": "needs the signin check first"}
    ensure_keyboard(d)
    short_window(d, True)
    try:
        return offscreen_areas(d, facts, evidence)
    except Exception as exc:
        # Keep what the areas before the failure found.
        return {"status": "fail", "error": f"{type(exc).__name__}: {exc}", "facts": facts,
                "evidence": evidence}
    finally:
        short_window(d, False)
        # Back on the account page with its register loaded, where the app started (the Accounts
        # list's press opened the page, then this check left it).
        try:
            m = mark()
            palette_go(d, START_ACCOUNT.lower(), "account")
            wait_for(lambda: events_since(m, "register_loaded"), 180, what="the register to load")
        except Exception as exc:
            log(f"offscreen: could not reopen {START_ACCOUNT}: {exc}")


def offscreen_areas(d: Desktop, facts: dict, evidence: list) -> dict:
    """The areas of check_offscreen, in a short window."""
    facts["short_window_info"] = content_bottom()
    evidence.append(d.screenshot("offscreen"))

    # The sidebar: All accounts, below the footer.
    nav = lambda: find("list box", "Pages and accounts")
    press_hidden(facts, "sidebar", inside(nav, "list item", "All accounts"),
                 top_of(account_row, "the sidebar's account row"), "All accounts",
                 lambda m: wait_event(m, "page_shown", lambda e: e["route"] == "accounts",
                                      what="the Accounts page"))
    if (last_event("page_shown") or {}).get("route") != "accounts":
        palette_go(d, "accounts", "accounts")

    # The Accounts list: the account, below the Show hidden and Show closed toggles.
    wait_for(lambda: find("list item", f"{START_ACCOUNT}, ", accounts_list()) if accounts_list() else None,
             20, what="the accounts list")
    press_hidden(facts, "accounts", inside(accounts_list, "list item", f"{START_ACCOUNT}, "),
                 top_of(lambda: find("check box", "Show hidden"), "Show hidden"), "the account",
                 lambda m: wait_event(m, "page_shown", lambda e: e["route"] == "account",
                                      what="the account page"))

    # Bills & income: a schedule's ⋯ menu (when the list has one out of view) and its Show
    # occurrences, and the form's auto-enter box, below the form's footer.
    m = mark()
    palette_go(d, "bills", "bills")
    loaded = wait_event(m, "bills_loaded", timeout=20, what="the scheduled transactions")
    facts["bills_rows_info"] = loaded.get("rows")
    # Set up the list at normal height. With a wrapped agent bar the status popup
    # cannot fit in 240px. Restore the short window before measuring or pressing
    # the out-of-view row, and leave it short for the form and thread checks.
    if not loaded.get("rows"):
        short_window(d, False)
        try:
            m = mark()
            if not choose_status("All"):
                raise RuntimeError("could not select All scheduled transactions")
            facts["bills_rows_info"] = wait_event(m, "bills_loaded", lambda e: e["status"] == "all",
                                                  timeout=20, what="every status").get("rows")
        finally:
            short_window(d, True)
    time.sleep(0.5)

    def occurrences_out_of_view():
        end = status_line_top()
        found = []
        for n in find_all("button", find("list box", "Scheduled transactions")):
            if (n.get_name() or "").startswith("More actions for "):
                _, y, _, h = extents(n)
                if y + h / 2 >= end:
                    found.append(n)
        return found
    hidden_rows = probe(occurrences_out_of_view)
    if hidden_rows:
        target = hidden_rows[-1]
        more_name = target.get_name()

        def show_from_menu(m):
            wait_event(m, "bills_menu", lambda e: e.get("open") is True, what="its menu")
            m2 = mark()
            tap(menu_item("Show occurrences"), "Show occurrences")
            wait_event(m2, "bills_occurrences", lambda e: e["open"] is True, what="its occurrences")
        press_hidden(facts, "bills_row", lambda: target, status_line_top, "a schedule's ⋯",
                     show_from_menu)
        if facts["bills_row_pressed"]:
            # Several schedules can share a name (the Bills check's ended ones): the same row is the
            # last of that name, as `target` was the lowest ⋯ out of view.
            def same_row():
                named = [n for n in find_all("button", find("list box", "Scheduled transactions"))
                         if n.get_name() == more_name]
                return named[-1] if named else None
            open_row_menu(same_row, "the schedule")
            m = mark()
            tap(menu_item("Hide occurrences"), "Hide occurrences")
            wait_event(m, "bills_occurrences", lambda e: e["open"] is False, what="them to close")
    else:
        facts["bills_row_info"] = "no schedule's ⋯ out of view (the server's schedules fit)"
    if (last_event("bills_loaded") or {}).get("status") == "all":
        short_window(d, False)
        try:
            m = mark()
            if not choose_status("Active"):
                raise RuntimeError("could not restore active scheduled transactions")
            wait_event(m, "bills_loaded", lambda e: e["status"] == "active", what="active schedules")
        finally:
            short_window(d, True)

    m = mark()
    click(wait_for(lambda: button("New scheduled transaction"), 10, what="New scheduled transaction"))
    wait_event(m, "bills_sheet", lambda e: e["open"] == "new", what="the form")
    sheet = lambda: find("dialog", "New scheduled transaction")
    auto_enter = inside(sheet, "check box", "Enter automatically on the due date")
    was_on = "checked" in probe(lambda: states(wait_for(auto_enter, 10, what="the auto-enter box")))
    press_hidden(facts, "bills_form", auto_enter,
                 top_of(inside(sheet, "button", "Cancel"), "the form's Cancel"), "the auto-enter box",
                 lambda m: wait_for(lambda: ("checked" in states(auto_enter())) != was_on, 5,
                                    what="the auto-enter box to change"))
    m = mark()
    click(wait_for(inside(sheet, "button", "Cancel"), 10, what="the form's Cancel"))
    wait_event(m, "bills_sheet", lambda e: e["open"] is None, what="the form to close")

    # The agent panel: the change request's Show what changed, at the end of its thread.
    if probe(lambda: find_text("Recent threads") is None and button("Back to recent threads") is None):
        m = mark()
        d.press("ctrl+period")
        wait_event(m, "agent_panel", lambda e: e["open"] is True, what="the agent panel")
    if probe(lambda: button("Back to recent threads")) is not None:
        tap(lambda: button("Back to recent threads"), "Back")
    threads = lambda: find("list", "Recent threads")
    change = lambda: next((n for n in find_all("button", threads()) if "Change request" in (n.get_name() or "")),
                          None) if threads() else None
    follow = lambda: find("form", "Ask a follow-up")
    panel_end = lambda: min([status_line_top()] + ([extents(follow())[1]] if follow() else []))
    # The thread's button may itself be out of view: its press is one of the panel's too.
    _, y, _, h = probe(lambda: extents(wait_for(change, 10, what="the change request's thread")))
    facts["agent_thread_where_info"] = {"control_middle_y": y + h / 2, "region_ends_y": probe(panel_end)}
    m = mark()
    tap(change, "the change request's thread")
    try:
        wait_event(m, "agent_thread_opened", what="the thread")
        facts["agent_thread_opened"] = True
    except TimeoutError as exc:
        facts["agent_thread_opened"] = False
        facts["agent_thread_error_info"] = str(exc)
        return {"status": "fail", "facts": facts, "evidence": evidence}

    # In the panel: the Request done card has a Show what changed of its own.
    panel = lambda: find("landmark", "Agent panel")
    press_hidden(facts, "agent", inside(panel, "button", "Show what changed"), panel_end, "Show what changed",
                 lambda m: wait_event(m, "agent_what_changed", lambda e: e["shown"] is True,
                                      what="what changed"))
    if facts["agent_pressed"]:
        m = mark()
        tap(inside(panel, "button", "Hide what changed"), "Hide what changed")
        wait_event(m, "agent_what_changed", lambda e: e["shown"] is False, what="what changed to hide")
    ok = all(v for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


def check_offscreen_connect(d: Desktop, args) -> dict:
    """The Connect screen's presses out of view (#38), after the revoked check left the app on
    its sign-in step: with the window short, Connect to a different server and, after the
    Purser-CA link, Trust this server lie below the screen's end and are pressed through the
    accessibility tree. The pairing is the one the suite made in the connect check."""
    facts: dict = {}
    if d.name not in RESIZABLE:
        return {"status": "skip", "reason": f"the suite cannot resize the window on {d.name}"}
    wait_for(lambda: step_now().get("step") == "sign_in", 30, what="the sign-in step")
    screen = lambda: find("landmark", "Connect to your Purser")
    evidence = ["app-report.jsonl"]
    short_window(d, True)
    try:
        facts["short_window_info"] = content_bottom()
        evidence.append(d.screenshot("offscreen-connect"))
        forgot = press_hidden(facts, "connect_forget", lambda: button("Connect to a different server"),
                              bottom_of(screen, "the Connect screen"), "Connect to a different server",
                              lambda m: wait_event(m, "connect_step", lambda e: e["step"] == "link",
                                                   what="the link step"))
        if forgot:
            m = open_link(links()["pinned"])
            wait_event(m, "connect_step", lambda e: e["step"] == "confirm", timeout=30, what="the Confirm step")
            press_hidden(facts, "connect_trust", lambda: button("Trust this server"),
                         bottom_of(screen, "the Connect screen"), "Trust this server",
                         lambda m: wait_event(m, "paired", what="the server to be paired"))
    finally:
        short_window(d, False)
        # Leave the app paired and on its sign-in step, as the revoked check did.
        if step_now().get("step") == "link":
            m = open_link(links()["pinned"])
            wait_event(m, "connect_step", lambda e: e["step"] == "confirm", timeout=30, what="the Confirm step")
        if step_now().get("step") == "confirm":
            m = mark()
            click(wait_for(lambda: button("Trust this server"), 10, what="Trust this server"))
            wait_event(m, "paired", what="the server to be paired")
    ok = all(v for k, v in facts.items() if not k.endswith("_info"))
    return {"status": "pass" if ok else "fail", "facts": facts, "evidence": evidence}


CHECKS = {"agent": check_agent, "offscreen": check_offscreen, "offscreen_connect": check_offscreen_connect,
          "chrome": check_chrome, "scaling": check_scaling, "references": check_references, "signin": check_signin, "orca": check_orca,
          "connect": check_connect, "oidc": check_oidc, "resume": check_resume, "identity": check_identity,
          "revoked": check_revoked,
          "theme": check_theme, "bench": check_bench, "palette": check_palette, "keyboard": check_keyboard,
          "pointer": check_pointer, "bills": check_bills, "accounts": check_accounts, "logs": check_logs,
          "attention": check_attention, "live": check_live, "charts": check_charts,
          "register": check_register, "layout": check_layout, "overview": check_overview, "search": check_search,
          "split": check_split, "columns": check_columns,
          "sidebar_groups": check_sidebar_groups}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--desktop", required=True, choices=sorted(CHROME_EXPECTED))
    ap.add_argument("--checks", default="chrome,connect,signin,orca,theme,palette,bills,keyboard,pointer,accounts,register,logs,"
                                        "live,attention")
    ap.add_argument("--bench", action="store_true", help="run the frame-timing scroll after sign-in")
    args = ap.parse_args()
    d = Desktop(args.desktop)
    results: dict = {"desktop": d.name, "checks": {}}
    extra = {}
    if args.bench:
        extra = {"PURSER_BENCH": os.path.join(EVIDENCE, "bench.json")}
    hold_keyboard(d)
    try:
        proc = launch_app(d, args, extra)
    except Exception as exc:
        results["error"] = f"the app did not start: {exc}"
        dump_tree(os.path.join(EVIDENCE, "atspi-tree.txt"))
        with open(os.path.join(EVIDENCE, "results.json"), "w") as fh:
            json.dump(results, fh, indent=2, default=str)
        return 1
    try:
        for name in args.checks.split(","):
            log(f"--- {name}")
            try:
                results["checks"][name] = CHECKS[name](d, args)
            except Exception as exc:
                results["checks"][name] = {"status": "fail", "error": f"{type(exc).__name__}: {exc}",
                                           "traceback": traceback.format_exc()}
                log(f"{name}: {type(exc).__name__}: {exc}")
                try:
                    d.screenshot(f"{name}-failure")
                except Exception:
                    pass
            log(f"{name}: {results['checks'][name]['status']}")
    finally:
        dump_tree(os.path.join(EVIDENCE, "atspi-tree.txt"))
        proc = APP_PROC[0] if APP_PROC else proc
        results["app_exit_code"] = proc.poll()
        proc.terminate()
        if APP_FLATPAK:
            subprocess.run(["flatpak", "kill", APP_FLATPAK], capture_output=True)
        with open(os.path.join(EVIDENCE, "results.json"), "w") as fh:
            json.dump(results, fh, indent=2, default=str)
    return 0 if all(c["status"] in ("pass", "skip", "info") for c in results["checks"].values()) else 1


if __name__ == "__main__":
    sys.exit(main())
