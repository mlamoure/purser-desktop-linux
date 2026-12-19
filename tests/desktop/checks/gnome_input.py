#!/usr/bin/env python3
"""A keyboard for the headless GNOME session, through Mutter's RemoteDesktop D-Bus API.

Mutter's headless backend has no input devices, so no window would ever get keyboard focus.
A RemoteDesktop session adds virtual devices to the seat while it lives. Runs for the whole
session; type a key by writing its X keysym name to the FIFO $XDG_RUNTIME_DIR/gnome-keys, or a
chord as `ctrl+k` (the modifiers are held while the key is pressed).
"""
import os, sys, threading
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

KEYSYMS = {"Tab": 0xFF09, "Return": 0xFF0D, "Down": 0xFF54, "Up": 0xFF52, "Left": 0xFF51,
           "Right": 0xFF53, "Home": 0xFF50, "End": 0xFF57, "Prior": 0xFF55, "Next": 0xFF56,
           "Escape": 0xFF1B, "question": 0x3F, "period": 0x2E, "slash": 0x2F, "space": 0x20,
           "BackSpace": 0xFF08, "bracketleft": 0x5B, "bracketright": 0x5D, "F8": 0xFFC5}
MODIFIERS = {"ctrl": 0xFFE3, "shift": 0xFFE1, "alt": 0xFFE9}
bus = Gio.bus_get_sync(Gio.BusType.SESSION)


def call(path, iface, method, args=None, sig=None):
    return bus.call_sync("org.gnome.Mutter.RemoteDesktop", path, iface, method, args,
                         GLib.VariantType(sig) if sig else None, Gio.DBusCallFlags.NONE, 10000, None)


session = call("/org/gnome/Mutter/RemoteDesktop", "org.gnome.Mutter.RemoteDesktop", "CreateSession",
               None, "(o)").unpack()[0]
call(session, "org.gnome.Mutter.RemoteDesktop.Session", "Start")
print(f"remote desktop session {session} started", flush=True)

fifo = os.path.join(os.environ["XDG_RUNTIME_DIR"], "gnome-keys")
if not os.path.exists(fifo):
    os.mkfifo(fifo)


def keysym(sym, pressed):
    call(session, "org.gnome.Mutter.RemoteDesktop.Session", "NotifyKeyboardKeysym",
         GLib.Variant("(ub)", (sym, pressed)))


def keys():
    while True:
        with open(fifo) as fh:
            for line in fh:
                *mods, name = line.rstrip("\n").split("+") if line.strip() != "+" else ["+"]
                sym = KEYSYMS.get(name, ord(name) if len(name) == 1 else None)
                if sym is None or any(m not in MODIFIERS for m in mods):
                    continue
                for m in mods:
                    keysym(MODIFIERS[m], True)
                keysym(sym, True)
                keysym(sym, False)
                for m in reversed(mods):
                    keysym(MODIFIERS[m], False)


threading.Thread(target=keys, daemon=True).start()
GLib.MainLoop().run()
