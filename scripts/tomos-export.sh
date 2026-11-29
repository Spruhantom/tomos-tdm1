#!/usr/bin/env bash
# tomos-export.sh — put TDM into Tom OS.
#
# Tom OS ships TDM as plain files inside its ISO tree
# (build/config/includes.chroot) and keeps a copy of the source in tdm/.
# This script produces exactly those files from this checkout, so shipping a
# new TDM to Tom OS is one command instead of a set of hand-copies.
#
#   scripts/tomos-export.sh                       build, then fill dist/tomos/root
#   scripts/tomos-export.sh --bin-dir target/release
#   scripts/tomos-export.sh --check               verify an existing overlay
#   scripts/tomos-export.sh --dest ~/tom-os       build and install into a checkout
#
# Options:
#   --bin-dir DIR        use prebuilt tdm and tdm-greeter from DIR
#   --out DIR            overlay directory (default: dist/tomos/root)
#   --dest DIR           also install into a Tom OS checkout (its build/ and tdm/)
#   --greeter-user USER  greetd user written into the configs (default: _greetd)
#   --force              replace the distro's own logo and wallpaper too
#   --check              only verify, change nothing
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/dist/tomos/root"
BIN_DIR=""
DEST=""
GUSER="_greetd"
FORCE=0
CHECK_ONLY=0

die() { printf 'tomos-export: %s\n' "$*" >&2; exit 1; }
note() { printf '    %s\n' "$*" >&2; }
step() { printf '==> %s\n' "$*" >&2; }

while [ $# -gt 0 ]; do
  case "$1" in
    --bin-dir) BIN_DIR="${2:?--bin-dir needs a directory}"; shift 2 ;;
    --out) OUT="${2:?--out needs a directory}"; shift 2 ;;
    --dest) DEST="${2:?--dest needs a directory}"; shift 2 ;;
    --greeter-user) GUSER="${2:?--greeter-user needs a name}"; shift 2 ;;
    --force) FORCE=1; shift ;;
    --check) CHECK_ONLY=1; shift ;;
    -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) die "unknown option: $1 (try --help)" ;;
  esac
done

[ -d "$ROOT/data" ] || die "$ROOT is not a TDM checkout (data/ is missing)"

# Every file Tom OS needs, as "mode|path inside the overlay".
MANIFEST='755|/usr/bin/tdm
755|/usr/bin/tdm-greeter
755|/usr/bin/tomos-dm
644|/etc/tdm/greeter.conf
644|/etc/greetd/config.toml
644|/etc/polkit-1/rules.d/50-tdm-greeter.rules
644|/usr/lib/tmpfiles.d/tdm.conf
644|/usr/share/tdm/logo.png
644|/usr/share/fonts/tdm/TDMIcons.otf
644|/usr/share/licenses/tdm/TDMIcons-LICENSE-OFL.txt
644|/usr/share/backgrounds/tomos/wallpaper-eclipse.png'

stage() {  # stage BIN_DIR OVERLAY
  local bins="$1" out="$2"
  local bin
  for bin in tdm tdm-greeter; do
    [ -f "$bins/$bin" ] || die "missing $bins/$bin (build it with: cargo build --release)"
    [ -x "$bins/$bin" ] || die "$bins/$bin is not executable"
  done

  step "Writing the Tom OS overlay to $out"
  rm -rf "$out"
  install -Dm755 "$bins/tdm"         "$out/usr/bin/tdm"
  install -Dm755 "$bins/tdm-greeter" "$out/usr/bin/tdm-greeter"
  install -Dm755 "$ROOT/data/tomos-dm" "$out/usr/bin/tomos-dm"
  install -Dm644 "$ROOT/data/greeter.conf" "$out/etc/tdm/greeter.conf"
  install -Dm644 "$ROOT/data/logo.png" "$out/usr/share/tdm/logo.png"
  install -Dm644 "$ROOT/data/wallpaper-eclipse.png" \
    "$out/usr/share/backgrounds/tomos/wallpaper-eclipse.png"
  if [ -f "$ROOT/data/fonts/TDMIcons.otf" ]; then
    install -Dm644 "$ROOT/data/fonts/TDMIcons.otf" "$out/usr/share/fonts/tdm/TDMIcons.otf"
    install -Dm644 "$ROOT/data/fonts/LICENSE-OFL.txt" \
      "$out/usr/share/licenses/tdm/TDMIcons-LICENSE-OFL.txt"
  else
    die "data/fonts/TDMIcons.otf is missing from this checkout"
  fi

  # The three files that name the greetd system user.
  install -d "$out/etc/greetd" "$out/usr/lib/tmpfiles.d" "$out/etc/polkit-1/rules.d"
  sed "s/_greetd/$GUSER/g" "$ROOT/data/greetd-config.toml"   > "$out/etc/greetd/config.toml"
  sed "s/_greetd/$GUSER/g" "$ROOT/data/tdm.tmpfiles"         > "$out/usr/lib/tmpfiles.d/tdm.conf"
  sed "s/_greetd/$GUSER/g" "$ROOT/data/50-tdm-greeter.rules" > "$out/etc/polkit-1/rules.d/50-tdm-greeter.rules"
  chmod 644 "$out/etc/greetd/config.toml" "$out/usr/lib/tmpfiles.d/tdm.conf" \
    "$out/etc/polkit-1/rules.d/50-tdm-greeter.rules"
  note "$(find "$out" -type f | wc -l) files, $(du -sh "$out" | cut -f1)"
}

