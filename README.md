# wally

A wallpaper changer for MangoWM and other wlroots Wayland compositors
(Sway, Hyprland, River, ...). Pick wallpapers from a thumbnail grid, cycle
them from the terminal, or rotate them on a timer. Animated transitions
when `swww`/`awww` is installed.

It does not work on GNOME or KDE (they are not wlroots-based).

## Install

    git clone https://github.com/hiteshdhole/wally
    cd wally
    ./install.sh

The script supports Arch, Debian/Ubuntu and Fedora (and derivatives).
Open a new terminal afterwards so `wally` is in your PATH.

### Manual install

You need `pipx`, GTK4 and PyGObject, plus a wallpaper backend
(`swww`/`awww` for transitions, or `swaybg` for plain wallpapers).

    # Arch
    sudo pacman -S python-pipx gtk4 python-gobject swww
    # Debian / Ubuntu
    sudo apt install pipx python3-gi gir1.2-gtk-4.0 swaybg
    # Fedora
    sudo dnf install pipx python3-gobject gtk4 swaybg

    pipx install --system-site-packages .

`--system-site-packages` is required so the picker can use the system PyGObject.

## Usage

    wally pick            open the graphical picker
    wally set <image>     set a specific wallpaper
    wally next | prev     cycle through your wallpaper folder
    wally random          random wallpaper
    wally restore         re-apply the last wallpaper (use at startup)
    wally current         print the current wallpaper
    wally daemon [secs]   rotate every N seconds

In the picker: click a wallpaper to apply it, start typing to search,
Esc to close.

## Configuration

Optional file: `~/.config/wally/config.json`

    {
      "dir": "~/Pictures/wallpapers",
      "interval": 600,
      "order": "random",
      "transition": "grow",
      "transition_fps": 60,
      "transition_duration": 1.5
    }

`order` is `random` or `sequential`. Transitions (`grow`, `wipe`, `wave`,
`fade`, ...) only apply with the `swww`/`awww` backend.

## MangoWM setup

In `~/.config/mango/autostart.sh`:

    wally restore
    wally daemon 600 &

Key bindings in your Mango config (check the syntax against the Mango docs):

    bind=SUPER,w,spawn,wally pick
    bind=SUPER+SHIFT,w,spawn,wally random

Trigger an immediate change while the daemon runs:

    pkill -USR1 -f "wally daemon"

## License

MIT
