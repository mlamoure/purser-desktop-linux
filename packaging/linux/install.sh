#!/bin/sh
# Installs a built Purser for Linux into a package root, the same way for every package:
#   packaging/linux/install.sh <built binary> <destdir> <prefix>
# Flatpak: `install.sh target/release/<bin> "" /app`; AUR: `install.sh … "$pkgdir" /usr`.
set -eu
bin=$1 destdir=$2 prefix=$3
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
. "$root/packaging/app.env"
id=$PURSER_APP_ID
install -Dm755 "$bin" "$destdir$prefix/bin/purser-desktop"
install -Dm644 "$here/$id.desktop" "$destdir$prefix/share/applications/$id.desktop"
install -Dm644 "$here/$id.metainfo.xml" "$destdir$prefix/share/metainfo/$id.metainfo.xml"
install -Dm644 "$here/$id.svg" "$destdir$prefix/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "$root/LICENSE" "$destdir$prefix/share/licenses/$id/LICENSE"
