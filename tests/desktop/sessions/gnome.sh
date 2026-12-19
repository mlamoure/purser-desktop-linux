#!/bin/bash
# GNOME Shell as a headless display server with one virtual monitor.
source /suite-src/sessions/common.sh
export XDG_CURRENT_DESKTOP=GNOME XDG_SESSION_DESKTOP=gnome
gsettings set org.gnome.desktop.interface color-scheme default
gsettings set org.gnome.desktop.interface accent-color blue
gnome-shell --headless --wayland --no-x11 --virtual-monitor 1600x1000 --wayland-display wayland-1 \
  > /evidence/compositor.log 2>&1 &
wait_for_socket "$XDG_RUNTIME_DIR/wayland-1" 60
export WAYLAND_DISPLAY=wayland-1
# Services D-Bus starts from here on (the portal, which Shell's own startup can activate) must see
# this desktop; write_env repeats this with the suite's variables once the session is ready.
dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_DESKTOP \
  XDG_SESSION_TYPE 2>/dev/null || true
# The Screenshot portal asks once before letting an app take screenshots, in a dialog that holds up
# every later portal request until answered. Record the answer a person would give (host apps
# have the empty app id), so the suite's screenshots never raise it.
gdbus call --session --dest org.freedesktop.impl.portal.PermissionStore \
  --object-path /org/freedesktop/impl/portal/PermissionStore \
  --method org.freedesktop.impl.portal.PermissionStore.SetPermission \
  screenshot true screenshot '' "['yes']" > /dev/null
python3 /suite-src/checks/gnome_input.py > /evidence/gnome-input.log 2>&1 &
# GNOME Shell starts in the Overview. Leave it now, before any app starts, as the desktop is when a
# person starts an app. A window that maps while the Overview is up or animating can be left
# without the keyboard: Shell hides the Overview but keeps its key focus on the hidden Overview
# controls, so no key reaches any window (issue #21; the Flatpak's slower start made it the rule).
for _ in $(seq 300); do
  grep -q "GNOME Shell started" /evidence/compositor.log && [ -p "$XDG_RUNTIME_DIR/gnome-keys" ] && break
  sleep 0.1
done
sleep 1
echo Escape > "$XDG_RUNTIME_DIR/gnome-keys"
sleep 1
write_env
wait
