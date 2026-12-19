#!/bin/bash
# Installs a Purser Flatpak bundle into the tester's installation inside a desktop container:
#   flatpak-install.sh <bundle> <arch>
# The installation is a Docker volume (suite.py), so the runtime is downloaded once per arch.
set -euo pipefail
bundle=$1 arch=$2
branch=26.08
flatpak --user remote-add --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
# The runtime and its Mesa (software Vulkan included) for this architecture.
flatpak --user install -y --noninteractive --arch="$arch" flathub \
  "org.freedesktop.Platform//$branch" "org.freedesktop.Platform.GL.default//$branch"
flatpak --user install -y --noninteractive --reinstall --bundle "$bundle"
flatpak --user info --show-permissions io.github.mlamoure.Purser
# The installed app's own desktop file handles purser:// links (the person's mimeapps.list wins
# over the image's, which points at the raw binary).
gio mime x-scheme-handler/purser io.github.mlamoure.Purser.desktop
