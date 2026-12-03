# Two-factor sign-in with an authenticator app

TDM can ask for a six-digit code from an authenticator app (Google
Authenticator, Aegis, 1Password, Bitwarden, …) after the password.

The code is checked by PAM, not by TDM itself: greetd authenticates through
the `greetd` PAM service, and the `pam_google_authenticator` module turns the
second factor into one more PAM prompt. The login screen already answers extra
prompts, so it shows a code field as soon as PAM asks for one — there is
nothing to configure in `/etc/tdm/greeter.conf`.

`tdm 2fa` only manages local accounts: it writes the secret into the account's
home directory. Directory accounts (IPA, LDAP, Kerberos) are enrolled on the
server with an OTP token instead — see
[Directory accounts](DIRECTORY-ACCOUNTS.md).

## 1. Install the PAM module

It is not part of a default install; TDM only drives it.

```
# Debian / Ubuntu
sudo apt install libpam-google-authenticator

# Fedora / RHEL
sudo dnf install google-authenticator
```

On other distributions install whichever package ships
`pam_google_authenticator.so`. `tdm 2fa status` says whether it found it.

## 2. Enroll your account

```
tdm 2fa enable
```

This writes `~/.google_authenticator` (mode 0600) with a fresh 160-bit secret
and prints:

- an `otpauth://` line to import into the app, and
- the base32 key, for apps that only accept manual entry.

Run it as yourself; with `sudo tdm 2fa enable alice` it enrolls `alice` and
gives her the file instead of root.

Each account is enrolled separately. An account without a secret keeps signing
in with its password alone, which is what `nullok` below means.

## 3. Make PAM ask for the code

Add one line to `/etc/pam.d/greetd`:

```
auth required pam_google_authenticator.so nullok
```

It must come **after** the line that asks for the password, so the password is
asked first. On Debian and Ubuntu that line is `@include common-auth`:

```
# /etc/pam.d/greetd
@include common-auth
auth required pam_google_authenticator.so nullok
@include common-account
@include common-password
@include common-session
```

On Fedora and RHEL the same line goes after `auth substack password-auth`;
on Arch, after `auth include system-auth`.

TDM answers a prompt that looks like a code (`Verification code:`, `OTP:`, …)
from the code field on the login screen; the password typed there is never
used as the code. If the module sits *above* the password prompt, the prompts
swap order and the login is refused — `tdm 2fa status` reports that case.

PAM reads the file on every sign-in, so no restart is needed; the next login
shows the code field.

## 4. Check it

```
tdm 2fa status        # enrolled? module installed? will the screen ask?
tdm 2fa status alice  # the same for another account
```

Then sign out and back in: the password is accepted, the card asks for the
code, and a wrong code returns to the password field.

## Turning it off

```
tdm 2fa disable        # removes ~/.google_authenticator for your account
```

Deleting the secret is enough to stop being asked; remove the PAM line only if
you want to stop asking everyone.

## If the phone is lost

Sign in on a text console (Ctrl+Alt+F3), then:

```
tdm 2fa disable
```

Console and SSH logins are governed by their own PAM services, so they are
unaffected unless you add the module there too — that is also the way back in
when a code cannot be produced.

## What the module enforces

The file TDM writes uses the module's defaults plus two protections:

- `DISALLOW_REUSE` — a code cannot be used twice;
- `RATE_LIMIT 3 30` — at most three attempts per 30 seconds, which makes
  guessing a six-digit code impractical. Past that the module stops asking
  for a code altogether until the window clears, so a burst of attempts ends
  in a plain authentication failure;
- `WINDOW_SIZE 3` — the module counts steps, not seconds: three means the code
  for the current step plus one either side, i.e. 90 seconds of clock drift.
  (`google-authenticator` writes `WINDOW_SIZE 17` for its own five-second
  ticks; the PAM module would read that as four minutes either side.)

The secret is a bearer credential: whoever reads `~/.google_authenticator` can
generate codes. Keep it 0600 and owned by the account (TDM does both).
