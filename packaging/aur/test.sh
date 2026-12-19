#!/bin/bash
# Builds the AUR package from this tree in a clean Arch container, as an AUR helper would, and
# checks what it installs:
#
#   packaging/aur/test.sh                  # build, install, check; package in target/aur/
#   packaging/aur/test.sh --update-srcinfo # also rewrite packaging/aur/.SRCINFO from PKGBUILD
#
# The release tarball does not exist before the release, so the tree's files are packed under the
# name the PKGBUILD downloads, and makepkg uses that file. Needs only Docker; runs on the host's
# architecture (x86_64 here, aarch64 on an aarch64 machine).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
update=0
[ "${1:-}" = --update-srcinfo ] && update=1
ver=$(sed -n 's/^pkgver=//p' packaging/aur/PKGBUILD)
cid=$(docker create --security-opt label=disable -v purser-aur-cargo:/home/builder/.cargo \
  docker.io/library/archlinux:latest bash -c '
set -euo pipefail
pacman -Syu --noconfirm --needed base-devel cargo pkgconf namcap >/dev/null
useradd -m builder && chown -R builder: /home/builder /work
cd /work
source PKGBUILD
pacman -S --noconfirm --needed --asdeps "${depends[@]}" >/dev/null
su builder -c "makepkg --printsrcinfo" > .SRCINFO.new
su builder -c "nice -n 10 makepkg --noconfirm --skipchecksums"
pkg=$(ls ./purser-desktop-[0-9]*.pkg.tar.zst)
namcap PKGBUILD "$pkg" | tee /tmp/namcap.log
! grep -q " E: " /tmp/namcap.log || { echo "namcap found errors" >&2; exit 1; }
pacman -U --noconfirm "$pkg" >/dev/null
for f in /usr/bin/purser-desktop /usr/share/applications/io.github.mlamoure.Purser.desktop \
         /usr/share/metainfo/io.github.mlamoure.Purser.metainfo.xml \
         /usr/share/icons/hicolor/scalable/apps/io.github.mlamoure.Purser.svg \
         /usr/share/licenses/purser-desktop/LICENSE; do
  test -e "$f" || { echo "missing after install: $f" >&2; exit 1; }
done
grep -q "x-scheme-handler/purser" /usr/share/applications/io.github.mlamoure.Purser.desktop
ldd /usr/bin/purser-desktop | grep "not found" && { echo "unresolved libraries" >&2; exit 1; }
mkdir -p /out && cp "$pkg" .SRCINFO.new /out/
echo "== AUR package OK: $(basename "$pkg")"
')
trap 'docker rm -f "$cid" >/dev/null' EXIT
tmp=$(mktemp -d)
trap 'docker rm -f "$cid" >/dev/null; rm -rf "$tmp"' EXIT
mkdir -p "$tmp/work"
cp packaging/aur/PKGBUILD "$tmp/work/"
git ls-files -z --cached --others --exclude-standard \
  | tar --null -T - --transform "s,^,purser-desktop-linux-$ver/," -czf "$tmp/work/purser-desktop-$ver.tar.gz"
tar -C "$tmp" -cf - work | docker cp - "$cid:/"
docker start -a "$cid"
mkdir -p target/aur
docker cp "$cid:/out/." target/aur/
if [ $update = 1 ]; then
  mv target/aur/.SRCINFO.new packaging/aur/.SRCINFO
elif ! diff -u packaging/aur/.SRCINFO target/aur/.SRCINFO.new; then
  echo ".SRCINFO is out of date: run packaging/aur/test.sh --update-srcinfo" >&2
  exit 1
fi
ls -l target/aur/*.pkg.tar.zst
