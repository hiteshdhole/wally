#!/usr/bin/env bash
# Build wally from source and install it for the current user (no sudo needed).
set -euo pipefail
cd "$(dirname "$0")"

if ! command -v cargo >/dev/null 2>&1; then
  cat >&2 <<'MSG'
Rust is not installed. Install it first:
  Arch:           sudo pacman -S rust
  Debian/Ubuntu:  sudo apt install cargo build-essential
  Fedora:         sudo dnf install cargo gcc
  anything else:  https://rustup.rs
MSG
  exit 1
fi

cargo install --path . --root "$HOME/.local" --force

mkdir -p "$HOME/.local/share/applications" "$HOME/.local/share/icons/hicolor/scalable/apps"
install -m644 data/wally.svg "$HOME/.local/share/icons/hicolor/scalable/apps/wally.svg"
sed "s|@BIN@|$HOME/.local/bin/wally|" data/wally.desktop.in > "$HOME/.local/share/applications/wally.desktop"
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true

echo
echo "Installed: $HOME/.local/bin/wally"
case ":$PATH:" in
  *":$HOME/.local/bin:"*) ;;
  *) echo "Add ~/.local/bin to your PATH to use the 'wally' command." ;;
esac
echo "Try:  wally pick"
