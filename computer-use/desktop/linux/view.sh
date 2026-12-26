#!/bin/bash
# view.sh <name>           See and use the desktop in a window. The agent waits while you use the mouse or keyboard.
# view.sh <name> --watch   See it only: your mouse and keyboard do nothing.
set -euo pipefail
N=${1:-}; HERE=$(cd "$(dirname "$0")" && pwd -P); . "$HERE/engine"
case ${2:-} in ''|--watch) ;; *) sed -n '2,3s/^# //p' "$0" >&2; exit 2 ;; esac
running && ours || { echo "the desktop $N is not running; start it with desktop/linux/start.sh $N" >&2; exit 1; }
W=$(LC_ALL=C tr -dc 'a-km-zA-HJ-NP-Z2-9' < /dev/urandom | head -c 8 || true); printf '%s\n' "$W" | $D exec -i "$N" plan6-desktop-view "${2:-}"
A=$($D port "$N" 5900/tcp | head -1)
echo "Open this address in a VNC viewer within 5 minutes. On a Mac, Screen Sharing opens it: open vnc://$A"
echo "  address:  $A"; echo "  password: $W    (for this one time)"
[ -z "${DISPLAY:-}" ] || ! command -v vncviewer >/dev/null || VNC_PASSWORD=$W vncviewer "$A"
