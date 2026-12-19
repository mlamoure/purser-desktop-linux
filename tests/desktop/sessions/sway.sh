#!/bin/bash
# Sway on a headless wlroots output. WLR_RENDERER=pixman for software rendering (no GPU).
source /suite-src/sessions/common.sh
export XDG_CURRENT_DESKTOP=sway
export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1
export WLR_RENDERER=${WLR_RENDERER:-gles2}
# The desktop passes install the matching Flatpak GL extension before the GPU pass.
# Both compositor and app need the same GPU to present a Vulkan surface.
if [ -n "${SUITE_FLATPAK_NVIDIA:-}" ]; then
  driver=$(flatpak --gl-drivers | grep -m1 '^nvidia-')
  gl=$(flatpak --user info --arch="$(uname -m)" --show-location "org.freedesktop.Platform.GL.$driver")/files
  export LD_LIBRARY_PATH="$gl/lib" GBM_BACKENDS_PATH="$gl/lib/gbm"
  export __EGL_VENDOR_LIBRARY_DIRS="$gl/glvnd/egl_vendor.d"
  export __EGL_EXTERNAL_PLATFORM_CONFIG_DIRS="$gl/egl/egl_external_platform.d"
fi
sway ${SUITE_SWAY_VERBOSE:+-V} -c /suite-src/sessions/sway.conf > /evidence/compositor.log 2>&1 &
for _ in $(seq 200); do
  WAYLAND_DISPLAY=$(cd "$XDG_RUNTIME_DIR" && ls wayland-? 2>/dev/null | head -1) && [ -n "$WAYLAND_DISPLAY" ] && break
  sleep 0.05
done
export WAYLAND_DISPLAY
export SWAYSOCK=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock | head -1)
# Optional refresh rate for the frame-timing job (the headless output defaults to 60 Hz).
if [ -n "${SUITE_OUTPUT_HZ:-}" ]; then
  for _ in $(seq 50); do swaymsg -q "output HEADLESS-1 mode 1600x1000@${SUITE_OUTPUT_HZ}Hz" && break; sleep 0.1; done
fi
swaymsg -t get_outputs > /evidence/outputs.json
# A keyboard on the seat, as a real session has: without one no window ever gets keyboard
# focus, and AccessKit (rightly) reports no focused window to Orca.
wtype -s 2000000000 "" &
write_env
wait
