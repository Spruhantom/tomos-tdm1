#!/bin/bash
# Drive the real greeter on a virtual screen and check what a person at the
# screen would get: pixels (does the screen blank, does a key bring it back),
# the status label's text, and the power buttons' state.
#
# `TDM_TRACE_UI=1` makes the greeter echo the status label and every power
# button (with its polkit verdict and tooltip), so those checks read the real
# widgets instead of guessing from the picture.
#
# Needs: Xvfb, xdotool, ImageMagick, python3, pkcheck, passwordless sudo (for
# the polkit rules) — i.e. the CI runner.
set -u

IM=$(command -v magick || command -v convert)
here=$(cd "$(dirname "$0")/.." && pwd)
cd "$here" || exit 1
greeter=./target/release/tdm-greeter
work=$(mktemp -d)

brightness() { # $1 = png to write; prints the mean brightness, 0..1
  import -window root "$1" >/dev/null 2>&1
  "$IM" "$1" -colorspace Gray -format '%[fx:mean]' info:
}

wait_brightness() { # $1=min|max $2=threshold $3=tries $4=png
  local i value
  for i in $(seq 1 "$3"); do
    value=$(brightness "$4")
    echo "  brightness $value (try $i, want $1 $2)"
    if [ "$1" = min ]; then
      awk -v v="$value" -v t="$2" 'BEGIN { exit !(v >= t) }' && return 0
    else
      awk -v v="$value" -v t="$2" 'BEGIN { exit !(v <= t) }' && return 0
    fi
    sleep 1
  done
  return 1
}

greeter_window() {
  local w
  w=$(xdotool search --onlyvisible --name 'Tom OS' 2>/dev/null | head -1)
  [ -n "$w" ] || w=$(xdotool search --onlyvisible --class tdm-greeter 2>/dev/null | head -1)
  printf '%s' "$w"
}

win_now() {
  local w
  w=$(greeter_window)
  if [ -z "$w" ]; then
    xwininfo -root -tree
    echo "no greeter window"
    exit 1
  fi
  printf '%s' "$w"
}

wait_for() { # $1 = text, $2 = log, $3 = seconds
  local i
  for i in $(seq 1 "$3"); do
    grep -q "$1" "$2" && return 0
    sleep 1
  done
  return 1
}

# Each power button's real GTK state, from the greeter's own trace.
expect_power() { # $1 = log, $2 = sensitive value
  local action line
  for action in suspend reboot power-off; do
    line=$(grep -F "org.freedesktop.login1.$action) sensitive=$2 " "$1" | tail -1)
    if [ -z "$line" ]; then
      echo "the $action button is not sensitive=$2:"
      grep -F "org.freedesktop.login1.$action" "$1" | tail -2
      return 1
    fi
    echo "  ${line#tdm-greeter: }"
  done
}

expect_power_refused() { # $1 = log: disabled, and the tooltip says why
  local action
  for action in suspend reboot power-off; do
    grep -qF "org.freedesktop.login1.$action) sensitive=false tooltip=Not allowed by polkit: org.freedesktop.login1.$action" "$1" \
      || {
        echo "the $action button is not disabled with its polkit reason:"
        grep -F "org.freedesktop.login1.$action" "$1" | tail -2
        return 1
      }
    echo "  $action: disabled, tooltip names the polkit action"
  done
}

# The freeze has to be visible in both directions: for every button, a
# sensitive=false line must be followed later by a sensitive=true one.
expect_power_frozen_then_back() { # $1 = log
  local action frozen back
  for action in suspend reboot power-off; do
    frozen=$(grep -n "org.freedesktop.login1.$action) sensitive=false " "$1" | head -1 | cut -d: -f1)
    back=$(grep -n "org.freedesktop.login1.$action) sensitive=true " "$1" | tail -1 | cut -d: -f1)
    if [ -z "$frozen" ] || [ -z "$back" ] || [ "$back" -le "$frozen" ]; then
      echo "the $action button did not freeze and then come back:"
      grep -F "org.freedesktop.login1.$action" "$1"
      return 1
    fi
    echo "  $action: frozen while signing in, enabled again after it failed"
  done
}

