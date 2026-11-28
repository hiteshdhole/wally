#!/usr/bin/env bash
# wally installer: installs dependencies for your distro, then wally itself.
set -e
cd "$(dirname "$0")"

. /etc/os-release
case " $ID $ID_LIKE " in
  *" arch "*)
    sudo pacman -S --needed python-pipx gtk4 python-gobject ;;
  *" debian "*|*" ubuntu "*)
    sudo apt install -y pipx python3-gi gir1.2-gtk-4.0 ;;
  *" fedora "*)
    sudo dnf install -y pipx python3-gobject gtk4 ;;
  *)
    echo "Unsupported distro: $ID"
    echo "Install manually: pipx, GTK4, PyGObject. See README.md"
    exit 1 ;;
esac

# wallpaper backend: swww/awww (animated) or swaybg (static)
if ! command -v swww >/dev/null && ! command -v awww >/dev/null && ! command -v swaybg >/dev/null; then
  echo "No wallpaper backend found, trying to install one..."
  case " $ID $ID_LIKE " in
    *" arch "*)
      sudo pacman -S --needed swww || sudo pacman -S --needed awww || sudo pacman -S --needed swaybg ;;
    *" debian "*|*" ubuntu "*) sudo apt install -y swaybg ;;
    *" fedora "*) sudo dnf install -y swaybg ;;
  esac
fi

pipx ensurepath
pipx install --system-site-packages --force .

echo
echo "Done. Open a new terminal, then try:  wally pick"
