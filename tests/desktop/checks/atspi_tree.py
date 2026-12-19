#!/usr/bin/env python3
"""Print the accessibility tree of an application as the AT-SPI registry exposes it."""
import sys
import gi
gi.require_version("Atspi", "2.0")
from gi.repository import Atspi


def dump(node, depth=0, max_depth=12, max_children=12, out=sys.stdout):
    try:
        role = node.get_role_name()
        name = node.get_name()
        states = [Atspi.StateType(s).value_nick for s in node.get_state_set().get_states()
                  if Atspi.StateType(s).value_nick in ("focused", "selected", "focusable", "showing")]
        ifaces = node.get_interfaces()
        out.write(f"{'  ' * depth}[{role}] {name!r} {states} {ifaces}\n")
        n = node.get_child_count()
        if depth < max_depth:
            for i in range(min(n, max_children)):
                dump(node.get_child_at_index(i), depth + 1, max_depth, max_children, out)
            if n > max_children:
                out.write(f"{'  ' * (depth + 1)}… {n - max_children} more\n")
    except Exception as exc:  # a node can vanish while walking
        out.write(f"{'  ' * depth}<error {exc}>\n")


def main():
    app_name = sys.argv[1] if len(sys.argv) > 1 else "purser-desktop"
    desktop = Atspi.get_desktop(0)
    names = []
    for i in range(desktop.get_child_count()):
        app = desktop.get_child_at_index(i)
        names.append(app.get_name())
        if app.get_name() == app_name:
            dump(app)
            return 0
    print(f"no application {app_name!r}; registered: {names}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