polkit_rule() { # $1 = allow|deny, for this user only
  local result
  [ "$1" = allow ] && result=YES || result=NO
  sudo tee /etc/polkit-1/rules.d/49-tdm-ci.rules >/dev/null <<EOF || return 1
polkit.addRule(function(action, subject) {
    if (action.id.indexOf("org.freedesktop.login1.") === 0 && subject.user === "$(id -un)") {
        return polkit.Result.$result;
    }
});
EOF
}

polkit_verdict() { # $1 = allows|denies, for exactly the greeter's situation
  local code
  pkcheck --action-id org.freedesktop.login1.power-off --process $$ >/dev/null 2>&1
  code=$?
  if [ "$1" = allows ]; then
    [ "$code" = 0 ]
  else
    [ "$code" = 1 ] || [ "$code" = 2 ]
  fi
}

wait_polkit() { # $1 = allows|denies
  local i
  for i in $(seq 1 20); do
    polkit_verdict "$1" && return 0
    sleep 1
  done
  return 1
}

cleanup() {
  kill "$xvfb" 2>/dev/null || true
  kill "${g:-}" "${mock:-}" 2>/dev/null || true
  sudo rm -f /etc/polkit-1/rules.d/49-tdm-ci.rules 2>/dev/null || true
}

Xvfb :99 -screen 0 1280x800x24 > "$work/xvfb.log" 2>&1 &
xvfb=$!
trap cleanup EXIT
sleep 1
# No a11y bus here; GTK otherwise waits for one on every window.
export DISPLAY=:99 GSK_RENDERER=cairo TDM_WINDOWED=1 GTK_A11Y=none

mkdir -p "$work/sessions/wayland-sessions"
# A white wallpaper makes "blanked" (black) unmistakable.
"$IM" -size 64x64 xc:white "$work/white.png"
# The greeter refuses to sign in when no desktop is installed, so give it one
# (the runner has none).
printf '[Desktop Entry]\nName=CI Desktop\nExec=true\nType=Application\n' > "$work/sessions/wayland-sessions/ci.desktop"
printf 'theme = light\nbackground = %s/white.png\nsession_dirs = %s/sessions\n' "$work" "$work" > "$work/conf"

echo "=== blanking: blank_after = 5 ==="
printf 'blank_after = 5\n' >> "$work/conf"
TDM_CONFIG=$work/conf TDM_STATE=$work/state "$greeter" > "$work/blank.log" 2>&1 &
g=$!
wait_brightness min 0.30 20 "$work/awake.png" || { cat "$work/blank.log"; echo "the login screen never came up"; exit 1; }
win=$(win_now)
echo "window: $win"
wait_brightness max 0.05 20 "$work/blank.png" || { cat "$work/blank.log"; echo "the screen did not blank after blank_after = 5"; exit 1; }
xdotool windowfocus "$win"
xdotool key space
wait_brightness min 0.30 20 "$work/woken.png" || { cat "$work/blank.log"; echo "a key press did not wake the screen"; exit 1; }
kill "$g" 2>/dev/null || true
g=
sleep 1

echo "=== the 45s notice when the desktop never starts ==="
python3 scripts/fake-greetd.py "$work/stuck.sock" hang >> "$work/mock.log" 2>&1 &
mock=$!
for _ in $(seq 1 50); do [ -S "$work/stuck.sock" ] && break; sleep 0.1; done
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 GREETD_SOCK=$work/stuck.sock \
  "$greeter" > "$work/stuck.log" 2>&1 &
