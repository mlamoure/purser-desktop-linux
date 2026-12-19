#!/bin/bash
# Builds the Flatpak bundle for one architecture into target/flatpak/:
#
#   packaging/flatpak/build.sh            # x86_64
#   packaging/flatpak/build.sh aarch64    # aarch64, emulated (qemu-user binfmt), much slower
#
# Needs only Docker. flatpak-builder runs in a privileged container (bubblewrap needs its own
# namespaces); the source goes in with `docker cp`, not a bind mount, so the same script works
# from a CI job that talks to the host's Docker. Runtimes, crates and flatpak-builder's state stay
# in the volume `purser-flatpak-cache` between runs. PURSER_BUILD_CPUS (e.g. 3) caps the
# container's CPUs; CI sets it, because the container is not bound by the job's own limits.
set -euo pipefail
arch=${1:-x86_64}
case $arch in x86_64|aarch64) ;; *) echo "unknown architecture: $arch" >&2; exit 2 ;; esac
root=$(cd "$(dirname "$0")/../.." && pwd)
cd "$root"
image=purser-packaging/flatpak
docker build -q -f packaging/flatpak/Containerfile -t "$image" packaging/flatpak >/dev/null
if [ "$arch" = aarch64 ] && [ "$(uname -m)" != aarch64 ] \
   && ! grep -qs '^flags: .*F' /proc/sys/fs/binfmt_misc/qemu-aarch64; then
  echo "aarch64 on $(uname -m) needs qemu-user registered with binfmt_misc (flag F)" >&2
  exit 1
fi
limit=()
[ -n "${PURSER_BUILD_CPUS:-}" ] && limit=(--cpus "$PURSER_BUILD_CPUS")
cid=$(docker create --privileged --security-opt label=disable "${limit[@]}" \
  -v purser-flatpak-cache:/cache -e ARCH="$arch" "$image" /src/packaging/flatpak/in-container.sh)
trap 'docker rm -f "$cid" >/dev/null' EXIT
# The repository's files as they are now (committed or not; ignored files left out).
git ls-files -z --cached --others --exclude-standard \
  | tar --null -T - --transform 's,^,src/,' -cf - \
  | docker cp - "$cid:/"
docker start -a "$cid"
mkdir -p target/flatpak
docker cp "$cid:/out/." target/flatpak/
ls -l target/flatpak/*.flatpak
