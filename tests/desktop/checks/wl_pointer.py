#!/usr/bin/env python3
"""A pointer for the headless wlroots desktops (Sway, Hyprland), through the virtual pointer
protocol (zwlr_virtual_pointer_manager_v1), as wtype is their keyboard.

A headless compositor has no pointer device, so its seat offers no pointer and no window ever
sees the pointer enter: hover cannot be tested. While this runs, the seat has a pointer. Read
lines from stdin: `move X Y W H` moves it to (X, Y) in a W×H layout (absolute motion);
`scroll N` turns the wheel N clicks (down when positive) where it is; EOF ends it (the pointer
goes away with it). Speaks the Wayland wire protocol itself, so the images
need nothing more than Python.
"""
import os
import socket
import struct
import sys
import time


class Wayland:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ.get("WAYLAND_DISPLAY", "wayland-0"))
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.buf = b""
        self.next_id = 2

    def new_id(self) -> int:
        i = self.next_id
        self.next_id += 1
        return i

    def send(self, obj: int, opcode: int, payload: bytes = b"") -> None:
        size = 8 + len(payload)
        self.sock.sendall(struct.pack("<II", obj, (size << 16) | opcode) + payload)

    def events(self):
        while True:
            while len(self.buf) >= 8:
                obj, word = struct.unpack("<II", self.buf[:8])
                size, opcode = word >> 16, word & 0xFFFF
                if len(self.buf) < size:
                    break
                body, self.buf = self.buf[8:size], self.buf[size:]
                yield obj, opcode, body
            chunk = self.sock.recv(65536)
            if not chunk:
                return
            self.buf += chunk

    def roundtrip(self, on_event=lambda o, op, b: None) -> None:
        cb = self.new_id()
        self.send(1, 0, struct.pack("<I", cb))  # wl_display.sync
        for obj, opcode, body in self.events():
            if obj == cb and opcode == 0:
                return
            if obj == 1 and opcode == 0:  # wl_display.error
                oid, code = struct.unpack("<II", body[:8])
                raise RuntimeError(f"wayland error on object {oid}: {code} {body[12:].rstrip(bytes(1))!r}")
            on_event(obj, opcode, body)


def string(s: str) -> bytes:
    raw = s.encode() + b"\0"
    return struct.pack("<I", len(raw)) + raw + b"\0" * (-len(raw) % 4)


def main() -> int:
    wl = Wayland()
    registry = wl.new_id()
    wl.send(1, 1, struct.pack("<I", registry))  # wl_display.get_registry
    globals_ = {}

    def on_event(obj, opcode, body):
        if obj == registry and opcode == 0:  # wl_registry.global
            name, length = struct.unpack("<II", body[:8])
            iface = body[8:8 + length - 1].decode()
            version = struct.unpack("<I", body[8 + length + (-length % 4):][:4])[0]
            globals_[iface] = (name, version)

    wl.roundtrip(on_event)
    if "zwlr_virtual_pointer_manager_v1" not in globals_ or "wl_seat" not in globals_:
        print(f"no virtual pointer protocol here: {sorted(globals_)}", file=sys.stderr)
        return 2

    def bind(iface, version):
        name, offered = globals_[iface]
        oid = wl.new_id()
        wl.send(registry, 0, struct.pack("<I", name) + string(iface)
                + struct.pack("<II", min(version, offered), oid))
        return oid

    seat = bind("wl_seat", 1)
    manager = bind("zwlr_virtual_pointer_manager_v1", 1)
    pointer = wl.new_id()
    wl.send(manager, 0, struct.pack("<II", seat, pointer))  # create_virtual_pointer
    wl.roundtrip()
    print("ready", flush=True)
    start = time.monotonic()
    for line in sys.stdin:
        parts = line.split()
        if len(parts) == 5 and parts[0] == "move":
            x, y, w, h = (max(0, int(float(v))) for v in parts[1:])
            ms = int((time.monotonic() - start) * 1000) & 0xFFFFFFFF
            wl.send(pointer, 1, struct.pack("<IIIII", ms, x, y, max(w, 1), max(h, 1)))  # motion_absolute
            wl.send(pointer, 4)  # frame
            wl.roundtrip()
            print("moved", flush=True)
        elif len(parts) == 2 and parts[0] == "scroll":
            # Wheel clicks down (positive) or up, where the pointer is: 15 units a click.
            clicks = int(parts[1])
            ms = int((time.monotonic() - start) * 1000) & 0xFFFFFFFF
            wl.send(pointer, 5, struct.pack("<I", 0))  # axis_source: wheel
            wl.send(pointer, 7, struct.pack("<IIii", ms, 0, clicks * 15 * 256, clicks))  # axis_discrete
            wl.send(pointer, 4)  # frame
            wl.roundtrip()
            print("scrolled", flush=True)
        elif len(parts) == 2 and parts[0] == "button":
            # A click where the pointer is: 272 is the left button, 273 the right.
            ms = int((time.monotonic() - start) * 1000) & 0xFFFFFFFF
            for state in (1, 0):
                wl.send(pointer, 2, struct.pack("<III", ms, int(parts[1]), state))  # button
                wl.send(pointer, 4)  # frame
                wl.roundtrip()
                time.sleep(0.08)
                ms += 80
            print("clicked", flush=True)
    wl.send(pointer, 8)  # destroy
    wl.roundtrip()
    return 0


if __name__ == "__main__":
    sys.exit(main())