g=$!
sleep 2
win=$(win_now)
xdotool windowfocus "$win"
xdotool type --delay 30 'secret'
xdotool key Return
wait_for 'status: Starting your desktop' "$work/stuck.log" 20 || { cat "$work/stuck.log"; echo "the sign-in never reached Starting"; exit 1; }
echo "waiting out the 45s watchdog…"
wait_for 'taking unusually long' "$work/stuck.log" 75 || { cat "$work/stuck.log"; echo "no stuck-session notice after 45 seconds"; exit 1; }
kill -0 "$g" || { echo "the greeter died while waiting"; exit 1; }
grep -q 'The desktop is taking unusually long to start' "$work/stuck.log" || { cat "$work/stuck.log"; exit 1; }
echo "  the screen says the desktop is taking unusually long, and the greeter is still up"
kill "$g" "$mock" 2>/dev/null || true
g=
mock=
sleep 1

echo "=== polkit-refused power buttons ==="
if ! command -v pkcheck >/dev/null; then echo "pkcheck is missing"; exit 1; fi
polkit_rule deny || { echo "cannot write a polkit rule"; exit 1; }
wait_polkit denies || { echo "polkit did not deny org.freedesktop.login1.power-off"; exit 1; }
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 "$greeter" > "$work/refuse.log" 2>&1 &
g=$!
sleep 2
expect_power_refused "$work/refuse.log" || { cat "$work/refuse.log"; exit 1; }
# A greyed-out button cannot show a tooltip, so the reason must be on screen.
grep -q 'power note: Power actions are not allowed here (polkit). Hold the power button' "$work/refuse.log" \
  || { cat "$work/refuse.log"; echo "the refusal is not visible on the screen"; exit 1; }
echo "  the reason is written next to the buttons, not only in a tooltip"
kill "$g" 2>/dev/null || true
g=
sleep 1

echo "=== enabled when polkit allows it, frozen during a sign-in, back after it fails ==="
polkit_rule allow || { echo "cannot write a polkit rule"; exit 1; }
wait_polkit allows || { echo "polkit did not allow org.freedesktop.login1.power-off"; exit 1; }
# `reject` holds the answer for five seconds, then refuses the password: the
# buttons must be frozen in the meantime and enabled again once it fails.
python3 scripts/fake-greetd.py "$work/freeze.sock" reject >> "$work/mock.log" 2>&1 &
mock=$!
for _ in $(seq 1 50); do [ -S "$work/freeze.sock" ] && break; sleep 0.1; done
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 GREETD_SOCK=$work/freeze.sock \
  "$greeter" > "$work/freeze.log" 2>&1 &
g=$!
sleep 2
expect_power "$work/freeze.log" true || { cat "$work/freeze.log"; exit 1; }
win=$(win_now)
xdotool windowfocus "$win"
xdotool type --delay 30 'secret'
xdotool key Return
wait_for 'status: Signing in' "$work/freeze.log" 10 || { cat "$work/freeze.log"; echo "the sign-in never started"; exit 1; }
expect_power "$work/freeze.log" false || { cat "$work/freeze.log"; exit 1; }
wait_for 'Wrong username or password' "$work/freeze.log" 20 || { cat "$work/freeze.log"; echo "the refused sign-in was not reported"; exit 1; }
expect_power_frozen_then_back "$work/freeze.log" || { cat "$work/freeze.log"; exit 1; }

kill "$g" "$mock" 2>/dev/null || true
g=
mock=
sleep 1

echo "=== a PAM code prompt gets its own field ==="
# pam_google_authenticator asks for the password and then for a code. The
# password typed on the screen must answer the first prompt, and the code must
# be typed into the extra field the greeter shows for it.
python3 scripts/fake-greetd.py "$work/otp.sock" otp >> "$work/mock.log" 2>&1 &
mock=$!
for _ in $(seq 1 50); do [ -S "$work/otp.sock" ] && break; sleep 0.1; done
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 GREETD_SOCK=$work/otp.sock \
  "$greeter" > "$work/otp.log" 2>&1 &
