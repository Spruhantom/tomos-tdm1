#!/bin/bash
# Prove the second factor really is checked, with the real PAM module.
#
# The unit tests can only check the shape of the file `tdm 2fa enable` writes:
# whether pam_google_authenticator accepts codes derived from it — and refuses
# stale, wrong and reused ones — is decided by the module. So: make a throwaway
# account, enroll it with `tdm 2fa enable`, and ask pamtester to sign in.
#
# Root only: PAM reads /etc/shadow and the service file lives in /etc/pam.d.
# Needs pamtester, python3 and libpam-google-authenticator (CI installs them):
#
#   TDM_CLI=./target/release/tdm sudo -E scripts/pam-test.sh
set -u

die() {
  echo "pam-test: $*" >&2
  exit 1
}

[ "$(id -u)" = 0 ] || die "this must run as root: it writes /etc/pam.d and creates an account"
user=tdmci
password=pamtest-password
tdm=${TDM_CLI:-$(pwd)/target/release/tdm}

[ -x "$tdm" ] || die "$tdm is not executable; build it first or set TDM_CLI"
command -v pamtester >/dev/null || die "pamtester is not installed (apt install pamtester)"
command -v python3 >/dev/null || die "python3 is not installed"

# Ask TDM where the module is rather than guessing the directory.
module=$("$tdm" 2fa status | sed -n 's/^PAM module: *//p')
case "$module" in
  /*) [ -f "$module" ] || die "tdm reported $module, which does not exist" ;;
  *) die "pam_google_authenticator.so is not installed (apt install libpam-google-authenticator)" ;;
esac

out=$(mktemp)
totp=$(mktemp)
fail=0

cleanup() {
  userdel -r "$user" >/dev/null 2>&1
  rm -f /etc/pam.d/tdm-ci-nullok /etc/pam.d/tdm-ci-strict "$out" "$totp"
}
trap cleanup EXIT

# An independent TOTP implementation: the point is to check the module against
# codes TDM did not produce.
cat > "$totp" <<'PY'
import base64, hashlib, hmac, struct, sys, time

secret = sys.argv[1].strip()
offset = int(sys.argv[2]) if len(sys.argv) > 2 else 0
key = base64.b32decode(secret + "=" * ((8 - len(secret) % 8) % 8))
counter = int(time.time()) // 30 + offset
digest = hmac.new(key, struct.pack(">Q", counter), hashlib.sha1).digest()
o = digest[-1] & 0x0F
value = (struct.unpack(">I", digest[o:o + 4])[0] & 0x7FFFFFFF) % 1000000
print(f"{value:06d}")
PY

useradd -m -s /bin/bash "$user" 2>/dev/null || die "cannot create $user"
printf '%s:%s\n' "$user" "$password" | chpasswd || die "cannot set the password for $user"

# The stack the documentation tells people to write: the password first, then
# the code, with 'nullok' so accounts without a secret keep signing in.
for service in nullok strict; do
  module_line="auth required $module"
  [ "$service" = nullok ] && module_line="$module_line nullok"
  printf 'auth required pam_unix.so\n%s\naccount required pam_permit.so\n' "$module_line" \
    > "/etc/pam.d/tdm-ci-$service" || die "cannot write /etc/pam.d/tdm-ci-$service"
done

secret_file=/home/$user/.google_authenticator

enroll() {
  rm -f "$secret_file"
  "$tdm" 2fa enable "$user" >/dev/null || die "tdm 2fa enable failed"
}
code() {
  python3 "$totp" "$(head -1 "$secret_file")" "${1:-0}"
}
# Sign in through PAM; say only whether it was accepted.
attempt() { # $1 = service, $2 = code
  if printf '%s\n%s\n' "$password" "$2" | pamtester "$1" "$user" authenticate > "$out" 2>&1; then
    echo accept
  else
    echo reject
  fi
}
asked_for_code() {
  if grep -q 'Verification code' "$out"; then echo yes; else echo no; fi
}
check() { # $1 = what, $2 = expected, $3 = actual
  if [ "$2" = "$3" ]; then
    echo "  ok: $1"
  else
    echo "  FAIL: $1 (expected $2, got $3)" >&2
    fail=1
  fi
}

echo "second factor through $module"

# A fresh secret each time: the module records attempts and used codes in the
# file, and its rate limit would otherwise decide the later cases.
enroll
check "the current code signs in" accept "$(attempt tdm-ci-nullok "$(code 0)")"

enroll
check "one step of clock drift signs in" accept "$(attempt tdm-ci-nullok "$(code 1)")"

enroll
check "a code two steps away is refused" reject "$(attempt tdm-ci-nullok "$(code 2)")"

enroll
check "a code five steps away is refused" reject "$(attempt tdm-ci-nullok "$(code 5)")"

enroll
used=$(code 0)
first=$(attempt tdm-ci-nullok "$used")
check "the first use of a code signs in" accept "$first"
# DISALLOW_REUSE: a code that worked a moment ago must not work again.
check "a used code is refused" reject "$(attempt tdm-ci-nullok "$used")"

rm -f "$secret_file"
check "an account with no secret still signs in (nullok)" accept "$(attempt tdm-ci-nullok 123456)"
check "... without being asked for a code" no "$(asked_for_code)"

rm -f "$secret_file"
check "no secret without nullok is refused" reject "$(attempt tdm-ci-strict 123456)"

if [ "$fail" = 0 ]; then
  echo "the second factor is checked: the right code in, stale, wrong and reused codes out"
fi
exit "$fail"
