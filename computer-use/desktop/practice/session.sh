#!/bin/bash
# session.sh <display> <folder> [command...]   Runs a command on a small desktop of its own that nobody sees, and takes it down again.
# Without a command it stays until it is stopped, and writes how to use it to <folder>/env.
set -euo pipefail
D=$1 O=$(realpath -m "$2"); shift 2; mkdir -p "$O/rt"; chmod 700 "$O/rt"; pids=()
end() { for p in "${pids[@]}"; do kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true; }; trap end EXIT; trap 'exit 143' TERM INT
unset WAYLAND_DISPLAY; export DISPLAY=:$D XDG_RUNTIME_DIR=$O/rt XDG_SESSION_TYPE=x11 GTK_MODULES=gail:atk-bridge NO_AT_BRIDGE=0
Xvfb ":$D" -screen 0 "${SIZE:-1280x800}x24" -nolisten tcp -noreset -displayfd 4 4>"$O/x" >"$O/x.log" 2>&1 & pids+=($!)
for _ in $(seq 200); do [ -s "$O/x" ] && break; sleep 0.05; done; [ -s "$O/x" ] || { tail -3 "$O/x.log" >&2; exit 1; } # it says so itself when it can be used
dbus-daemon --session --nofork --print-address=3 3>"$O/bus" >"$O/bus.log" 2>&1 & pids+=($!)
for _ in $(seq 100); do [ -s "$O/bus" ] && break; sleep 0.05; done; DBUS_SESSION_BUS_ADDRESS=$(head -1 "$O/bus"); export DBUS_SESSION_BUS_ADDRESS
for l in /usr/libexec/at-spi-bus-launcher /usr/lib/at-spi2-core/at-spi-bus-launcher /usr/lib/at-spi-bus-launcher; do if [ -x "$l" ]; then "$l" --launch-immediately >"$O/a11y.log" 2>&1 & pids+=($!); break; fi; done
openbox >"$O/openbox.log" 2>&1 & pids+=($!); sleep 0.7; kill -0 $! || { cat "$O/openbox.log" >&2; exit 1; }
printf 'export DISPLAY=%q DBUS_SESSION_BUS_ADDRESS=%q XDG_RUNTIME_DIR=%q XDG_SESSION_TYPE=x11 GTK_MODULES=%q\n' "$DISPLAY" "$DBUS_SESSION_BUS_ADDRESS" "$XDG_RUNTIME_DIR" "$GTK_MODULES" >"$O/env"
if [ $# -gt 0 ]; then "$@"; else wait "${pids[0]}"; fi
