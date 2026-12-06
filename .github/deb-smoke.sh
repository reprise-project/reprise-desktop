#!/bin/bash
# Starts the installed compositor headless on a session bus of its own, opens Notepad on it and
# ends it with SIGTERM. Fails when the session never comes up, Notepad never maps, the compositor
# or a program it started panics (a crash restart keeps the session up), or it exits other than
# cleanly. Runs as root in the nightly's Ubuntu container.
set -euo pipefail

XDG_RUNTIME_DIR=$(mktemp -d)
export XDG_RUNTIME_DIR
log=$XDG_RUNTIME_DIR/reprise.log

pid=$XDG_RUNTIME_DIR/reprise.pid
# shellcheck disable=SC2016 # expanded by the inner shell
REPRISE_LOG_STDERR=1 timeout -k 10s 5m dbus-run-session -- sh -c \
  'echo $$ >"$XDG_RUNTIME_DIR/reprise.pid"; exec reprise --headless --startup reprise-notepad' \
  >"$log" 2>&1 &
session=$!
# timeout passes the TERM on, so a failed check leaves nothing running.
trap 'kill -TERM "$session" 2>/dev/null || true' EXIT

# Waits up to 60 s for a log line matching $1.
heard() {
  for _ in $(seq 120); do
    if grep -q -- "$1" "$log"; then
      return 0
    fi
    if ! kill -0 "$session" 2>/dev/null; then
      break
    fi
    sleep 0.5
  done
  cat "$log"
  echo "::error::no log line matching \"$1\""
  return 1
}

heard 'session up'
heard '"reprise.notepad": mapped'
kill -TERM "$(cat "$pid")"
status=0
wait "$session" || status=$?
cat "$log"
if grep -q -e 'panicked at' -e 'of this login: restarting' "$log"; then
  echo "::error::reprise or a program it started panicked"
  exit 1
fi
if [ "$status" != 0 ] || ! grep -q 'shut down$' "$log"; then
  echo "::error::reprise exited with $status after SIGTERM"
  exit 1
fi
