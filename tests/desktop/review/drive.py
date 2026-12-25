#!/usr/bin/env python3
"""Review captures (DESIGN.md §11): walk the running app by hand and take screenshots.

Run it on the host from the repository root after `review/up.py`; it runs itself inside the
desktop container. Commands run in order:

  python3 tests/desktop/review/drive.py names                    # the controls on screen
  python3 tests/desktop/review/drive.py "click:list item=Budgets" shot:budgets
  python3 tests/desktop/review/drive.py key:ctrl+k type:spend key:Return shot:spending

  launch[:START] quit          start or stop the app (START as PURSER_START takes it)
  names  tree[:DEPTH][:WORDS]  what is on screen, from the accessibility tree
  find:WORDS  where:NAME       nodes whose name contains WORDS; one node's role and box
  click:NAME                   press it through the accessibility tree (not a pointer event)
  pclick:NAME  rclick:NAME     a real left or right click at its centre
  pxclick:X,Y  move:X,Y        a real click or the pointer at a point of the window
  hover:NAME  scroll:N         rest the pointer on it; turn the wheel N clicks where it is
  key:SPEC[,SPEC]  type:TEXT   keys (`j`, `ctrl+k`, `Escape`) and text
  shot:LABEL                   a screenshot, tests/desktop/out/review/<desktop>/shots/LABEL.png
  narrow:on|off  size:WxH      Sway: the suite's narrow window, or a floating window of a size
  theme:NAME                   Sway: dark or light; Hyprland: an Omarchy theme of fixtures/
  sleep:SECONDS  events[:N]    wait; the app's last report events

A NAME matches exactly, then as a prefix, then anywhere; `role=NAME` narrows the role and
`NAME#2` takes the second match. A click through the accessibility tree does not move the
pointer or the focus as a person's click does: test pointer behaviour (menus closing, hover,
right-click) with pclick, rclick and pxclick.

Each run of this script makes a new pointer, and its presses reach the app only once it has
moved: a run that begins with a pclick where the pointer already rests does nothing. Start such a
run with `move:X,Y` somewhere else.
"""
import json, os, subprocess, sys, time

if not os.path.isdir("/suite-src"):
    # On the host: run inside the desktop container review/up.py left running.
    import shlex
    sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
    sys.argv, args = sys.argv[:1], sys.argv[1:]
    import suite
    names = subprocess.run(["docker", "ps", "--format", "{{.Names}}"], capture_output=True, text=True).stdout.split()
    desktop = next((n for n in ("sway", "hyprland") if f"{suite.INSTANCE}-{n}" in names), None)
    if desktop is None:
        sys.exit("no review desktop is running for this checkout: run tests/desktop/review/up.py first")
    inner = "source /tmp/xdg/env; SUITE_DESKTOP=%s python3 /suite-src/review/drive.py %s" % (
        desktop, " ".join(shlex.quote(a) for a in args))
    p = subprocess.run(["docker", "exec", f"{suite.INSTANCE}-{desktop}", "bash", "-c", inner],
                       capture_output=True, text=True)
    out = "\n".join(l for l in (p.stdout + p.stderr).splitlines() if "Warning" not in l and "warnings.warn" not in l)
    print(out.replace("/evidence/", f"tests/desktop/out/review/{desktop}/"))
    sys.exit(p.returncode)

sys.argv, ARGS = sys.argv[:1], sys.argv[1:]
sys.path.insert(0, "/suite-src/checks")
import desktop_checks as dc
from gi.repository import Atspi

UX = "/evidence/shots"
os.makedirs(UX, exist_ok=True)
d = dc.Desktop(os.environ.get("SUITE_DESKTOP", "sway"))
ACTIONABLE = ("button", "toggle button", "list item", "menu item", "link", "page tab", "check box", "radio button",
              "combo box", "entry", "text", "check menu item", "radio menu item", "table row", "table cell", "tree item",
              "switch", "spin button", "slider")
