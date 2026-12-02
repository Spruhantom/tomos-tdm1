# Translating the login screen

The login screen speaks English. Its strings can be replaced without rebuilding
it, one string at a time, from a catalogue file.

## How it works

`tdm-greeter` asks for each string through a lookup: the English text is the
key, and a catalogue may provide a translation. If there is no catalogue, no
file for your language, or no entry for that string, the English is used. A
partial or broken catalogue can therefore never leave the screen blank.

The language comes from the first of these that is set: `TDM_LANG`, `LC_ALL`,
`LC_MESSAGES`, `LANG`. The value is cut at `.` and `@`, so `de_DE.UTF-8` and
`de_DE@euro` both look for `de_DE`.

Catalogue files are read from `/usr/share/tdm/locale/<language>.conf`. Set
`TDM_LOCALE_DIR` to try a directory first (useful for testing without root).

## The file

```
# German, partial: untranslated strings stay English.
SIGN IN = Anmelden
SIGNING IN… = Anmeldung läuft…
PRESS ANY KEY = BELIEBIGE TASTE DRÜCKEN
```

Rules:

- one `key = value` per line, UTF-8;
- lines starting with `#` or `;` and blank lines are ignored;
- an empty value is ignored (the English stays);
- quotes around the value are optional and stripped;
- the key must match the English string in the code exactly, including the
  ellipsis character `…` and the full stop.

## Strings that can be translated today

| English key |
|---|
| `SIGN IN` |
| `SIGNING IN…` |
| `PRESS ANY KEY` |
| `Signing in…` |
| `Starting your desktop…` |
| `The desktop is taking unusually long to start. Press Ctrl+Alt+F2 for a text console, or keep waiting.` |
| `Sign-in cancelled.` |
| `Power actions are not allowed here (polkit). Hold the power button to switch off, or press Ctrl+Alt+F2.` |
| `Wrong username or password.` |

The rest of the screen — labels, buttons and messages — is a short list that
grows as strings are wrapped in `tdm::i18n::t()`. Adding one is a one-line
change in the source; nothing else needs to move.

## Trying a translation

```sh
mkdir -p /tmp/locale
printf 'SIGN IN = Anmelden\n' > /tmp/locale/de_DE.conf
TDM_LOCALE_DIR=/tmp/locale LANG=de_DE.UTF-8 TDM_WINDOWED=1 tdm-greeter
```

With `TDM_LOCALE_DIR` unset the same file belongs in `/usr/share/tdm/locale/`,
which is where a package or a distribution translation should install it.

## Sending one in

Add `locale/<language>.conf` with the entries you translated and say which
strings are still English in the pull request. Half a catalogue is welcome:
English for the rest is the documented behaviour, not a bug.
