# mangowall

Wallpaper changer for MangoWM and other wlroots compositors, with animated
transitions when `swww`/`awww` is installed (static `swaybg` fallback).

## Install
```bash
pipx install git+https://github.com/YOUR_USERNAME/mangowall
```

## Usage
```
mangowall set <image>     set a specific wallpaper
mangowall next | prev     cycle through your wallpaper folder
mangowall random          random wallpaper
mangowall restore         re-apply last wallpaper (use at startup)
mangowall daemon [secs]   rotate every N seconds
```
Config: `~/.config/mangowall/config.json` (see `examples/config.json`).
Force an immediate change while the daemon runs: `pkill -USR1 -f "mangowall daemon"`.

## License
MIT
