# Sourced by each desktop's session script. Sets up what a login session would: the runtime
# directory, a session bus at a fixed address, accessibility on, speech captured to a log.
set -eu
export XDG_RUNTIME_DIR=/tmp/xdg
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus
export XDG_SESSION_TYPE=wayland
export SUITE_SPEECH_LOG=/evidence/speech.log
export SUITE_BROWSER_LOG=/evidence/browser.log
export NO_AT_BRIDGE=0 GTK_A11Y=atspi
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
mkdir -p /evidence

dbus-daemon --session --address="$DBUS_SESSION_BUS_ADDRESS" --nofork --nopidfile \
  > /evidence/dbus.log 2>&1 &
for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/bus" ] && break; sleep 0.05; done
# A stand-in system bus: GNOME Shell (and others) refuse to start without one. It runs the
# session policy and offers no system services; callers that need logind and the like see
# them missing, as on a minimal system.
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/system_bus
dbus-daemon --config-file=/usr/share/dbus-1/session.conf --address="$DBUS_SYSTEM_BUS_ADDRESS" \
  --nofork --nopidfile > /evidence/system-dbus.log 2>&1 &
for _ in $(seq 100); do [ -S "$XDG_RUNTIME_DIR/system_bus" ] && break; sleep 0.05; done

# Speech goes to the capture module (speechd-capture writes each utterance to the speech log).
# speech-dispatcher opens an audio device for every module, even one that never plays sound, so
# give it ALSA's null device: there is no sound server in the container.
printf 'pcm.!default { type null }\nctl.!default { type hw card 0 }\n' > "$HOME/.asoundrc"
mkdir -p "$HOME/.config/speech-dispatcher"
{ cat /etc/speech-dispatcher/speechd.conf; printf '\nAudioOutputMethod "alsa"\n'; } \
  > "$HOME/.config/speech-dispatcher/speechd.conf"

# A Secret Service keyring, unlocked, as a login session has (the app keeps its sign-in there).
# It starts before the desktop so it, not a desktop's own wallet, owns org.freedesktop.secrets.
printf 'suite-keyring-password-0001' | gnome-keyring-daemon --unlock --components=secrets \
  --daemonize > "$XDG_RUNTIME_DIR/keyring.env" 2> /evidence/keyring.log || true

# System trust as this desktop's distribution has it, plus the suite's "public" CA (a server
# with a publicly trusted certificate). rustls-native-certs reads SSL_CERT_FILE.
if [ -f /suite/public-ca.pem ]; then
  cat /etc/ssl/certs/ca-certificates.crt /suite/public-ca.pem > "$XDG_RUNTIME_DIR/system-trust.pem"
  export SSL_CERT_FILE="$XDG_RUNTIME_DIR/system-trust.pem"
fi

# Accessibility on before any app starts: AccessKit only builds its AT-SPI tree when it is.
gsettings set org.gnome.desktop.interface toolkit-accessibility true || true

wait_for_socket() {  # wait_for_socket <path> <seconds>
  for _ in $(seq $(( $2 * 20 ))); do [ -S "$1" ] && return 0; sleep 0.05; done
  echo "no socket $1 after $2 s" >&2; return 1
}

# Everything a `docker exec` needs to join this session.
write_env() {
  {
    for v in XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS DBUS_SYSTEM_BUS_ADDRESS XDG_SESSION_TYPE XDG_CURRENT_DESKTOP \
             WAYLAND_DISPLAY SUITE_SPEECH_LOG SUITE_BROWSER_LOG GTK_A11Y SSL_CERT_FILE \
             HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK; do
      [ -n "${!v:-}" ] && printf 'export %s=%q\n' "$v" "${!v}"
    done
  } > "$XDG_RUNTIME_DIR/env"
  dbus-update-activation-environment WAYLAND_DISPLAY XDG_CURRENT_DESKTOP XDG_SESSION_TYPE \
    SUITE_SPEECH_LOG SUITE_BROWSER_LOG GTK_A11Y SSL_CERT_FILE 2>/dev/null || true
  gdbus call --session --dest org.a11y.Bus --object-path /org/a11y/bus \
    --method org.freedesktop.DBus.Properties.Set org.a11y.Status IsEnabled '<true>' >/dev/null || true
  touch "$XDG_RUNTIME_DIR/ready"
}
