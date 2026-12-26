#!/bin/bash
# start.sh <name>   Make a separate Linux desktop, or start it again. Its files and sign-ins stay in the volume plan6-desktop-<name>.
# SIZE=1440x900 start.sh <name>              another size of the screen
# APPS="chromium libreoffice" start.sh <name>   other apps than Firefox, Thunar and Mousepad: any packages of Alpine Linux
set -euo pipefail
N=${1:-}; HERE=$(cd "$(dirname "$0")" && pwd -P); ROOT=$(cd "$HERE/../.." && pwd -P); . "$HERE/engine"; IMG=${IMG:-plan6-desktop:local}
[ -z "${APPS:-}" ] || IMG=plan6-desktop:$(printf %s "$APPS" | cksum | cut -d' ' -f1)
if $D inspect "$N" >/dev/null 2>&1; then
  ours || { echo "$N is something else than a desktop of plan6; choose another name" >&2; exit 1; }
  if running; then echo "$N is running"; exit; fi
  [ -n "${APPS:-}${SIZE:-}${NEW:-}" ] || { $D start "$N" >/dev/null; echo "$N is running again"; exit; }
  $D rm "$N" >/dev/null # its files are in the volume
fi
echo "Preparing the desktop. The first time takes some minutes."
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT # only what the image needs, and the same for Docker and Podman
COPYFILE_DISABLE=1 tar -C "$ROOT" -c Cargo.toml Cargo.lock core/Cargo.toml desktop/driver desktop/linux | tar -C "$T" -x
$D build -q ${BASE:+--build-arg BASE="$BASE"} ${APPS:+--build-arg APPS="$APPS"} ${BUILD_NETWORK:+--network "$BUILD_NETWORK"} -t "$IMG" -f "$T/desktop/linux/Dockerfile" "$T" >/dev/null
# No rights at all. The port is for view.sh, only this computer reaches it, and nothing listens there until then.
$D run -d --name "$N" --hostname "$N" --label plan6=desktop --cap-drop ALL --security-opt no-new-privileges --pids-limit 2000 --shm-size 1g ${MEMORY:+--memory "$MEMORY"} ${NETWORK:+--network "$NETWORK"} -e SIZE="${SIZE:-1280x800}" -v "plan6-desktop-$N:/home/owner" -p 127.0.0.1::5900 "$IMG" >/dev/null
for _ in $(seq 100); do $D exec "$N" test -f /tmp/run/env 2>/dev/null && { echo "$N is ready. See it with: desktop/linux/view.sh $N --watch"; exit; }; running || break; sleep 0.2; done
echo "The desktop did not start:" >&2; $D logs --tail 20 "$N" >&2; exit 1