g=$!
sleep 2
win=$(win_now)
xdotool windowfocus "$win"
xdotool type --delay 30 'secret'
xdotool key Return
wait_for 'status: Verification code:' "$work/otp.log" 20 || { cat "$work/otp.log" "$work/mock.log"; echo "the code prompt never reached the screen"; exit 1; }
echo "  the typed password answered the password prompt, and the screen asks for a code"
# The field takes the keyboard a frame or two after it appears; a person would
# not type faster than that either.
sleep 1
xdotool type --delay 30 '000000'
xdotool key Return
wait_for 'Invalid verification code' "$work/otp.log" 20 || { cat "$work/otp.log" "$work/mock.log"; echo "a wrong code was not refused"; exit 1; }
echo "  a wrong code is refused, with the reason on screen"
# The second attempt asks for the password again, then the code from the app.
xdotool type --delay 30 'secret'
xdotool key Return
wait_for 'status: Verification code:' "$work/otp.log" 20 || { cat "$work/otp.log" "$work/mock.log"; echo "the code prompt did not come back"; exit 1; }
sleep 1
xdotool type --delay 30 '123456'
xdotool key Return
wait_for 'status: Starting your desktop' "$work/otp.log" 20 || { cat "$work/otp.log" "$work/mock.log"; echo "the right code did not sign in"; exit 1; }
echo "  the right code signs in"
kill "$g" "$mock" 2>/dev/null || true
g=
mock=
sleep 1

echo "=== Ctrl+Alt+Delete opens the typed-name row ==="
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 \
  "$greeter" > "$work/other.log" 2>&1 &
g=$!
sleep 2
grep -q 'hint: CTRL + ALT + DELETE' "$work/other.log" \
  || { cat "$work/other.log"; echo "the card does not say Ctrl+Alt+Delete"; exit 1; }
win=$(win_now)
xdotool windowfocus "$win"
xdotool key ctrl+alt+Delete
sleep 1
xdotool type --delay 30 'somebody'
wait_for 'username: somebody' "$work/other.log" 10 \
  || { cat "$work/other.log"; echo "Ctrl+Alt+Delete did not reach the name field"; exit 1; }
echo "  the shortcut moves the keyboard to the name field"
kill "$g" 2>/dev/null || true
g=
sleep 1

echo "=== stuck_retry returns to the login screen instead of a dead end ==="
printf 'stuck_retry = true\n' >> "$work/conf"
python3 scripts/fake-greetd.py "$work/retry.sock" hang >> "$work/mock.log" 2>&1 &
mock=$!
for _ in $(seq 1 50); do [ -S "$work/retry.sock" ] && break; sleep 0.1; done
TDM_CONFIG=$work/conf TDM_STATE=$work/state TDM_TRACE_UI=1 GREETD_SOCK=$work/retry.sock \
  "$greeter" > "$work/retry.log" 2>&1 &
g=$!
sleep 2
win=$(win_now)
xdotool windowfocus "$win"
xdotool type --delay 30 'secret'
xdotool key Return
wait_for 'status: Starting your desktop' "$work/retry.log" 20 || { cat "$work/retry.log"; echo "the sign-in never reached Starting"; exit 1; }
wait_for 'taking unusually long' "$work/retry.log" 60 || { cat "$work/retry.log"; echo "no stuck notice"; exit 1; }
wait_for 'Returning to the login screen' "$work/retry.log" 30 || { cat "$work/retry.log"; echo "the greeter did not give up on the stuck sign-in"; exit 1; }
for _ in $(seq 1 20); do kill -0 "$g" 2>/dev/null || break; sleep 1; done
if kill -0 "$g" 2>/dev/null; then cat "$work/retry.log"; echo "the greeter kept the dead end"; exit 1; fi
echo "  the greeter exited, so greetd starts a fresh login screen"
kill "$mock" 2>/dev/null || true
mock=

echo "all virtual-screen checks passed"
exit 0
