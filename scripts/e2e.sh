#!/usr/bin/env bash
# Installs, updates and removes real applications with a built Rustyard.
# Usage: scripts/e2e.sh <path-to-rustyard>
# Set RUSTYARD_HOME to keep it away from your own installs. With CI set it
# also tries `replace`, which edits the shell profile.
set -euo pipefail
rustyard=$1
fail() { echo "FAILED: $*" >&2; exit 1; }
step() { echo; echo "== $*"; }
# Like `grep -q`, but reads to the end so the program before it can finish.
has() { grep "$@" | cat > /dev/null; }

case "$(uname -s)" in
  Darwin) os=macos; data="$HOME/Library/Application Support/rustyard"; bin="$HOME/.local/bin" ;;
  Linux) os=linux; data="$HOME/.local/share/rustyard"; bin="$HOME/.local/bin" ;;
  *) os=windows; data="$(cygpath -u "$LOCALAPPDATA")/rustyard"; bin="$data/bin" ;;
esac
apps="$HOME/Applications"; menu="$HOME/.local/share/applications"
if [ "$os" = windows ]; then menu="$(cygpath -u "$APPDATA")/Microsoft/Windows/Start Menu/Programs/Rustyard Apps"; fi
if [ -n "${RUSTYARD_HOME:-}" ]; then
  data=$RUSTYARD_HOME
  if [ "$os" = windows ]; then data=$(cygpath -u "$data"); fi
  bin="$data/bin"; apps="$data/Applications"; menu="$data/applications"
fi
exe=""; if [ "$os" = windows ]; then exe=.exe; fi

step "search"
"$rustyard" sync
"$rustyard" search grep | has ripgrep || fail "search does not find ripgrep"

step "archive with one program"
"$rustyard" install ripgrep --yes
"$bin/rg$exe" --version | has ripgrep || fail "rg does not run"
"$rustyard" list | has ripgrep || fail "ripgrep is not listed"

step "update"
receipt="$data/receipts/ripgrep.toml"
sed -i.bak 's/^version = .*/version = "0.0.1"/' "$receipt" && rm "$receipt.bak"
"$rustyard" update ripgrep --yes
"$bin/rg$exe" --version | has ripgrep || fail "rg does not run after the update"
if has '"0.0.1"' < "$receipt"; then fail "the update did not change the version"; fi

step "program that needs the files next to it"
"$rustyard" install helix --yes
hx="$bin/hx"; if [ "$os" = windows ]; then hx="$bin/hx.cmd"; fi
"$hx" --version | has -i helix || fail "hx does not run"
"$hx" --health rust | grep -i 'highlight' | has '✓' || fail "hx does not find its runtime files"

step "windowed app"
gui=sniffnet; if [ "$os" = windows ]; then gui=alacritty; fi # Sniffnet has a setup program there
"$rustyard" install $gui --yes
case $os in
  windows) test -f "$menu/Alacritty.lnk" || fail "no Start menu entry" ;;
  macos)
    test -x "$apps/Sniffnet.app/Contents/MacOS/sniffnet" || fail "Sniffnet.app is missing"
    if hdiutil info | has -i sniffnet; then fail "the disk image is still mounted"; fi ;;
  linux)
    test -f "$menu/rustyard-sniffnet.desktop" || fail "no launcher"
    desktop-file-validate "$menu/rustyard-sniffnet.desktop" || fail "the launcher is not valid"
    program=$(sed -n 's/^Exec="\(.*\)"$/\1/p' "$menu/rustyard-sniffnet.desktop")
    test -x "$program" || fail "the launcher does not point to a program" ;;
esac

if [ -n "${CI:-}" ] && [ "$os" != windows ]; then
  step "replace and restore"
  shell=bash; if [ "$os" = macos ]; then shell=zsh; fi
  touch "$HOME/.${shell}rc"
  SHELL=$(command -v $shell) "$rustyard" replace ripgrep --yes
  $shell -ic 'grep --version' 2>/dev/null | has ripgrep || fail "grep does not open ripgrep"
  SHELL=$(command -v $shell) "$rustyard" restore ripgrep
  if $shell -ic 'grep --version' 2>/dev/null | has ripgrep; then fail "grep was not given back"; fi
fi

step "uninstall"
for app in ripgrep helix $gui; do "$rustyard" uninstall $app --yes; done
for left in "$bin/rg$exe" "$hx" "$apps/Sniffnet.app" "$menu/rustyard-sniffnet.desktop" "$menu/Alacritty.lnk" "$data/apps/ripgrep" "$data/apps/helix" "$receipt"; do
  if [ -e "$left" ] || [ -L "$left" ]; then fail "$left is still there"; fi
done

step "oxidize"
"$rustyard" oxidize | has -i 'grep\|curl' || fail "oxidize finds nothing"

step "output that nobody reads to the end"
"$rustyard" oxidize | true
"$rustyard" search a | head -n 1

echo; echo "All of it works on $os."
