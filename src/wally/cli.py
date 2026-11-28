#!/usr/bin/env python3
"""wally - wallpaper changer for MangoWM and other wlroots compositors."""
import argparse
import json
import os
import random
import shutil
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

from wally import __version__

EXTS = {".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".avif", ".jxl"}
BACKENDS = ("awww", "swww", "swaybg")

DEFAULTS = {
    "dir": "~/Pictures/wallpapers",
    "interval": 600,
    "order": "random",  # "random" or "sequential"
    "transition": "grow",
    "transition_fps": 60,
    "transition_duration": 1.5,
}


def config_path():
    base = Path(os.environ.get("XDG_CONFIG_HOME") or "~/.config").expanduser()
    return base / "wally" / "config.json"


def state_path():
    base = Path(os.environ.get("XDG_CACHE_HOME") or "~/.cache").expanduser()
    return base / "wally" / "state.json"


def load_config():
    cfg = dict(DEFAULTS)
    path = config_path()
    if path.exists():
        try:
            cfg.update(json.loads(path.read_text()))
        except (OSError, ValueError) as e:
            print(f"wally: bad config {path} ({e}); using defaults", file=sys.stderr)
    cfg["dir"] = Path(str(cfg["dir"])).expanduser()
    return cfg


def load_state():
    try:
        return json.loads(state_path().read_text())
    except (OSError, ValueError):
        return {}


def save_state(state):
    path = state_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(state))


def list_images(cfg):
    d = cfg["dir"]
    if not d.is_dir():
        sys.exit(f"wally: wallpaper directory not found: {d}")
    files = sorted(str(p) for p in d.rglob("*") if p.suffix.lower() in EXTS)
    if not files:
        sys.exit(f"wally: no images found in {d}")
    return files


def find_backend():
    for name in BACKENDS:
        if shutil.which(name):
            return name
    sys.exit("wally: no backend found. Install swww (or awww), or swaybg.")


def _daemon_alive(be):
    return subprocess.run([be, "query"], capture_output=True).returncode == 0


def apply(path, cfg):
    path = str(Path(path).expanduser().resolve())
    if not Path(path).is_file():
        sys.exit(f"wally: no such file: {path}")
    be = find_backend()
    if be in ("awww", "swww"):
        if not _daemon_alive(be):
            subprocess.Popen(
                [f"{be}-daemon"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                start_new_session=True,
            )
            for _ in range(30):
                time.sleep(0.1)
                if _daemon_alive(be):
                    break
        subprocess.run([
            be, "img", path,
            "--transition-type", str(cfg["transition"]),
            "--transition-fps", str(cfg["transition_fps"]),
            "--transition-duration", str(cfg["transition_duration"]),
        ], check=False)
    else:  # swaybg: static only, restart it with the new image
        subprocess.run(["pkill", "-x", "swaybg"], check=False)
        subprocess.Popen(
            ["swaybg", "-i", path, "-m", "fill"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
    state = load_state()
    state["current"] = path
    save_state(state)
    print(path)


def step(cfg, delta):
    files = list_images(cfg)
    cur = load_state().get("current")
    idx = files.index(cur) if cur in files else -1
    apply(files[(idx + delta) % len(files)], cfg)


def pick_random(cfg):
    files = list_images(cfg)
    cur = load_state().get("current")
    choices = [f for f in files if f != cur] or files
    apply(random.choice(choices), cfg)


def restore(cfg):
    cur = load_state().get("current")
    if cur and Path(cur).is_file():
        apply(cur, cfg)
    else:
        pick_random(cfg)


def run_daemon(cfg, interval):
    wake = threading.Event()
    stop = threading.Event()

    def on_usr1(*_):
        wake.set()  # change wallpaper now

    def on_term(*_):
        stop.set()
        wake.set()

    signal.signal(signal.SIGUSR1, on_usr1)
    signal.signal(signal.SIGTERM, on_term)
    signal.signal(signal.SIGINT, on_term)

    while not stop.is_set():
        if cfg["order"] == "sequential":
            step(cfg, 1)
        else:
            pick_random(cfg)
        wake.wait(interval)
        wake.clear()


def build_parser():
    p = argparse.ArgumentParser(
        prog="wally",
        description="Wallpaper changer for MangoWM and other wlroots compositors.",
    )
    p.add_argument("--version", action="version", version=f"%(prog)s {__version__}")
    sub = p.add_subparsers(dest="cmd", metavar="command")

    s = sub.add_parser("set", help="set a specific wallpaper")
    s.add_argument("image")
    sub.add_parser("next", help="next wallpaper in the directory")
    sub.add_parser("prev", help="previous wallpaper in the directory")
    sub.add_parser("random", help="pick a random wallpaper")
    sub.add_parser("restore", help="re-apply the last wallpaper (use at startup)")
    sub.add_parser("current", help="print the current wallpaper path")
    sub.add_parser("pick", help="open the graphical wallpaper picker")
    d = sub.add_parser("daemon", help="rotate wallpapers on a timer")
    d.add_argument("seconds", nargs="?", type=int,
                   help="seconds between changes (default: config 'interval')")
    return p


def main(argv=None):
    parser = build_parser()
    args = parser.parse_args(argv)
    if not args.cmd:
        parser.print_help()
        return 0

    cfg = load_config()
    if args.cmd == "set":
        apply(args.image, cfg)
    elif args.cmd == "next":
        step(cfg, 1)
    elif args.cmd == "prev":
        step(cfg, -1)
    elif args.cmd == "random":
        pick_random(cfg)
    elif args.cmd == "restore":
        restore(cfg)
    elif args.cmd == "pick":
        try:
            from wally.picker import run
        except (ImportError, ValueError) as e:
            sys.exit(
                "wally: the picker needs GTK4 and PyGObject.\n"
                "  sudo pacman -S gtk4 python-gobject\n"
                "  pipx install --system-site-packages -e . --force\n"
                f"  details: {e}"
            )
        return run(cfg)
    elif args.cmd == "current":
        print(load_state().get("current", ""))
    elif args.cmd == "daemon":
        interval = args.seconds if args.seconds else int(cfg["interval"])
        run_daemon(cfg, max(1, interval))
    return 0


if __name__ == "__main__":
    sys.exit(main())
