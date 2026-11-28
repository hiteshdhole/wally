"""GTK4 wallpaper picker for wally: thumbnail grid, search, random button."""
import hashlib
import os
import signal
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Gdk", "4.0")
from gi.repository import Gdk, GdkPixbuf, GLib, Gtk  # noqa: E402

from wally import cli  # noqa: E402

THUMB_W, THUMB_H = 400, 225      # cached thumbnail size
CARD_W, CARD_H = 280, 158        # size shown on screen

CSS = """
flowboxchild { border-radius: 12px; padding: 6px; }
flowboxchild.current { background: alpha(currentColor, 0.15); }
.thumb { border-radius: 8px; }
"""


def thumb_dir():
    base = Path(os.environ.get("XDG_CACHE_HOME") or "~/.cache").expanduser()
    d = base / "wally" / "thumbs"
    d.mkdir(parents=True, exist_ok=True)
    return d


def make_thumb(path):
    """Return a small pixbuf for `path`, using an on-disk cache. None on failure."""
    try:
        st = os.stat(path)
        key = hashlib.sha1(f"{path}:{st.st_mtime_ns}:{st.st_size}".encode()).hexdigest()
        cached = thumb_dir() / f"{key}.png"
        if cached.exists():
            return GdkPixbuf.Pixbuf.new_from_file(str(cached))
        pix = GdkPixbuf.Pixbuf.new_from_file_at_scale(path, THUMB_W, THUMB_H, True)
        try:
            pix.savev(str(cached), "png", [], [])
        except GLib.Error:
            pass
        return pix
    except Exception:
        return None


class Picker(Gtk.ApplicationWindow):
    def __init__(self, app, cfg):
        super().__init__(application=app, title="wally")
        self.cfg = cfg
        self.files = cli.list_images(cfg)
        self.current = cli.load_state().get("current")
        self._closed = False
        self.pool = ThreadPoolExecutor(max_workers=4)
        self.set_default_size(1100, 700)

        # header: search + random
        header = Gtk.HeaderBar()
        self.search = Gtk.SearchEntry(placeholder_text="Search wallpapers...")
        self.search.set_hexpand(True)
        self.search.set_key_capture_widget(self)  # just start typing
        self.search.connect("search-changed", lambda *_: self.flow.invalidate_filter())
        header.set_title_widget(self.search)
        rnd = Gtk.Button(label="Random")
        rnd.connect("clicked", self.on_random)
        header.pack_end(rnd)
        self.set_titlebar(header)

        # grid
        self.flow = Gtk.FlowBox()
        self.flow.set_selection_mode(Gtk.SelectionMode.SINGLE)
        self.flow.set_activate_on_single_click(True)
        self.flow.set_homogeneous(True)
        self.flow.set_min_children_per_line(1)
        self.flow.set_max_children_per_line(10)
        self.flow.set_margin_top(10)
        self.flow.set_margin_bottom(10)
        self.flow.set_margin_start(10)
        self.flow.set_margin_end(10)
        self.flow.set_valign(Gtk.Align.START)
        self.flow.set_filter_func(self.filter_func)
        self.flow.connect("child-activated", self.on_activated)

        scroll = Gtk.ScrolledWindow()
        scroll.set_child(self.flow)
        self.set_child(scroll)

        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self.on_key)
        self.add_controller(keys)
        self.connect("close-request", self.on_close)

        self.populate()

    # ---- building the grid -------------------------------------------------
    def populate(self):
        focus_child = None
        for path in self.files:
            child = self.make_card(path)
            self.flow.append(child)
            if path == self.current:
                focus_child = child
            self.pool.submit(self.load_thumb, path, child.pic)
        if focus_child is not None:
            self.flow.select_child(focus_child)
            GLib.idle_add(focus_child.grab_focus)
        else:
            GLib.idle_add(self.flow.grab_focus)

    def make_card(self, path):
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        pic = Gtk.Picture()
        pic.set_size_request(CARD_W, CARD_H)
        pic.set_can_shrink(True)
        if hasattr(pic, "set_content_fit"):
            pic.set_content_fit(Gtk.ContentFit.COVER)
        pic.add_css_class("thumb")
        pic.set_overflow(Gtk.Overflow.HIDDEN)
        label = Gtk.Label(label=Path(path).stem)
        label.set_ellipsize(3)  # Pango.EllipsizeMode.END
        label.set_max_width_chars(28)
        box.append(pic)
        box.append(label)
        child = Gtk.FlowBoxChild()
        child.set_child(box)
        child.path = path
        child.pic = pic
        if path == self.current:
            child.add_css_class("current")
        return child

    def load_thumb(self, path, pic):
        if self._closed:
            return
        pix = make_thumb(path)
        if pix is not None and not self._closed:
            GLib.idle_add(self.set_thumb, pic, pix)

    def set_thumb(self, pic, pix):
        if not self._closed:
            pic.set_paintable(Gdk.Texture.new_for_pixbuf(pix))
        return GLib.SOURCE_REMOVE

    # ---- behaviour ---------------------------------------------------------
    def filter_func(self, child):
        q = self.search.get_text().strip().lower()
        return not q or q in Path(child.path).name.lower()

    def on_activated(self, flow, child):
        self.apply(child.path)

    def on_random(self, *_):
        def work():
            try:
                cli.pick_random(self.cfg)
            except SystemExit as e:
                print(e, file=sys.stderr)
                return
            GLib.idle_add(self.mark_current, cli.load_state().get("current"))
        threading.Thread(target=work, daemon=True).start()

    def apply(self, path):
        def work():
            try:
                cli.apply(path, self.cfg)
            except SystemExit as e:
                print(e, file=sys.stderr)
                return
            GLib.idle_add(self.mark_current, path)
        threading.Thread(target=work, daemon=True).start()

    def mark_current(self, path):
        child = self.flow.get_first_child()
        while child is not None:
            if getattr(child, "path", None) == path:
                child.add_css_class("current")
            else:
                child.remove_css_class("current")
            child = child.get_next_sibling()
        return GLib.SOURCE_REMOVE

    def on_key(self, ctrl, keyval, keycode, state):
        if keyval == Gdk.KEY_Escape:
            self.close()
            return True
        return False

    def on_close(self, *_):
        self._closed = True
        try:
            self.pool.shutdown(wait=False, cancel_futures=True)
        except TypeError:
            self.pool.shutdown(wait=False)
        return False


def run(cfg):
    app = Gtk.Application(application_id="dev.wally.Picker")

    def on_activate(app):
        prov = Gtk.CssProvider()
        try:
            prov.load_from_string(CSS)
        except AttributeError:
            prov.load_from_data(CSS.encode())
        Gtk.StyleContext.add_provider_for_display(
            Gdk.Display.get_default(), prov, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
        )
        win = app.props.active_window or Picker(app, cfg)
        win.present()

    app.connect("activate", on_activate)
    GLib.unix_signal_add(GLib.PRIORITY_DEFAULT, signal.SIGINT, app.quit)
    return app.run([sys.argv[0]])