POINTER = []


def nodes(max_depth=22):
    a = dc.app_node()
    return list(dc.walk(a, max_depth=max_depth)) if a else []


def nm(n):
    try:
        return n.get_name() or ""
    except Exception:
        return ""


def role(n):
    try:
        return n.get_role_name()
    except Exception:
        return "?"


def locate(spec):
    want_role = None
    idx = 1
    if "#" in spec and spec.rsplit("#", 1)[1].isdigit():
        spec, i = spec.rsplit("#", 1)
        idx = int(i)
    if "=" in spec and spec.split("=", 1)[0] in ACTIONABLE + ("label", "heading", "dialog", "region", "status bar", "image", "group", "panel", "section", "list", "table"):
        want_role, spec = spec.split("=", 1)
    all_nodes = nodes()
    pool = [n for n in all_nodes if (role(n) == want_role if want_role else True)]
    for test in (lambda s: s == spec, lambda s: s.startswith(spec), lambda s: spec in s):
        hits = [n for n in pool if test(nm(n))]
        if not want_role:
            act = [n for n in hits if role(n) in ACTIONABLE]
            hits = act or hits
        if len(hits) >= idx:
            return hits[idx - 1]
    return None


def st(n):
    try:
        s = dc.states(n)
    except Exception:
        return ""
    keep = [x for x in s if x in ("focused", "selected", "checked", "expanded", "pressed", "busy", "invalid-entry")]
    if "enabled" not in s and "sensitive" not in s:
        keep.append("DISABLED")
    return " {" + ",".join(keep) + "}" if keep else ""


def tree(arg):
    parts = (arg or "").split(":")
    maxd = int(parts[0]) if parts[0].isdigit() else 22
    flt = parts[1] if len(parts) > 1 else (parts[0] if parts[0] and not parts[0].isdigit() else "")
    a = dc.app_node()
    if a is None:
        print("no app"); return
    lines = []

    def rec(n, depth):
        if depth > maxd:
            return
        r, name = role(n), nm(n)
        show = bool(name) or r in ACTIONABLE or r in ("dialog", "heading")
        if show:
            lines.append(("  " * min(depth, 12)) + f"[{r}] {name[:150]!r}{st(n)}")
        try:
            cnt = n.get_child_count()
        except Exception:
            cnt = 0
        seen = {}
        skipped = 0
        for i in range(cnt):
            c = n.get_child_at_index(i)
            if c is None:
                continue
            rr = role(c)
            seen[rr] = seen.get(rr, 0) + 1
            if seen[rr] > 14 and rr in ("list item", "table row", "tree item", "row"):
                skipped += 1
                continue
            rec(c, depth + 1)
        if skipped:
            lines.append(("  " * min(depth + 1, 12)) + f"… +{skipped} more rows")
    rec(a, 0)
    if flt:
        lines = [l for l in lines if flt.lower() in l.lower()]
    print("\n".join(lines[:int(os.environ.get("TREE_MAX", "260"))]))
    if len(lines) > 260:
        print(f"… {len(lines) - 260} more lines")


def names(arg):
    out, seen = [], set()
    for n in nodes():
        r, name = role(n), nm(n)
        if r in ACTIONABLE and r not in ("table row", "table cell", "list item") and name and (r, name) not in seen:
            seen.add((r, name))
            out.append(f"[{r}] {name[:110]}{st(n)}")
    print("\n".join(out[:200]))


class Ptr(dc.Pointer):
    """The suite's virtual pointer, with a click (wl_pointer.py's `button`)."""

    def move(self, x, y):
        super().move(int(x), int(y)); time.sleep(0.15)

    def click(self, x, y, button=272):
        self.move(x, y)
        self.proc.stdin.write(f"button {button}\n"); self.proc.stdin.flush()
        self.proc.stdout.readline()


