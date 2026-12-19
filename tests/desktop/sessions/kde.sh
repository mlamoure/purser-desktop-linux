#!/bin/bash
# KDE Plasma's compositor, KWin, on its virtual backend (no display hardware), with the Plasma
# portal and Breeze decorations.
source /suite-src/sessions/common.sh
export XDG_CURRENT_DESKTOP=KDE KDE_FULL_SESSION=true KDE_SESSION_VERSION=6
export QT_QPA_PLATFORM=wayland
# Screenshots go through KWin's ScreenShot2 interface, which only trusts known apps.
export KWIN_SCREENSHOT_NO_PERMISSION_CHECKS=1
kwin_wayland --virtual --width 1600 --height 1000 --no-lockscreen --socket wayland-1 \
  > /evidence/compositor.log 2>&1 &
wait_for_socket "$XDG_RUNTIME_DIR/wayland-1" 30
export WAYLAND_DISPLAY=wayland-1
# The person's UI font in kdeglobals: Cantarell, not the image's fontconfig default (Noto Sans),
# so the screenshots show whether the app (and its sandbox) reads Plasma's setting.
kwriteconfig6 --file kdeglobals --group General --key font "Cantarell,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1"
# The Secret portal (what the Flatpak uses): Plasma routes it to KWallet, whose first use waits on
# a wallet-creation dialog nobody answers here. Use the session's GNOME Keyring instead, the same
# store the raw binary reaches through the Secret Service. (Real KWallet is not covered.)
mkdir -p "$HOME/.config/xdg-desktop-portal"
cat > "$HOME/.config/xdg-desktop-portal/kde-portals.conf" <<'CONF'
[preferred]
default=kde
org.freedesktop.impl.portal.Settings=kde;gtk;
org.freedesktop.impl.portal.Secret=gnome-keyring
org.freedesktop.impl.portal.Notification=plasmanotify
CONF
write_env
# Only now (it starts the portal, which must see the session's environment).
plasma-apply-colorscheme BreezeLight > /evidence/colorscheme.log 2>&1 || true
wait
