#!/bin/sh
# Check that the external commands and verbs TDM calls exist on this system.
#
# The power buttons once ran `loginctl poweroff`, which loginctl in systemd 255
# on Debian/Ubuntu no longer has, so every press failed and nothing said why.
# Unit tests cannot see a tool change underneath us; this can.
#
#   scripts/check-commands.sh           # cage/startx only noted if absent
#   scripts/check-commands.sh --strict  # everything required (CI)
set -u

strict=0
[ "${1:-}" = "--strict" ] && strict=1
fail=0

# Required anywhere: the power path cannot work without them.
for cmd in systemctl pkcheck loginctl; do
  command -v "$cmd" >/dev/null 2>&1 || { echo "missing command: $cmd"; fail=1; }
done

# The verbs the greeter asks for. `loginctl` is only a fallback and is expected
# to be missing some of them; `systemctl` must have all of them.
verb() {
  "$1" --help 2>&1 | grep -qE "^[[:space:]]+$2([[:space:]]|\$)" && return 0
  echo "missing verb: $1 $2"
  fail=1
}
for v in poweroff reboot suspend; do
  verb systemctl "$v"
done

# Guard the ordering in the source: loginctl must never be the first choice.
if ! grep -q '"/usr/bin/systemctl"' src/power.rs; then
  echo "src/power.rs no longer tries systemctl first"
  fail=1
fi

# Installer/session dependencies. Not every developer machine has cage, so they
# are only fatal in --strict mode (which CI uses).
need() {
  command -v "$1" >/dev/null 2>&1 && return 0
  if [ "$strict" = 1 ]; then
    echo "missing command: $1"
    fail=1
  else
    echo "note: $1 is not installed here (not required outside CI)"
  fi
}
need cage
need startx
need dbus-run-session

if [ "$fail" = 0 ]; then
  echo "external commands look good"
fi
exit "$fail"