def pointer():
    if not POINTER:
        POINTER.append(Ptr(d)); time.sleep(0.4)
    return POINTER[0]


def center(n):
    ox, oy = dc.app_window_origin(d)
    x, y, w, h = dc.extents(n)
    return ox + x + w // 2, oy + y + h // 2


def launch(arg):
    if dc.app_node() is not None:
        print("already running"); return
    dc.hold_keyboard(d)
    env = dict(os.environ)
    env.update({"PURSER_REPORT": "/evidence/app-report.jsonl", "RUST_LOG": "warn,purser_desktop=info"})
    if arg:
        env["PURSER_START"] = arg
    subprocess.Popen(dc.APP_CMD, env=env, stdout=open("/evidence/app.log", "a"), stderr=subprocess.STDOUT,
                     start_new_session=True)
    dc.wait_for(lambda: dc.app_node() is not None, 60, what="the app")
    time.sleep(3)
    print("launched")


def do(cmd):
    op, _, arg = cmd.partition(":")
    if op == "launch":
        launch(arg)
    elif op == "quit":
        subprocess.run(["pkill", "-f", "purser-desktop"])
    elif op == "tree":
        tree(arg)
    elif op == "names":
        names(arg)
    elif op in ("click", "pclick", "rclick", "hover", "focus", "where"):
        n = locate(arg)
        if n is None:
            print(f"!! no node {arg!r}"); return
        if op == "click":
            try:
                dc.click(n)
            except Exception as exc:
                print(f"!! click {arg!r}: {exc}; using the pointer")
                pointer().click(*center(n))
            time.sleep(0.7)
        elif op == "pclick":
            pointer().click(*center(n)); time.sleep(0.7)
        elif op == "rclick":
            pointer().click(*center(n), button=273); time.sleep(0.7)
        elif op == "hover":
            pointer().move(*center(n)); time.sleep(1.2)
        elif op == "focus":
            n.get_component_iface().grab_focus(); time.sleep(0.3)
        else:
            print(role(n), repr(nm(n)), dc.extents(n), st(n))
    elif op == "move":
        x, y = arg.split(",")
        ox, oy = dc.app_window_origin(d)
        pointer().move(ox + int(x), oy + int(y)); time.sleep(1.0)
    elif op == "pxclick":
        x, y = arg.split(",")
        ox, oy = dc.app_window_origin(d)
        pointer().click(ox + int(x), oy + int(y)); time.sleep(0.7)
    elif op == "scroll":
        pointer().scroll(int(arg)); time.sleep(0.6)
    elif op == "key":
        for k in arg.split(","):
            d.press(k)
    elif op == "type":
        d.type_text(arg)
    elif op == "shot":
        time.sleep(0.9)
        path = os.path.join(UX, arg + ".png")
        dc.run(f"grim {path}")
        print("shot", path)
    elif op == "sleep":
        time.sleep(float(arg))
    elif op == "narrow":
        dc.narrow_window(d, arg == "on"); time.sleep(1)
    elif op == "size":
        w, h = arg.split("x")
        dc.run(f"swaymsg '[app_id=\"{dc.WAYLAND_APP_ID}\"] floating enable, resize set width {w} px height {h} px, move position center'")
        time.sleep(1)
    elif op == "theme":
        if d.name == "hyprland":
            dc.omarchy_switch(arg)()
        else:
            dc.gsettings("prefer-dark" if arg == "dark" else "prefer-light", "purple" if arg == "dark" else "orange")()
        time.sleep(2)
    elif op == "find":
        for n in nodes():
            if arg.lower() in nm(n).lower():
                print(f"[{role(n)}] {nm(n)[:200]!r}{st(n)}")
    elif op == "events":
        ev = dc.report_events()
        for e in ev[-int(arg or 8):]:
            print(json.dumps(e)[:300])
    else:
        print("?? " + cmd)


try:
    for c in ARGS:
        do(c)
finally:
    for p in POINTER:
        p.close()
