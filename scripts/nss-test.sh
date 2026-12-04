#!/bin/bash
# Prove the NSS path: what TDM does with accounts only the directory knows.
#
# The unit tests hand the code text that looks like `getent passwd`; this puts a
# stub `getent` on PATH instead, so the real lookup runs — including the
# fallback when it fails and the deadline that keeps a dead domain from holding
# the login screen. A machine without a domain can be tested this way, and
# nothing outside a temporary directory is touched:
#
#   TDM_CLI=./target/release/tdm scripts/nss-test.sh
set -u

die() {
  echo "nss-test: $*" >&2
  exit 1
}

tdm=${TDM_CLI:-$(pwd)/target/release/tdm}
[ -x "$tdm" ] || die "$tdm is not executable; build it first or set TDM_CLI"

work=$(mktemp -d)
fail=0
cleanup() {
  rm -rf "$work"
}
trap cleanup EXIT

check() { # $1 = what, $2 = expected, $3 = actual
  if [ "$2" = "$3" ]; then
    echo "  ok: $1"
  else
    echo "  FAIL: $1 (expected $2, got $3)" >&2
    fail=1
  fi
}
contains() { # $1 = what, $2 = needle, $3 = haystack
  case "$3" in
    *"$2"*) echo "  ok: $1" ;;
    *)
      echo "  FAIL: $1 (no '$2' in: $3)" >&2
      fail=1
      ;;
  esac
}

mkdir -p "$work/bin" "$work/alice"
home=$work/alice
# What `getent passwd` prints on an IPA client: the local file, then an account
# with a directory-sized uid whose home is on this disk.
cat > "$work/bin/getent" <<EOF
#!/bin/sh
cat /etc/passwd
printf 'alice:x:1234567890:1234567890:Alice Example:$home:/bin/sh\n'
EOF
chmod +x "$work/bin/getent"
nss() {
  PATH="$work/bin:$PATH" "$tdm" "$@"
}

echo "the picker says where each account comes from"
plain=$("$tdm" list-users) || die "tdm list-users failed"
check "without a directory nothing is marked" 0 "$(printf '%s\n' "$plain" | grep -c '(directory)')"
listing=$(nss list-users) || die "tdm list-users failed with the stub getent"
contains "the directory's account is offered" "Alice Example (directory)" "$listing"
check "and no local account is marked" 0 \
  "$(printf '%s\n' "$listing" | grep -v 'alice' | grep -c '(directory)')"

echo "the second factor counts accounts by origin"
printf 'ABCD2345\n" RATE_LIMIT 3 30\n' > "$home/.google_authenticator"
report=$(nss check) || die "tdm check failed"
contains "the enrolled account is named with its origin" \
  "1 account(s): alice (directory)" "$report"
contains "the domain line is still reported" "Account domain:" "$report"
if [ "$(id -u)" != 0 ]; then
  # Other homes are 0700, so a plain run must say it could not look rather
  # than report a firm zero.
  contains "homes it cannot read are reported" "not readable by this user" "$report"
fi

echo "tdm 2fa knows it cannot enroll a directory account"
rm -f "$home/.google_authenticator"
status=$(nss 2fa status alice) || die "tdm 2fa status alice failed"
contains "status points at the server" "on the directory server (not a local account)" "$status"
contains "with the command that makes the token" "ipa otptoken-add --owner=alice" "$status"
if nss 2fa enable alice > "$work/enable.out" 2>&1; then
  echo "  FAIL: 2fa enable accepted a directory account" >&2
  fail=1
else
  contains "enable refuses it" "is a directory account" "$(cat "$work/enable.out")"
fi
check "and wrote no secret into the home" no "$(test -e "$home/.google_authenticator" && echo yes || echo no)"

echo "a lookup that never answers does not hang TDM"
printf '#!/bin/sh\nsleep 30\n' > "$work/bin/getent"
chmod +x "$work/bin/getent"
start=$(date +%s)
report=$(nss check) || die "tdm check failed with a hanging getent"
listing=$(nss list-users) || die "tdm list-users failed with a hanging getent"
contains "the timeout is reported" "the account lookup timed out" "$report"
check "the local file is used instead" 0 "$(printf '%s\n' "$listing" | grep -c 'alice')"
# Three seconds per lookup, so two of them stay well inside this; without a
# deadline the sleeping stub would take a minute.
elapsed=$(( $(date +%s) - start ))
check "and it gave up quickly (${elapsed}s)" yes "$([ "$elapsed" -lt 15 ] && echo yes || echo no)"

if [ "$fail" = 0 ]; then
  echo "the NSS path holds: origin is marked, counted and respected by tdm 2fa"
fi
exit "$fail"
