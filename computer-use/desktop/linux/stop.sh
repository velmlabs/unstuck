#!/bin/bash
# stop.sh <name>            Stop the desktop. start.sh brings it back as it was.
# stop.sh <name> --forget   Also delete its files and sign-ins, for good.
set -euo pipefail
N=${1:-}; HERE=$(cd "$(dirname "$0")" && pwd -P); . "$HERE/engine"
case ${2:-} in ''|--forget) ;; *) sed -n '2,3s/^# //p' "$0" >&2; exit 2 ;; esac
if $D inspect "$N" >/dev/null 2>&1; then ours || { echo "$N is not a desktop of plan6" >&2; exit 1; }; $D stop -t 5 "$N" >/dev/null; echo "$N has stopped"; fi
[ "${2:-}" = --forget ] || exit 0
$D rm "$N" >/dev/null 2>&1 || true; $D volume rm "plan6-desktop-$N" >/dev/null && echo "its files are deleted"
