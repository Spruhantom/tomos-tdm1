# IPA / LDAP clients

TDM only starts the sign-in; PAM decides who gets in. Directory accounts —
FreeIPA, Active Directory, a plain LDAP or Kerberos realm — therefore work once
two things are in place: the account can be looked up through NSS, and greetd's
PAM stack asks the directory's module.

## Where the account list comes from

The user picker is built from `getent passwd`, which goes through
`/etc/nsswitch.conf`: the local files plus whatever follows them (`sss`,
`winbind`, `ldap`). `tdm list-users` prints exactly what the login screen will
offer.

`tdm check` says whether a domain is configured at all:

```
$ tdm check
…
NSS/SSSD domain:           example.test (enumerate off: type the name)
```

Without a configuration file the line reads `none (local accounts only)`. SSSD
keeps that file `0600 root:root` (`ipa-client-install` does), so a plain
`tdm check` cannot read it and says so instead of pretending no domain exists:

```
NSS/SSSD domain:           configured, not readable by this user (run 'sudo tdm check')
```

`sudo tdm check` then prints the domain names and whether they enumerate. If
`getent` cannot run, TDM reads `/etc/passwd` directly, so a broken NSS setup
still leaves the local accounts usable.

### Domain accounts in the picker

SSSD does not list the accounts of a domain unless the domain is told to:

```ini
# /etc/sssd/sssd.conf
[domain/example.test]
enumerate = true
```

then `sudo systemctl restart sssd`. The picker (and `getent passwd alice`)
shows the domain's accounts afterwards.

Enumeration is off by default because listing a large directory makes every
login screen wait for it. Leaving it off costs nothing in day-to-day use: type
the name instead. A typed name overrides the picker — the username field sits
under the account list, and typing there switches the picker to **Other user…**
as soon as the first character arrives, so the list never shows an account the
screen is not about to use. Picking an account from the list clears the typed
name again. With `show_users = false` there is only the username field.

A typed name goes to greetd unchanged, so `alice`, `alice@example.test` and
`EXAMPLE\alice` are all accepted (letters, digits, `.`, `-`, `_`, `@` and `$`,
up to 64 characters).

## greetd's PAM stack needs `pam_sss`

greetd authenticates through its own PAM service, `/etc/pam.d/greetd` — not
through `login`. `ipa-client-install` (and `realm join` / `authselect` /
`pam-auth-update` on other distributions) puts `pam_sss.so` into the system
files (`common-auth`, `common-account`, `common-session` on Debian and Ubuntu;
`system-auth` and `password-auth` on Fedora and RHEL), and greetd inherits it
when its file includes those. Check what greetd actually reaches:

```sh
grep pam_sss /etc/pam.d/greetd /etc/pam.d/common-* /etc/pam.d/system-auth
```

If nothing turns up, add the same lines `ipa-client-install` writes into the
system files, to `/etc/pam.d/greetd` instead:

```
# /etc/pam.d/greetd, Debian and Ubuntu
@include common-auth
auth      sufficient  pam_sss.so use_first_pass
@include common-account
account   [default=bad success=ok user_unknown=ignore] pam_sss.so
@include common-session
session   optional    pam_sss.so
```

On Fedora and RHEL the same three lines go after `auth substack password-auth`,
`account required password-auth` and the session include.

Restarting greetd is not needed for PAM changes; the next sign-in reads the
file.

## First login: `pam_mkhomedir`

A directory account usually has no home directory on the client yet, and
without one a desktop session fails in confusing ways. Let the session stack
create it:

```sh
# Debian and Ubuntu
sudo pam-auth-update --enable mkhomedir

# Fedora, RHEL and IPA clients
sudo systemctl enable --now oddjobd     # oddjob-mkhomedir, set up by ipa-client-install
```

Both end up as `pam_mkhomedir.so` or `pam_oddjob_mkhomedir.so` in the session
stack greetd includes. To do it only for the login screen, put this in
`/etc/pam.d/greetd` before the session include:

```
session   optional    pam_mkhomedir.so skel=/etc/skel umask=0077
```

Use the `skel` and `umask` your other login services use (Debian's default
`umask` is `0077`; many sites use `0022`).

## The second factor

`tdm 2fa enable` writes a secret into the account's own home directory, so it
is for local accounts. Given a directory account it says so and stops, naming
where the token belongs instead of failing on a home directory that is not on
this machine:

```
$ tdm 2fa enable alice
'alice' is a directory account (SSSD/LDAP), not a local one, ...
```

Directory accounts get their second factor from the server — an IPA OTP token,
for example, which `pam_sss` asks for during the sign-in. `tdm 2fa status
alice` says exactly that instead of reporting no local secret:

```
$ tdm 2fa status alice
Second factor for alice:    on the directory server (not a local account)
Enroll it there, e.g. 'ipa otptoken-add --owner=alice --type=totp --qrcode';
pam_sss asks for the code at sign-in. See docs/DIRECTORY-ACCOUNTS.md.
``` The login screen shows a field for whatever PAM asks, so that prompt
works the same way; `tdm 2fa status` reports the code prompt only for
`pam_google_authenticator`. See [Two-factor sign-in](TWO-FACTOR.md) for the
local case.

`tdm check` counts enrolled accounts through the same NSS lookup as the picker,
so a directory account whose home holds the secret is listed there too. When a
domain is configured and no local account is enrolled, its line says so instead
of claiming nothing is enrolled:

```
Second factor:             none local; directory accounts use their server token
```

## When a domain account cannot sign in

```sh
getent passwd alice            # must print the account, not nothing
tdm list-users                 # what the picker will offer
tdm check                      # the NSS/SSSD domain line
sssctl domain-status example.test   # is SSSD talking to the server?
journalctl -u sssd -b          # what the domain said
```

`getent` printing nothing means the problem is below TDM: nsswitch, SSSD or the
network. If `getent` knows the account but the sign-in is refused, the missing
piece is almost always `pam_sss` in greetd's stack (or a wrong password typed
for the Kerberos principal) — `journalctl -b -u greetd` and `/var/log/auth.log`
say which.
