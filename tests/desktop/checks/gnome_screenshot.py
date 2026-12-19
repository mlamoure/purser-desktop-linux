#!/usr/bin/env python3
"""Take a full-screen screenshot on GNOME through the Screenshot portal (non-interactive).

GNOME Shell's own Screenshot D-Bus API only serves allow-listed callers; the portal serves any
host app. Usage: gnome_screenshot.py OUT.png
"""
import shutil, sys, urllib.parse
import gi
gi.require_version("Gio", "2.0")
from gi.repository import Gio, GLib

bus = Gio.bus_get_sync(Gio.BusType.SESSION)
token = "suite_shot"
sender = bus.get_unique_name()[1:].replace(".", "_")
request_path = f"/org/freedesktop/portal/desktop/request/{sender}/{token}"
loop = GLib.MainLoop()
result = {}


def on_response(_conn, _sender, _path, _iface, _signal, params):
    code, results = params.unpack()
    result["code"], result["uri"] = code, results.get("uri")
    loop.quit()


bus.signal_subscribe("org.freedesktop.portal.Desktop", "org.freedesktop.portal.Request", "Response",
                     request_path, None, Gio.DBusSignalFlags.NONE, on_response)
bus.call_sync("org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop",
              "org.freedesktop.portal.Screenshot", "Screenshot",
              GLib.Variant("(sa{sv})", ("", {"handle_token": GLib.Variant("s", token),
                                              "interactive": GLib.Variant("b", False)})),
              None, Gio.DBusCallFlags.NONE, 10000, None)
GLib.timeout_add_seconds(15, loop.quit)
loop.run()
if result.get("code") != 0 or not result.get("uri"):
    sys.exit(f"screenshot portal answered {result}")
shutil.move(urllib.parse.unquote(urllib.parse.urlsplit(result["uri"]).path), sys.argv[1])
