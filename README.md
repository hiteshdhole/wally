# wally

A wallpaper app for MangoWM and other wlroots Wayland compositors (Sway,
Hyprland, River, ...). One program does everything:

- **Engine**: draws wallpapers itself through the Wayland layer-shell
  protocol. No `swww` or `swaybg` needed.
- **Transitions**: fade, wipes, grow, shrink or random, on every monitor.
- **Picker**: a window with a thumbnail grid, search, random/next/previous,
  per-monitor selection and a settings page.
- **Rotation**: change wallpapers automatically every N seconds.
- **CLI**: control it from scripts and key bindings.

It does not work on GNOME or KDE (they are not wlroots-based).

## Install

You only need Rust and a C compiler.

    git clone https://github.com/YOUR_GITHUB_USERNAME/wally
    cd wally
    ./install.sh

Arch: `sudo pacman -S rust`, Debian/Ubuntu: `sudo apt install cargo build-essential`,
Fedora: `sudo dnf install cargo gcc`. An Arch `PKGBUILD` is in `packaging/arch/`.

The picker window needs the usual desktop libraries (Wayland, libxkbcommon,
OpenGL/EGL), which any desktop install already has.

## Use

    wally pick                open the picker and settings window
    wally set <image>         set a wallpaper   (-o DP-1 for one monitor)
    wally next | prev         cycle through your wallpaper folder
    wally random              random wallpaper
    wally current             show the current wallpaper
    wally outputs             list monitors
    wally reload              re-read the config file
    wally daemon              run the engine (autostart this)
    wally quit                stop the engine

The engine starts automatically the first time you run any command, and it
remembers your wallpapers between restarts.

## MangoWM setup

`~/.config/mango/autostart.sh`:

    wally daemon &

Key bindings in your Mango config (check the syntax against the Mango docs):

    bind=SUPER,w,spawn,wally pick
    bind=SUPER+SHIFT,w,spawn,wally random

## Configuration

Everything is in the Settings panel of the picker. It is saved to
`~/.config/wally/config.toml`:

    dir = "~/Pictures/wallpapers"
    interval = 0               # seconds, 0 = no automatic changes
    order = "random"           # or "sequential"
    transition = "grow"        # none fade left right top bottom grow outer random
    transition_duration = 800  # milliseconds

## Troubleshooting

The engine writes a log to `~/.local/state/wally/daemon.log`.

## Development

    cargo run -- daemon
    cargo test

## License

MIT
