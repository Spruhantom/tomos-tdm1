# TomOS Display Manager (TDM)

The neon login screen of **[Tom OS](https://github.com/Spruhantom/tom-os-hyperland1)**.
TDM is a GTK 4 greeter written in Rust for [greetd](https://sr.ht/~kennylevinsen/greetd/).
It runs fullscreen inside the [cage](https://github.com/cage-kiosk/cage) Wayland kiosk
compositor and uses the Tom OS branding: the Neon Eclipse wallpaper, the TOM OS logo,
pink `#ff2d96`, cyan `#00f0ff` and purple `#c74cff`, and JetBrains Mono.

![TDM, neon theme](screenshots/theme-neon.png)

[![ci](https://github.com/Spruhantom/tomos-tdm1/actions/workflows/ci.yml/badge.svg)](https://github.com/Spruhantom/tomos-tdm1/actions/workflows/ci.yml)

## Install (one line)

```sh
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash
```

The installer:

1. Installs greetd, cage and GTK 4 with your package manager.
2. Downloads the prebuilt TDM, checks its SHA-256 and makes sure it runs on your system. If it can't run (another CPU type, or an older system), it builds TDM from source instead.
3. Installs TDM and sets greetd up to use it. It backs up your existing `/etc/greetd/config.toml` and keeps your `/etc/tdm/greeter.conf` if you already have one.
4. Checks that the greeter starts, then asks before switching. It disables enabled competing GDM/GDM3, SDDM, LightDM, LXDM, XDM, LY and emptty services, enables greetd as the default, and records previously enabled managers for rollback. The change takes effect at the next boot; your current session isn't stopped.

Options go after `bash -s --`:

```sh
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash -s -- --yes          # don't ask
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash -s -- --no-enable    # install only
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash -s -- --from-source  # always build
curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash -s -- --uninstall    # remove
```

### Before switching your login screen

The installer requests administrator privileges with `sudo` when needed. It runs a TDM greeter pre-flight check before offering to make TDM the default, and **does not switch automatically unless you confirm**. The switch disables enabled GDM/GDM3, SDDM, LightDM, LXDM, XDM, LY and emptty services, then enables `greetd.service`. It does not terminate your current desktop session; reboot to see TDM.

- Use `--no-enable` to install TDM without changing your current login screen.
- Use `--yes` only when you deliberately want to skip the confirmation prompt and switch automatically.
- If the new login screen does not work, use a text console (`Ctrl+Alt+F2`) and run `curl -fsSL https://raw.githubusercontent.com/Spruhantom/tomos-tdm1/main/install.sh | bash -s -- --uninstall` to restore the previously enabled display manager. The installer records that choice for rollback.

`--uninstall` disables greetd and re-enables every display-manager service that was enabled before the switch (for example GDM, SDDM or ly), restores the files it backed up and removes TDM. Your settings in `/etc/tdm` are kept.

### Supported systems

All of these except Tom OS itself are tested automatically on every change (see [How it's tested](#how-its-tested)):

| System | Package manager | Notes |
|---|---|---|
| Tom OS 26.10 | apt | TDM is already the default; the installer updates it (Tom OS is based on Ubuntu, which is tested) |
| Ubuntu 24.04 or newer | apt | needs the `universe` repository (on by default) |
| Debian 13 "trixie" or newer | apt | |
| Fedora | dnf | |
| Arch Linux | pacman | |
| openSUSE Tumbleweed | zypper | |

You need GTK 4.12 or newer and systemd. The prebuilt binary is for x86_64; on other CPUs (such as ARM64) the installer builds from source. The source build is tested on x86_64 only.

## Features

- **One form**: pick the user, type the password, press Enter. Extra login questions (one-time codes, "change your password") appear inline.
- **User picker** for normal accounts, plus "Other user…". It can be switched to a plain username box. The list comes through NSS, so anything `getent passwd` knows is offered — including directory accounts; a typed name overrides the picker and switches it to "Other user…" by itself. The local accounts are drawn at once and the directory's are added when they answer, so a directory server that has stopped answering cannot hold the screen. The card says **CTRL + ALT + DELETE**, which switches the picker to "Other user…" and puts the cursor in the name field.
- **Remembers** the last user and desktop. Passwords are never stored.
- **Recovers from a broken desktop**: if the desktop you picked does not start, the next login screen says which one failed, preselects a different desktop and points at `Ctrl+Alt+F2`.
- **Keeps the login screen alive**: a small supervisor (`tdm-session`) restarts the greeter if it crashes, switches to a safe mode that ignores your settings after three quick failures, and keeps the last crash in `/var/lib/tdm/greeter.log`. `tdm-greeter --check` validates the setup, and the installer refuses to switch to a login screen that would not work.
- **Sessions**: lists Wayland and X11 desktops from the XDG data directories, with Tom OS first. It sets `XDG_SESSION_TYPE`, `XDG_SESSION_DESKTOP`, `XDG_SESSION_CLASS` and `XDG_CURRENT_DESKTOP`. X11 desktops are started with `startx` inside a private session D-Bus (`dbus-run-session`), so polkit, portals and `systemctl --user` work in them, and hidden if xinit isn't installed.
- **Four themes**: `neon`, `dark`, `light` and `high-contrast`, plus your own CSS on top.
- **Readable on any screen**: `scale = auto` draws the login screen at the monitor's scale factor, so a HiDPI laptop is not stuck with a tiny login screen; a number overrides it.
- **Clear messages**: "Wrong username or password.", a Caps Lock warning, and Escape to cancel.
- **Power buttons** with a confirmation (Suspend, Restart, Shut down), asked of logind with `systemctl` (`loginctl`'s power verbs are gone from systemd 255 on Debian/Ubuntu) and allowed by the bundled polkit rule. The result — including a refusal — is shown next to the buttons. Buttons polkit would refuse are greyed out with the reason, and they are frozen while a sign-in is in progress.
- **Screen care and accessibility**: `blank_after` blacks the screen after a set idle time (for privacy at night, and fewer lit pixels on an OLED panel) — the backlight stays on, so this is not a power saving. `accessibility = true` runs the login screen inside a session bus with GTK's at-spi bridge on and starts Orca if it is installed, so a screen reader can read the login screen from the moment it appears.
- **Your keyboard and your screen**: `keyboard_layout` sets the layout the password is typed in and the desktop then starts with; `output` picks which monitor shows the login screen. `tdm check` reports both.
- **Gives up on a stuck sign-in**: with `stuck_retry = true`, a sign-in that sits in "Starting your desktop…" for 45 seconds is abandoned after a further 10, and a fresh login screen appears instead of a dead end.
- **An escape hatch and a bug report**: `tdm power suspend | hibernate | reboot | poweroff | firmware` does from a script what the buttons do, and `tdm doctor` prints the settings, greetd config, polkit verdicts and the end of both crash logs in one text file.
- **Watches for a hung desktop**: if a sign-in sits in "Starting your desktop…" for 45 seconds, the screen says so and points at `Ctrl+Alt+F2`, instead of waiting silently for ever.
- **Icons everywhere**: the bolt, user, desktop, Caps Lock and power icons come from a tiny bundled font ("TDM Icons", 3 KB, from Font Awesome 4.7 under the [SIL OFL](data/fonts/LICENSE-OFL.txt)), so they show correctly on every distro, with or without a Nerd Font.
- **Safe**: session commands are split into arguments and never run through a shell, greetd messages are size-checked, and the password is cleared straight after each attempt.

## Screenshots

| neon (default) | dark |
|---|---|
| ![neon](screenshots/theme-neon.png) | ![dark](screenshots/theme-dark.png) |

| light | high-contrast |
|---|---|
| ![light](screenshots/theme-light.png) | ![high-contrast](screenshots/theme-high-contrast.png) |

| Customised: own title, 12-hour clock, own wallpaper, no user list or power buttons | Custom CSS on top of the neon theme |
|---|---|
| ![custom](screenshots/custom.png) | ![custom CSS](screenshots/custom-css.png) |

These are real screenshots of `tdm-greeter`, taken on a virtual display with `TDM_WINDOWED=1`.

## Customising

Everything is set in `/etc/tdm/greeter.conf`:

```ini
theme = neon                 # neon | dark | light | high-contrast
title = TOM OS
subtitle = Welcome to Tom OS
brand = TOM OS               # top-left label (empty hides it)
background = /usr/share/backgrounds/tomos/wallpaper-eclipse.png
logo = /usr/share/tdm/logo.png
# css = /etc/tdm/style.css   # your own GTK CSS, loaded on top of the theme
default_session = Tom OS (Hyprland)
# default_user = tom
remember = true
show_users = true
show_power = true
scale = auto                 # follow the monitor (HiDPI); or a number, e.g. 1.5
# blank_after = 600          # black the screen after 10 idle minutes (0 = never)
# accessibility = true       # at-spi bridge on, and Orca if it is installed
# keyboard_layout = us       # layout the password and the desktop are typed in
# output = HDMI-A-1          # which screen shows the login screen
# stuck_retry = true         # return to the login screen when a sign-in is stuck
clock_format = %H:%M
date_format = %A %e %B
```

**[The customising guide](docs/CUSTOMISING.md)** covers every setting, the themes, your own wallpaper and logo, clock formats, custom CSS (with a list of the parts you can style), and how to preview changes in a window before you log out.

**[Two-factor sign-in](docs/TWO-FACTOR.md)** adds a code from an authenticator app after the password: PAM asks for it, the login screen shows a code field, and `tdm 2fa` enrolls and checks each account.

**[IPA / LDAP clients](docs/DIRECTORY-ACCOUNTS.md)** covers domain accounts: listing them in the picker (SSSD enumeration is off by default), the `pam_sss` line greetd's PAM stack needs, `pam_mkhomedir` for first-login home directories, and the `tdm check` lines that say whether a domain is configured, whether greetd's stack reaches `pam_sss`, and whether a first sign-in gets a home.

## Command line

```sh
tdm list-sessions     # desktops the greeter will offer
tdm list-users        # accounts in the user picker, domain ones marked
tdm config            # settings exactly as TDM reads them
tdm check             # sessions, greetd setup, theme, keyboard, output, domain, pam_sss, reader
tdm doctor            # settings, config, verdicts and both crash logs in one file
tdm power suspend     # also: hibernate, reboot, poweroff, firmware (through polkit)
tdm migrate           # point greetd at the crash supervisor (needs sudo)
tdm 2fa enable        # ask for an authenticator-app code at sign-in (see docs)
tdm-greeter --print-css           # the CSS of the current theme
tdm-greeter --check               # would this setup give you a working login screen?
TDM_TIMINGS=1 tdm-greeter         # stamp each step of the login path, in milliseconds
TDM_WINDOWED=1 tdm-greeter        # preview in a window
TDM_SAFE_MODE=1 tdm-greeter       # preview without reading /etc/tdm/greeter.conf
sudo tomos-dm tdm | ly | status   # Tom OS: switch login screen
sudo tomos-dm previous            # Tom OS: back to the login screen you had before
```

## How it fits together

```
systemd ─► greetd.service (display-manager.service, VT 7)
             └─► /usr/bin/tdm-session          (greeter user: _greetd or greeter)
                    └─► cage -s -m last -- tdm-greeter   (restarted if it crashes)
                           └─ greetd IPC ($GREETD_SOCK) ─► PAM ─► your desktop session
```

| Path | Purpose |
|---|---|
| `/usr/bin/tdm-greeter` | the greeter |
| `/usr/bin/tdm-session` | keeps the greeter alive and falls back to safe mode |
| `/usr/bin/tdm` | the command-line helper |
| `/var/lib/tdm/greeter.log` | how the greeter last exited (moved to `.previous` once it passes 64 KB) |
| `/usr/bin/tomos-dm` | Tom OS: switch between TDM and ly |
| `/etc/greetd/config.toml` | runs `cage … tdm-greeter` on VT 7 |
| `/etc/tdm/greeter.conf` | your settings |
| `/usr/lib/tmpfiles.d/tdm.conf` | creates `/var/lib/tdm` for the remembered user |
| `/etc/polkit-1/rules.d/50-tdm-greeter.rules` | lets the login screen suspend, restart and shut down |
| `/usr/share/tdm/logo.png` | Tom OS logo |
| `/usr/share/fonts/tdm/TDMIcons.otf` | the login screen's icons |

## Build it yourself

```sh
sudo apt install cargo rustc pkg-config libgtk-4-dev   # Rust 1.83+, GTK 4.12+
cargo test --release
cargo build --release
```

Then run `TDM_SOURCE_DIR=$PWD bash install.sh --from-source` to install your build with the same setup steps.

`examples/greetd_probe.rs` runs the exact login conversation the greeter uses against a real greetd. It was used to check Tom OS end to end: the right password starts the session as the user with `XDG_SESSION_TYPE=wayland`, and a wrong password starts nothing.

## How it's tested

Every push runs [GitHub Actions](.github/workflows/ci.yml):

- **Build and unit tests** on Ubuntu 24.04: 124 tests covering settings, users, remembered state, session parsing, full greetd conversations against a mock socket, the theme CSS, the `--check` pre-flight (including the greeter's own write access to its state directory), safe mode, the power commands, the polkit verdict mapping, the greetd-config migration and the translation catalogue. Then the greeter is started on a virtual screen with a custom theme and CSS, and must still be running 8 seconds later; `--check` must accept a working setup and reject a missing stylesheet or a state directory the greeter cannot write; and the crash supervisor must restart a failing greeter, switch it to safe mode, and stand down instead of starting another greeter once greetd has accepted a sign-in.
- **The screen's behaviour on a virtual screen** (`scripts/ui-test.sh`): with `blank_after = 5` a screenshot of the virtual screen must go black and come back after a key press; when a sign-in's desktop never starts, the “taking unusually long” notice must appear after 45 seconds; with a polkit rule that denies logind, all three power buttons must be insensitive and carry the polkit action in their tooltip; with one that allows it, they must be enabled, freeze the moment a sign-in starts and come back once that sign-in fails. A refused sign-in must also show its reason on the screen, because a greyed-out button cannot show a tooltip. With `stuck_retry = true` the stuck sign-in must end with the greeter exiting, so greetd can start a fresh login screen. The label text and each button's state come from `TDM_TRACE_UI=1`, so the wording, the tooltips and the timing are checked rather than approximated. Ctrl+Alt+Delete must move the keyboard to the name field, checked by typing a name and reading it back.
- **The supervisor's own fallbacks**: `tdm-session` must pass `keyboard_layout` through as `XKB_DEFAULT_LAYOUT`/`XKB_DEFAULT_VARIANT`, pass `output` to cage as `-m`, start Orca inside the greeter's session bus when accessibility is on, and try `xinit` after cage has failed too many times — all with fake `cage`, `xinit` and `orca` binaries.
- **The NSS path** (`scripts/nss-test.sh`): a stub `getent` on `PATH` stands in for a directory, and `tdm list-users` must mark the account it alone knows while leaving local ones unmarked; `tdm check` must count that account with its origin, still report the domain line and say which homes it could not read; `tdm 2fa status`/`enable` must point at the server instead of the local file; and a `getent` that never answers must be reported as a timeout, with the local file used instead, rather than hanging.
- **External command contract** (`scripts/check-commands.sh --strict`): the `systemctl` verbs, `pkcheck`, `loginctl`, `cage` and `startx` the greeter relies on must exist in the image, so a change like loginctl losing its power verbs fails CI instead of a user's power button.
- **Upgrade**: the previous release is installed, then this build on top; the greetd command must move to `tdm-session`, the settings must survive, `tdm check` must report the supervisor and `tdm migrate` must be idempotent. A hand-edited `config.toml` must survive `--keep-greetd-config` intact, with a copy of the old one next to it.
- **The one-line installer** on clean Ubuntu 24.04, Debian 13, Fedora, Arch and openSUSE Tumbleweed systems. Each one installs, checks every file, the greetd user and that every icon is found in TDM Icons, reinstalls (your settings must survive) and uninstalls.
- **The build-from-source path** on Ubuntu 24.04. Its own Rust is too old, so this also tests the automatic Rust download.

Tagging `v*` builds the release download used by the installer ([release.yml](.github/workflows/release.yml)).

## If the login screen doesn't start

TDM already keeps its own screen alive: if the greeter crashes it is restarted, and after three quick failures it starts in **safe mode** with `/etc/tdm/greeter.conf` ignored (the screen says so). The last crash is in `/var/lib/tdm/greeter.log`.

If the screen is still unusable, press `Ctrl+Alt+F2`, log in on the text console and run:

```sh
sudo tomos-dm previous          # back to the login screen you had before TDM
tdm check                       # what TDM sees
sudo tdm-greeter --check        # validate the settings, CSS and sessions
journalctl -b -u greetd         # what greetd saw
```

To remove TDM completely instead, run the uninstaller (`… | bash -s -- --uninstall`), or on Tom OS `sudo tomos-dm ly`. Then reboot.

## Related

- [Tom OS](https://github.com/Spruhantom/tom-os-hyperland1): the distribution
- [Tomos-display-manager](https://github.com/Spruhantom/Tomos-display-manager): the original TDM 0.0.6 that this 0.1.0 rewrite is based on
- [Tom OS Installer TUI](https://github.com/Spruhantom/tomos-installer-tui): make a Tom OS USB stick from any computer

## License

MIT, see [LICENSE](LICENSE).

Created with [Perplexity](https://www.perplexity.ai/computer/tasks/ebea3e92-c3a5-4626-a883-38c9c330069a)
