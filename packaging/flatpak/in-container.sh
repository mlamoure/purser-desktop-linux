#!/bin/bash
# Runs inside the build container (packaging/flatpak/build.sh): installs the runtimes, vendors
# the crates, builds the app with flatpak-builder and writes the bundle to /out.
set -euo pipefail
arch=${ARCH:?}
branch=26.08
flathub=https://dl.flathub.org/repo/flathub.flatpakrepo
export FLATPAK_USER_DIR=/cache/flatpak CARGO_HOME=/cache/cargo
cd /src
. packaging/app.env
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

echo "== validating the desktop file and metainfo"
desktop-file-validate "packaging/linux/$PURSER_APP_ID.desktop"
appstreamcli validate --no-net --explain "packaging/linux/$PURSER_APP_ID.metainfo.xml"

echo "== runtimes ($arch, $branch)"
flatpak --user remote-add --if-not-exists flathub "$flathub"
flatpak --user install -y --noninteractive --arch="$arch" flathub \
  "org.freedesktop.Platform//$branch" "org.freedesktop.Sdk//$branch"

echo "== vendoring crates"
mkdir -p .cargo
cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml

echo "== flatpak-builder"
flatpak-builder --user --arch="$arch" --force-clean --disable-rofiles-fuse \
  --state-dir=/cache/builder-state --repo=/cache/repo \
  "/cache/build-$arch" "packaging/flatpak/$PURSER_APP_ID.yml"

mkdir -p /out
bundle="/out/purser-$version-$arch.flatpak"
flatpak build-bundle --arch="$arch" --runtime-repo="$flathub" /cache/repo "$bundle" "$PURSER_APP_ID"
echo "== bundle: $(basename "$bundle") ($(du -h "$bundle" | cut -f1))"
