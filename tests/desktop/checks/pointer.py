#!/usr/bin/env python3
"""A pointer for the headless wlroots desktops (Sway, Hyprland), through the
wlr-virtual-pointer protocol.

Sway runs with no input devices (WLR_LIBINPUT_NO_DEVICES), so no client has a pointer. A check
that needs a real one (the balance projection's snapping and pinning, issue #36) starts this
helper, which adds a virtual pointer to the seat while it runs, and talks to it on stdin:

  move X Y     the pointer to (X, Y) in the output layout's logical pixels
  press        the left button down
  release      the left button up
  quit

Each command is answered "ok" on stdout once the compositor has seen it. The pointer goes away
with the helper, so the checks that follow see the seat as before.

The protocol's bindings are generated from wlr-protocols' XML with pywayland's scanner, into a
temporary folder, at start (the packages python-pywayland and wlr-protocols, in the Sway image).
"""

from __future__ import annotations

import importlib
import os
import sys
import tempfile
import time

PROTOCOL = "/usr/share/wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml"
CORE = "/usr/share/wayland/wayland.xml"
BTN_LEFT = 0x110


def bindings():
    """The protocol's classes (and the core ones they refer to), generated into a package of a
    temporary folder: the scanner's own command line needs pkg-config, its parser does not."""
    from pywayland.scanner import Protocol

    out = tempfile.mkdtemp(prefix="suite-pointer-")
    package = os.path.join(out, "suite_wayland")
    os.makedirs(package)
    open(os.path.join(package, "__init__.py"), "w").close()
    protocols = [Protocol.parse_file(f) for f in (PROTOCOL, CORE)]
    imports = {i.name: p.name for p in protocols for i in p.interface}
    for p in protocols:
        p.output(package, imports)
    sys.path.insert(0, out)
    vp = importlib.import_module("suite_wayland.wlr_virtual_pointer_unstable_v1")
    core = importlib.import_module("suite_wayland.wayland")
    return vp.ZwlrVirtualPointerManagerV1, core.WlSeat


def main() -> int:
    from pywayland.client import Display

    manager_iface, seat_iface = bindings()
    display = Display()
    display.connect()
    registry = display.get_registry()
    found: dict = {}

    def on_global(registry, name, interface, version):
        if interface == "zwlr_virtual_pointer_manager_v1":
            found["manager"] = registry.bind(name, manager_iface, min(version, 2))
        elif interface == "wl_seat" and "seat" not in found:
            found["seat"] = registry.bind(name, seat_iface, min(version, 7))

    registry.dispatcher["global"] = on_global
    display.roundtrip()
    if "manager" not in found:
        print("error: the compositor offers no zwlr_virtual_pointer_manager_v1", flush=True)
        return 1
    pointer = found["manager"].create_virtual_pointer(found.get("seat"))
    display.roundtrip()
    # The layout's size (logical pixels), which absolute motion is a fraction of.
    width = int(os.environ.get("SUITE_LAYOUT_WIDTH", "0"))
    height = int(os.environ.get("SUITE_LAYOUT_HEIGHT", "0"))
    print("ready", flush=True)
    start = time.monotonic()

    def now() -> int:
        return int((time.monotonic() - start) * 1000) & 0xFFFFFFFF

    for line in sys.stdin:
        words = line.split()
        if not words:
            continue
        cmd = words[0]
        if cmd == "quit":
            break
        if cmd == "size":
            width, height = int(words[1]), int(words[2])
        elif cmd == "move":
            x, y = float(words[1]), float(words[2])
            if width <= 0 or height <= 0:
                print("error: no layout size", flush=True)
                continue
            pointer.motion_absolute(now(), round(x), round(y), width, height)
            pointer.frame()
        elif cmd in ("press", "release"):
            pointer.button(now(), BTN_LEFT, 1 if cmd == "press" else 0)
            pointer.frame()
        else:
            print(f"error: {cmd}?", flush=True)
            continue
        display.roundtrip()
        print("ok", flush=True)
    pointer.destroy()
    display.roundtrip()
    display.disconnect()
    return 0


if __name__ == "__main__":
    sys.exit(main())