verify() {  # verify OVERLAY_DIR
  local root="$1" problems=0 mode path actual
  [ -d "$root" ] || die "$root does not exist (run the export first)"

  step "Checking $root"
  while IFS='|' read -r mode path; do
    [ -n "$path" ] || continue
    if [ ! -e "$root$path" ]; then
      printf 'missing: %s\n' "$path" >&2
      problems=$((problems + 1))
      continue
    fi
    # The distro may keep its own logo and wallpaper, so only their presence
    # is required; everything TDM installs must have the documented mode.
    case "$path" in
      /usr/share/tdm/logo.png|/usr/share/backgrounds/tomos/*) continue ;;
    esac
    actual="$(stat -c '%a' "$root$path")"
    if [ "$actual" != "$mode" ]; then
      printf 'wrong mode: %s is %s, expected %s\n' "$path" "$actual" "$mode" >&2
      problems=$((problems + 1))
    fi
  done <<EOF
$MANIFEST
EOF

  # The configs must point at the real binaries and the right greetd user,
  # otherwise Tom OS boots to a login screen that cannot start a session.
  grep -q '/usr/bin/tdm-greeter' "$root/etc/greetd/config.toml" ||
    { echo "greetd config does not run /usr/bin/tdm-greeter" >&2; problems=$((problems + 1)); }
  grep -q "user = \"$GUSER\"" "$root/etc/greetd/config.toml" ||
    { echo "greetd config does not use the user $GUSER" >&2; problems=$((problems + 1)); }
  grep -q "$GUSER" "$root/usr/lib/tmpfiles.d/tdm.conf" ||
    { echo "tmpfiles rule does not reference $GUSER" >&2; problems=$((problems + 1)); }
  grep -q "$GUSER" "$root/etc/polkit-1/rules.d/50-tdm-greeter.rules" ||
    { echo "polkit rule does not reference $GUSER" >&2; problems=$((problems + 1)); }
  grep -q '^\[default_session\]' "$root/etc/greetd/config.toml" ||
    { echo "greetd config has no [default_session]" >&2; problems=$((problems + 1)); }

  # Anything world-writable in the overlay would ship like that.
  if [ -n "$(find "$root" -perm -o+w -type f -print -quit)" ]; then
    echo "world-writable files in the overlay:" >&2
    find "$root" -perm -o+w -type f >&2
    problems=$((problems + 1))
  fi

  if LD_BIND_NOW=1 "$root/usr/bin/tdm" --version >/dev/null 2>&1; then
    note "binaries run here: $(LD_BIND_NOW=1 "$root/usr/bin/tdm" --version)"
  else
    note "note: the exported tdm does not run on this machine (stub or cross-build)"
  fi

  if [ "$problems" -ne 0 ]; then
    die "$problems problem(s) in $root"
  fi
  local files
  files="$(printf '%s\n' "$MANIFEST" | grep -c .)"
  note "$files files present; configs reference $GUSER"
}

integrate() {  # integrate TOM_OS_CHECKOUT
  local dest="$1"
  local inc="$dest/build/config/includes.chroot"
  [ -d "$inc" ] ||
    die "$dest is not a Tom OS checkout (build/config/includes.chroot is missing)"

  step "Installing into $dest"
  # Binaries, configs and the icon font are TDM's own files and are always
  # replaced. Tom OS often ships its own higher-resolution logo and wallpaper,
  # so those are only written when missing (or with --force).
  local mode path
  while IFS='|' read -r mode path; do
    [ -n "$path" ] || continue
    case "$path" in
      /usr/share/tdm/logo.png|/usr/share/backgrounds/tomos/*)
        if [ -e "$inc$path" ] && [ "$FORCE" != 1 ]; then
          note "kept the existing $path"
          continue
        fi ;;
    esac
    install -Dm"$mode" "$OUT$path" "$inc$path"
  done <<EOF
$MANIFEST
EOF
  note "ISO tree: $inc"

  mkdir -p "$dest/tdm/dist"
  cp -a "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" "$ROOT/LICENSE" "$ROOT/README.md" "$dest/tdm/"
  cp -a "$ROOT/src/." "$dest/tdm/src/"
  cp -a "$ROOT/data/." "$dest/tdm/data/"
  cp -a "$ROOT/examples/." "$dest/tdm/examples/"
  install -m755 "$OUT/usr/bin/tdm" "$OUT/usr/bin/tdm-greeter" "$dest/tdm/dist/"
  note "vendored source and binaries: $dest/tdm"

  verify "$inc"

  if git -C "$dest" rev-parse --git-dir >/dev/null 2>&1; then
    printf '\n' >&2
    note "changed files in $dest (review, then commit):"
    git -C "$dest" status --short | sed 's/^/        /' >&2 || true
  fi
}

if [ "$CHECK_ONLY" = 0 ]; then
  if [ -z "$BIN_DIR" ]; then
    command -v cargo >/dev/null 2>&1 ||
      die "cargo not found — build TDM first or pass --bin-dir DIR"
    step "Building TDM (cargo build --release --locked)"
    (cd "$ROOT" && cargo build --release --locked) >&2
    BIN_DIR="$ROOT/target/release"
  fi
  stage "$BIN_DIR" "$OUT"
fi

verify "$OUT"
if [ -n "$DEST" ]; then
  integrate "$DEST"
fi

if [ -n "$DEST" ]; then
  printf '\n%s\n' "Done. Review the changes (git -C \"$DEST\" diff), then build the ISO there with ./build.sh." >&2
else
  printf '\n%s\n' "Done. The overlay is in $OUT — pass --dest /path/to/tom-os to install it." >&2
fi
