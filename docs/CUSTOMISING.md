# Customising TDM

Everything about the Tom OS login screen is set in one plain text file:

```
/etc/tdm/greeter.conf
```

Edit it as root (for example `sudo nano /etc/tdm/greeter.conf`). Changes show up
the next time the login screen starts. Either log out, or restart it from a text
console (`Ctrl+Alt+F2`) with:

```sh
sudo systemctl restart greetd
```

> Restarting greetd ends every graphical session that is logged in. Save your
> work first.

You can preview changes in a window on your own desktop without logging out (see
[Preview before you log out](#preview-before-you-log-out)).

## All the settings

| Setting | Default | What it does |
|---|---|---|
| `theme` | `neon` | Colour theme: `neon`, `dark`, `light` or `high-contrast` |
| `title` | `TOM OS` | Big title on the sign-in card |
| `subtitle` | `Welcome to Tom OS` | Line under the title. Leave it empty to hide it |
| `brand` | `TOM OS` | Text in the top-left corner, after the bolt icon. Leave it empty to hide it |
| `background` | Tom OS Neon Eclipse wallpaper | Full path to the background picture (PNG, JPEG, SVG or WebP) |
| `logo` | `/usr/share/tdm/logo.png` | Full path to the logo above the title |
| `css` | not set | Full path to your own GTK CSS file, loaded on top of the theme ([see below](#your-own-colours-and-styles-css)) |
| `default_session` | first Tom OS session | Desktop picked the first time, by its menu name, e.g. `Tom OS (Hyprland)` |
| `default_user` | not set | Account picked the first time, e.g. `tom` |
| `remember` | `true` | Remember the last user and desktop (kept in `/var/lib/tdm/state`, never passwords) |
| `show_users` | `true` | `true`: choose from a list of accounts, or type a name (which overrides the list). `false`: type the username instead |
| `show_power` | `true` | Show the Suspend / Restart / Shut down buttons |
| `blank_after` | `0` | Black the screen after this many idle seconds (any key or mouse movement wakes it). `0` keeps it lit |
| `accessibility` | `false` | Run the login screen inside a session bus with GTK's at-spi bridge enabled, and start Orca if it is installed |
| `keyboard_layout` | not set | XKB layout the password is typed in *and* the one the desktop starts with, e.g. `us`, `de`, `fr:azerty` |
| `output` | not set | Which screen shows the login screen: a connector name like `HDMI-A-1`, or `last`/`first` (cage's default is `last`) |
| `stuck_retry` | `false` | After a sign-in has been stuck for 45s, wait 10s more and return to a fresh login screen instead of leaving a dead end |
| `clock_format` | `%H:%M` | Clock format ([codes below](#clock-and-date-formats)) |
| `date_format` | `%A %e %B` | Date format |
| `scale` | `auto` | Size of the whole login screen ([see below](#large-text-and-hidpi-screens)): `auto` follows the monitor, or a number like `1.5` |
| `session_dirs` | not set | Extra *data* directories to look in for desktops, separated by `:` — each is searched for `wayland-sessions/` and `xsessions/`, like `XDG_DATA_DIRS` |

Rules for the file:

- One `setting = value` per line. Spaces around `=` are fine.
- Lines starting with `#` or `;` are comments.
- Quotes around a value are optional: `title = "TOM OS"` works too.
- `true/false`, `yes/no`, `on/off` and `1/0` all work for on/off settings.
- Unknown settings are ignored, and a missing or broken file falls back to the defaults, so a typo can't lock you out.

### Screen blanking

`blank_after = 600` blacks the screen after ten minutes without input and shows
a dim "press any key" hint; any key or mouse movement brings the login screen
back. It is off by default, because a login screen that dims while someone is
reading it is more annoying than one that stays lit.

It draws a black overlay; it does not switch the display off and it does not
save power — the backlight stays on. That is the honest description of what
the setting does, and on a laptop the panel can still glow faintly in a dark
room.

### Accessibility

`accessibility = true` starts the whole kiosk inside a private session bus with
`NO_AT_BRIDGE` cleared and `GTK_A11Y=atspi` set, so the greeter publishes its
widgets to at-spi and a screen reader such as Orca can read them. The greetd
command normally switches the bridge off to avoid waiting on a D-Bus that does
not exist at the login screen; leave the option off unless you need it. The
session supervisor reads this setting, so a change takes effect at the next
login screen.

If Orca is installed, the supervisor starts it inside the greeter's session bus
and stops it when the login screen exits, so it reads the screen without you
having to launch it from another machine. Without Orca the setting is harmless:
the bridge is on and nothing talks to it.

`tdm check` prints whether accessibility and blanking are on, and whether a
screen reader is installed.

### Keyboard layout

```ini
keyboard_layout = de:nodeadkeys
```

The value is `layout` or `layout:variant`, in the names `xkb` uses (`us`,
`gb`, `de`, `fr:azerty`, `us:intl`…). The supervisor exports it as
`XKB_DEFAULT_LAYOUT` / `XKB_DEFAULT_VARIANT` for the kiosk and passes the same
variables into the desktop session, so the password is typed in the layout you
chose and the desktop starts with it too.

There is no layout switcher on the login screen: cage reads the keymap when it
starts, and a login screen with an unlabelled keyboard on it is worse than one
in the right layout. Change the file (or run `tdm check`) and the next login
screen uses the new layout.

### Which screen shows the login screen

```ini
output = HDMI-A-1
```

With a laptop and an external monitor, cage picks the last output it finds by
default, which is not always the one you are looking at. Name the connector
(`ls /sys/class/drm` lists them, without the `card0-` prefix) or use `first`.
`tdm check` prints what is configured.

### If a sign-in gets stuck

```ini
stuck_retry = true
```

When the desktop never starts, the login screen already says so after 45
seconds. With `stuck_retry` on, it waits ten more seconds and then quits —
greetd, which only starts a session once the greeter has exited, starts a fresh
login screen. That is the clean way back without a text console.

It is off by default because quitting throws away the sign-in: a desktop that
is merely slow (a first login that compiles shaders, say) would be abandoned
just as it was about to appear. Turn it on when "wait for ever" is the worse
outcome.

### Power, restart and firmware from a script

```sh
tdm power suspend      # the same request as the Suspend button
tdm power hibernate
tdm power reboot
tdm power poweroff
tdm power firmware     # reboot into the firmware setup screen
```

These go through the same polkit check as the buttons, so from an SSH session
they ask for authorisation like any other power request. `firmware` needs
systemd 254 or newer and a machine that can enter its setup screen (UEFI
mostly); where it cannot, the answer is an error, not a silent reboot.

### When the compositor cannot start

If `cage` keeps failing (a driver regression, a GPU that cannot start the
compositor), `tdm-session` tries the login screen under X11 with `xinit` before
giving up, after the safe-mode stage has failed too. The screen looks the same;
the difference is only in the log, and the keyboard layout comes from the X
server's own configuration (`xorg.conf`) rather than from `keyboard_layout`.
It is a last resort, not a setting.

### Upgrades and your greetd config

By default the installer replaces `/etc/greetd/config.toml` and keeps the old
one as `config.toml.before-tdm-upgrade`. If you have edited it — extra
`[[terminal]]` blocks, another VT, a different command — run the installer with
`--keep-greetd-config` instead: the file stays, and `tdm migrate` only rewrites
the TDM command inside it. If the config does not start TDM at all, the
installer leaves it alone and says so.

### Translating the login screen

The strings live in the code in English and can be overridden with a catalogue
file; see [TRANSLATING.md](TRANSLATING.md). Missing translations fall back to
English, so a partial catalogue is safe.

## Themes

```ini
theme = neon
```

| neon (default) | dark |
|---|---|
| ![neon](../screenshots/theme-neon.png) | ![dark](../screenshots/theme-dark.png) |

| light | high-contrast |
|---|---|
| ![light](../screenshots/theme-light.png) | ![high-contrast](../screenshots/theme-high-contrast.png) |

- **neon**: Tom OS pink, cyan and purple with a glow.
- **dark**: calm blue on charcoal, no glow.
- **light**: white card with deep pink and teal.
- **high-contrast**: yellow and cyan on pure black, for easier reading.

To try a theme for one run without editing the file, set `TDM_THEME`, for example
`TDM_THEME=light`. See [Preview before you log out](#preview-before-you-log-out).

## Text, background and logo

```ini
title = TOM'S PC
subtitle = Good evening, Tom
brand = TOM OS
background = /usr/share/backgrounds/tomos/my-wallpaper.png
logo = /usr/share/tdm/my-logo.png
```

The login screen runs as the system user `_greetd`, not as you, so it **can't
read files in your home folder**. Copy pictures somewhere everyone can read:

```sh
sudo install -Dm644 ~/Pictures/my-wallpaper.png /usr/share/backgrounds/tomos/my-wallpaper.png
sudo install -Dm644 ~/Pictures/my-logo.png      /usr/share/tdm/my-logo.png
```

Tips:

- The background is scaled to fill the screen and cropped at the edges, so use a picture at least as big as your screen.
- The logo is shown 112 px high. A square PNG with a transparent background looks best.
- If a picture can't be found, TDM falls back to the Tom OS wallpaper and logo.

## Sign-in options

```ini
default_user = tom
default_session = Tom OS (Hyprland)
remember = true
show_users = false
show_power = false
```

- `show_users = false` replaces the account list with a username box. This is useful on shared computers where you don't want to show who has an account.
- `default_session` must match the name in the Session menu exactly. Run `tdm list-sessions` to see the names.
- `show_power = false` hides the power buttons. The keyboard power key still works.
- The account list shows normal accounts (UID 1000 to 59999) that have a login shell. Run `tdm list-users` to see who will be listed.

![A customised login screen](../screenshots/custom.png)

That screenshot uses this file:

```ini
theme = dark
title = TOM'S PC
subtitle = Good evening, Tom
brand = TOM'S PC
background = /usr/share/backgrounds/tomos/purple-haze.png
default_session = Tom OS (Hyprland)
default_user = tom
show_users = false
show_power = false
clock_format = %I:%M %p
date_format = %a %d %b %Y
```

## Clock and date formats

The clock updates every second. Use these codes:

| Code | Meaning | Example |
|---|---|---|
| `%H:%M` | 24-hour time | `17:09` |
| `%H:%M:%S` | with seconds | `17:09:42` |
| `%I:%M %p` | 12-hour time | `05:09 PM` |
| `%l:%M %p` | 12-hour time, no leading zero | `5:09 PM` |
| `%A %e %B` | weekday, day, month | `Friday 6 November` |
| `%a %d %b %Y` | short | `Fri 06 Nov 2026` |
| `%d/%m/%Y` | UK date | `06/11/2026` |
| `%x` | your locale's date | |

The codes are GLib's [`g_date_time_format`](https://docs.gtk.org/glib/method.DateTime.format.html)
codes, which match the usual `strftime` ones.

## Large text and HiDPI screens

```ini
scale = auto
```

On a high-resolution laptop or a 4K monitor the screen can resolve far more than
you can comfortably read, and a login screen drawn at its normal size is tiny.

- **`auto`** (the default) draws the screen at the monitor's own scale factor:
a 2× HiDPI panel gets a 2× login screen, and a normal screen is unchanged.
- **A number** sets the size yourself, from `0.75` to `3.0`. `scale = 1.5` makes
everything half as big again; `scale = 1.25` is a gentler step for a 1440p
laptop.

Everything grows together — title, labels, text boxes, buttons, padding, rounded
corners, the logo and the width of the card — so the screen stays in proportion
instead of looking cramped.

Changes apply the next time the login screen starts (see the top of this page).
To try one without logging out:

```sh
TDM_SCALE=1.5 TDM_WINDOWED=1 tdm-greeter        # preview in a window
TDM_SCALE=1.5 tdm-greeter --print-css | head    # see the sizes it produces
```

If you use a `css` file, it is loaded after the theme and is *not* scaled: write
the sizes you want there in plain pixels.

## Your own colours and styles (CSS)

For anything beyond the four themes, such as your own colours, fonts, corner
roundness or hiding parts of the screen, write a small GTK CSS file and point
TDM at it:

```ini
theme = neon
css = /etc/tdm/style.css
```

Your CSS is loaded **after** the theme, so your rules win. Start from a theme
that's close to what you want and only override what you need.

Check a change before you log out: `tdm-greeter --print-css` shows the CSS TDM
will use, and `sudo tdm-greeter --check` validates your settings, the file and
the installed sessions. A stylesheet that stops the login screen starting does
not lock you out: after three quick failures the greeter starts in **safe
mode**, ignoring `/etc/tdm/greeter.conf`, and says so on screen.

Example: a green "matrix" look:

```css
/* /etc/tdm/style.css */
.tdm-card   { border-color: #39ff14; box-shadow: 0 0 30px alpha(#39ff14, 0.45); }
.tdm-title  { color: #39ff14; text-shadow: 0 0 12px alpha(#39ff14, 0.85); }
.tdm-subtitle, .tdm-clock { color: #b8ffb0; text-shadow: none; }
.tdm-label  { color: #39ff14; }
button.tdm-signin { background-image: linear-gradient(90deg, #0f7a00, #39ff14); color: #000; }
.tdm-card entry:focus-within { border-color: #39ff14; box-shadow: 0 0 10px alpha(#39ff14, 0.6); }
```

![Custom CSS](../screenshots/custom-css.png)

### Parts you can style

| CSS selector | Part of the screen |
|---|---|
| `window.tdm` | the whole window (base colour and font) |
| `.tdm-scrim` | dark gradient over the wallpaper (top and bottom) |
| `.tdm-bar` | top and bottom bars |
| `.tdm-brand`, `.tdm-host` | top-left label and `@ hostname` |
| `.tdm-clock`, `.tdm-date` | clock and date (top right) |
| `.tdm-card` | the sign-in card |
| `.tdm-title`, `.tdm-subtitle` | title and subtitle |
| `.tdm-label` | USER / PASSWORD / SESSION labels |
| `.tdm-card entry`, `.tdm-card dropdown > button` | text boxes and menus |
| `button.tdm-signin` | the SIGN IN button (`:hover`, `:disabled`) |
| `button.tdm-ghost` | the Cancel button during extra prompts |
| `button.tdm-power` | Suspend / Restart / Shut down |
| `.tdm-status`, `.tdm-status.error`, `.tdm-status.busy` | message under the button |
| `.tdm-caps` | Caps Lock warning |
| `.tdm-footer` | `TDM 0.2.0 · TOMOS DISPLAY MANAGER` |
| `popover` | open drop-down menus |

To see the CSS a theme uses as a starting point, run:

```sh
TDM_THEME=neon tdm-greeter --print-css > ~/neon.css
```

A few things to know:

- This is GTK 4 CSS, not web CSS. Colours, borders, `border-radius`, `box-shadow`, `text-shadow`, fonts, `padding`, `margin`, `min-width` and `opacity` all work. Layout (`display`, `position`, `flex`) does not. [GTK CSS reference](https://docs.gtk.org/gtk4/css-properties.html).
- `alpha(#39ff14, 0.5)` gives a see-through colour. GTK also understands `rgba()`.
- To hide something, use `opacity: 0;`. For the host name, for example: `.tdm-host { opacity: 0; }`.
- Mistakes in the CSS are logged and that rule is skipped, so the screen still works. See the logs with `journalctl -b -u greetd`.
- The file must be readable by everyone: `sudo chmod 644 /etc/tdm/style.css`.

## Preview before you log out

You can run the greeter in a normal window on your own desktop to check a
change. It won't log anyone in: without greetd, Sign in shows "GREETD_SOCK is not set".

```sh
cp /etc/tdm/greeter.conf ~/tdm-test.conf      # then edit ~/tdm-test.conf
TDM_WINDOWED=1 TDM_CONFIG=~/tdm-test.conf TDM_STATE=/tmp/tdm-state tdm-greeter
```

| Variable | Meaning |
|---|---|
| `TDM_CONFIG` | Use this settings file instead of `/etc/tdm/greeter.conf` |
| `TDM_THEME` | Override the theme |
| `TDM_STATE` | Where to remember the last user and session (use a temporary file when testing) |
| `TDM_WINDOWED=1` | Open in a 1280x800 window instead of fullscreen |

Then check the real file before restarting the login screen:

```sh
tdm config      # shows the settings exactly as TDM reads them
tdm check       # sessions, greetd setup, theme and custom CSS
```

## Going further

- **Login screen size and screens**: greetd runs TDM inside the `cage` compositor. The command is in `/etc/greetd/config.toml`. `cage -m last` shows the login screen on the last connected monitor; use `-m extend` to span all monitors.
- **Switch back to the text login (ly)**: `sudo tomos-dm ly`. Switch back to TDM with `sudo tomos-dm tdm`.
- **Change the built-in themes**: the four palettes are near the top of `src/bin/greeter.rs` (`NEON`, `DARK`, `LIGHT`, `HIGH_CONTRAST`). Edit them and rebuild (see the README). For most changes a `css` file is easier and survives updates.

## Fonts and icons

Text uses **JetBrainsMono Nerd Font** if it's installed, then **JetBrains Mono**, then DejaVu Sans Mono.
The icons (bolt, user, desktop, Caps Lock, Suspend, Restart, Shut down) come from
**TDM Icons**, a 3 KB font that the installer puts in `/usr/share/fonts/tdm/`. They
show correctly even on systems without a Nerd Font:

![Icons without and with TDM Icons](../screenshots/icons-before-after.png)

To use a different font, set it in your CSS file. Keep `"TDM Icons"` in the list
so the icons still work:

```css
window.tdm { font-family: "Fira Code", "TDM Icons", monospace; }
```

If icons show as boxes, check that the icon font is installed:

```sh
fc-list ':charset=f0e7' family     # should list "TDM Icons"
```

If it doesn't, run the installer again.

## If something goes wrong

The login screen falls back to the default settings for anything it can't
read, so a mistake in `greeter.conf` won't stop you logging in. If the
screen doesn't appear at all:

1. Press `Ctrl+Alt+F2` and log in on the text console.
2. Run `tdm check` and `journalctl -b -u greetd` to see what went wrong.
3. Undo your change (for example `sudo mv /etc/tdm/style.css /etc/tdm/style.css.off`), or switch to the fallback login with `sudo tomos-dm ly`.
4. Reboot.
