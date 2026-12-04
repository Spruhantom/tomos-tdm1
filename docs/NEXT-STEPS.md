# Next steps for the login path

Written 2026-12-04, against `main` at `abc51ac` (PRs #29–#32 merged: handover
marker, login-path timings, the Ctrl+Alt+Delete shortcut and the honest
supervisor exit log). Nothing below has been started.

The list is ranked for one goal: a login screen exists so that people can get
in, so anything that can strand somebody at the screen, or hide why they cannot
get in, comes before comfort and before structure. Each item says what it is,
why it is worth doing, and roughly what it costs.

## 1. Put the merged build on the machine and sign in on the real seat

The installed `/usr/bin/tdm-greeter` and `/usr/bin/tdm-session` predate #31 and
#32, so the shortcut hint and the `standing down:` journal line exist only in
CI and in fake-supervisor runs. #31's key handling has been exercised only on
CI's virtual screen, and whether Ctrl+Alt+Delete actually reaches the app under
a real cage seat has never been observed. A login screen is the one component
whose bugs mean "you cannot use the computer", and it is currently running older
code than `main`.

Build: `abc51ac`, `dist/tdm-x86_64-linux.tar.gz`, SHA-256
`ba09098c399476aea3a8013f162034b1a3d2ddc2b20c3c92fd0418fec69f9900`.

Verify: log out to the greeter, press Ctrl+Alt+Delete, type a name, then read
`journalctl -b -u greetd` after one marker-path and one TERM-path sign-in. The
elevation prompt has timed out three times, so this needs the machine owner's
approval or their own shell.

## 2. Make `tdm-greeter --check` prove the greeter can write its own state — done

A marker write that fails looks like a crash, and a state write that fails
silently loses the remembered user — the failure class behind #29/#32, and the
same one a root-owned `/var/lib/tdm` from an older release, a read-only `/var`,
unapplied tmpfiles or an LSM denial produces.

`--check` now resolves the account greetd starts the greeter as (the `user` line
in `/etc/greetd/config.toml`, then `_greetd`/`greeter`/`greetd`) and proves the
write. As root — which is how the installer runs it — it does the probe through
`runuser`, because root can write anywhere and would pass the very setup this is
meant to catch; when the calling user *is* the greeter it probes directly; and
when it can act as neither (a plain user running `--check`) it judges ownership
and mode instead, saying so. An explicit `TDM_STATE` makes the calling account
the expected writer, since that is a local run rather than the system's greeter.
A missing directory, or one the greeter cannot write, is a FAIL before the
machine depends on it; an unresolvable greeter account is only a warning.

## 3. Shellcheck the supervisor, not just the installer — done

`data/tdm-session` is the one script whose syntax error takes the entire login
path down: greetd restarts it into a loop, with no login screen and no message.
CI now runs `sh -n data/tdm-session` and `shellcheck data/tdm-session` beside the
installer. Shellcheck's single finding was SC2016 on the kiosk script that is
deliberately single-quoted for the inner `sh`, so that line carries a scoped
disable in the style the file already used.

## 4. Stop collapsing every auth failure into "Wrong username or password."

`friendly_auth_error` replaces any description mentioning "auth" or "password"
with that one sentence. A faillock lockout, an expired password and an unreachable
directory (`pam_sss` timing out) all look like a typo, so people retype a correct
password until they reach for a TTY. Map the specific cases through and keep the
generic wording only for a genuine credential mismatch — still generic for a
non-existent user, so the screen does not become an account oracle. Log the raw
PAM description for `tdm doctor`.

## 5. Make the status line announce itself to Orca

`accessibility = true` starts a session bus and Orca, but every message that
matters — wrong password, Caps Lock, the one-time-code prompt, safe mode,
"taking unusually long" — is a plain label that changes text with no accessible
announcement. A blind user reaches an unread form and hears nothing when the
sign-in fails. An alert role / live-region update on the status label (and the
focus move to the code field, which already happens) is a small change that makes
the existing setting actually deliver. Nobody has raised it, and it is the
highest inclusion gain per line of code here.

## 6. Recover from a hung greeter, not only a crashed one

The supervisor handles crashes and slow exits; the greeter handles a stuck
session. But if cage or GTK freezes (a GPU reset, a deadlock), nothing happens:
no exit, no restart, no message, and recovery needs a second machine. A heartbeat
the greeter stamps from the GLib loop, with the supervisor restarting after a
conservative gap (say three missed beats over two minutes, never while a sign-in
is in flight), converts "machine unusable" into "the login screen blinks and
comes back". Needs tuning to avoid false positives, hence ranked below the cheap
items.

## 7. Remember the desktop per user

State holds one `last_user`/`last_session` pair, so on a shared machine the
second person gets the first person's desktop preselected — and, worse, the first
person's failed-desktop notice. A small user-to-session map (still no credentials,
same line-based file, readable by the current parser) fixes both. Shared machines
are precisely where a graphical login screen earns its keep.

## 8. Show the keyboard layout, and let it be changed without root

`keyboard_layout` is a config file only. Someone whose password needs another
layout gets "Wrong username or password." for ever, with no clue and no way to
switch from the screen. Minimum viable: display the layout GDK reports for the
seat keyboard (falling back to the configured value if cage does not report one)
beside the Caps Lock line. Stretch: a small menu that restarts the kiosk with the
chosen layout. Medium effort, common multilingual failure.

## 9. Put the desktop's failure into `tdm doctor`

The greeter log says why the greeter exited; it says nothing about why Hyprland
or gnome-shell died two seconds later, which is the actual question when "your
desktop did not start" appears. Add a bounded `journalctl -b` slice for greetd
and the failed session to the doctor bundle, with an explicit "not readable for
this user, run with sudo" line when permissions block it. Turns a support thread
into one file.

## 10. Ship a package instead of a manifest of copied files

Upgrades, ownership, removal and backups are all hand-rolled in `install.sh`, and
the last two bugs were both filesystem-ownership shaped. A `.deb` (Tom OS is
Ubuntu-based) with postinst, tmpfiles, polkit rule and correct ownership would
make upgrades boring and let the distro pin a version; `install.sh` becomes a thin
front-end. High effort, so low in this ranking, but it is the structural fix
behind items 2 and 3.

## 11. Make a touch-only machine able to sign in at all

Cage has no on-screen keyboard and GTK 4 core has none, so a tablet or touch
kiosk running Tom OS cannot enter a password without a physical keyboard. A
`touch_keyboard = auto` that starts `wvkbd` (layer-shell, which cage supports)
when a touchscreen is present would close a hard "cannot use the device".
Unverified by nature, and a big enough change to want its own design pass.

## Deliberately not proposed

- **Fingerprint sign-in**: greetd's PAM conversation only starts after submit, so
  it needs a pre-auth flow plus hardware-specific PAM work.
- **Autologin, a root-login toggle, phone/QR sign-in**: policy decisions rather
  than login-path improvements, or too large to justify before items 1–5.

## What the ranking optimises for

Not stranding someone at the login screen first (1–3), then telling people why
they cannot get in (4–5), then reliability and shared-machine ergonomics (6–8),
then supportability and structure (9–10), with 11 as the one genuinely new
capability.
