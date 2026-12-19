#!/bin/bash
# Omarchy-style session: Hyprland (Lua config, as Omarchy 4) with Omarchy's theme state in
# ~/.local/state/omarchy. Hyprland has no headless backend, so it runs nested (aquamarine's
# Wayland backend) in headless Mutter, which offers the xdg_wm_base version 6 it needs (Sway and
# Weston offer 5); every check talks to Hyprland's own socket.
source /suite-src/sessions/common.sh
mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 --wayland-display wayland-1 \
  > /evidence/parent-compositor.log 2>&1 &
wait_for_socket "$XDG_RUNTIME_DIR/wayland-1" 30
PARENT=wayland-1

# Omarchy's theme state: the theme directory and its name, as omarchy-theme-set leaves them.
state=$HOME/.local/state/omarchy/current
mkdir -p "$state"
cp -r /suite-src/fixtures/omarchy-themes/tokyo-night "$state/theme"
echo tokyo-night > "$state/theme.name"
# Omarchy's font choice: omarchy-font-set keeps the monospace family in the user's fontconfig.
# JetBrains Mono, not the image's default (Noto Sans Mono) or the Flatpak runtime's (DejaVu Sans
# Mono), so the screenshots show whether the app (and its sandbox) honours the person's setting.
mkdir -p "$HOME/.config/fontconfig"
cat > "$HOME/.config/fontconfig/fonts.conf" <<'XML'
<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <alias>
    <family>monospace</family>
    <prefer><family>JetBrains Mono</family></prefer>
  </alias>
</fontconfig>
XML

export XDG_CURRENT_DESKTOP=Hyprland
WAYLAND_DISPLAY=$PARENT Hyprland --config /suite-src/sessions/hyprland.lua \
  > /evidence/compositor.log 2>&1 &
for _ in $(seq 300); do
  WAYLAND_DISPLAY=$(cd "$XDG_RUNTIME_DIR" && ls wayland-? 2>/dev/null | grep -vx "$PARENT" | head -1)
  [ -n "$WAYLAND_DISPLAY" ] && break
  sleep 0.1
done
[ -n "$WAYLAND_DISPLAY" ] || { echo "Hyprland made no socket" >&2; exit 1; }
export WAYLAND_DISPLAY
for _ in $(seq 100); do
  HYPRLAND_INSTANCE_SIGNATURE=$(ls "$XDG_RUNTIME_DIR/hypr" 2>/dev/null | head -1) && [ -n "$HYPRLAND_INSTANCE_SIGNATURE" ] && break
  sleep 0.1
done
export HYPRLAND_INSTANCE_SIGNATURE
wtype -s 2000000000 "" &
write_env
wait
