# wally

Wallpaper changer for MangoWM and other wlroots compositors, with animated
transitions when `swww`/`awww` is installed (static `swaybg` fallback).

## Install

    pipx install git+https://github.com/hiteshdhole/wally

## Usage

    wally set <image>     set a specific wallpaper
    wally next | prev     cycle through your wallpaper folder
    wally random          random wallpaper
    wally restore         re-apply last wallpaper (use at startup)
    wally daemon [secs]   rotate every N seconds

Config: `~/.config/wally/config.json` (see `examples/config.json`).
Force an immediate change while the daemon runs: `pkill -USR1 -f "wally daemon"`.

## License

MIT
