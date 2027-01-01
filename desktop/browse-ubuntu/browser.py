"""Smalt for Ubuntu. A GTK shell around the same broker, tabs and tiles as AppKit."""
import argparse
import json
import os
from pathlib import Path
import re
import sys
from math import ceil, isfinite, pi
import time
from urllib.parse import urlencode, urlsplit

import cairo
import gi
gi.require_version("Gtk", "3.0")
gi.require_version("Gdk", "3.0")
from gi.repository import Gdk, Gio, GLib, Gtk, Pango  # noqa: E402

from tiles import Canvas  # noqa: E402
from wire import Broker  # noqa: E402

def city_point(lat, lon, accuracy):
    if not (-90 <= lat <= 90 and -180 <= lon <= 180 and isfinite(accuracy) and accuracy > 0):
        return None
    return f"{lat:.1f}, {lon:.1f}, {max(25000, ceil(accuracy) + 8000)}"


def system_city(cancel, done):
    """Request one city estimate, only after a click. GeoClue is optional."""
    try:
        gi.require_version("Geoclue", "2.0")
        from gi.repository import Geoclue
    except (ImportError, ValueError):
        done(None)
        return

    def ready(_source, result, *_):
        point = None
        try:
            service = Geoclue.Simple.new_finish(result)
            try:
                location = service.get_location()
                if location and not cancel.is_cancelled():
                    fix = location.props
                    point = city_point(fix.latitude, fix.longitude, fix.accuracy)
            finally:
                client = service.get_client()
                if client:
                    client.call_stop(None, None, None)
        except GLib.Error:
            pass
        if not cancel.is_cancelled():
            done(point)

    try:
        Geoclue.Simple.new("smalt", Geoclue.AccuracyLevel.CITY, cancel, ready)
    except GLib.Error:
        done(None)


CTRL, SHIFT, ALT = (Gdk.ModifierType.CONTROL_MASK, Gdk.ModifierType.SHIFT_MASK,
                    Gdk.ModifierType.MOD1_MASK)
KEYS = {"Return": "Enter", "KP_Enter": "Enter", "BackSpace": "Backspace",
        "Page_Up": "PageUp", "Page_Down": "PageDown", "ISO_Left_Tab": "Tab",
        "space": " ", **{k: "Arrow" + k for k in ("Up", "Down", "Left", "Right")}}
DATA = Path(os.environ.get("SMALT_DATA") or Path(GLib.get_user_data_dir()) / "smalt")
CSS = b"""
headerbar.smalt { min-height: 38px; padding: 0 10px; background-image: none;
 background-color: @theme_bg_color; border-bottom: 1px solid alpha(@theme_fg_color, .16); }
headerbar.smalt button { border: none; box-shadow: none; border-radius: 7px;
 background: transparent; padding: 0 4px; min-width: 21px; min-height: 28px; }
headerbar.smalt button:hover { background-color: alpha(@theme_fg_color, .09); }
headerbar.smalt button:active { background-color: alpha(@theme_fg_color, .16); }
headerbar.smalt entry { font-size: 13px; min-height: 24px; padding: 0 9px;
 border: 2px solid transparent; border-radius: 8px; box-shadow: none;
 background: alpha(@theme_fg_color, .065); }
headerbar.smalt entry:focus { border-color: #479dff; background: @theme_base_color; }
headerbar.smalt button.dot { min-height: 10px; min-width: 10px; padding: 0;
 border-radius: 50%; border: 1px solid rgba(0,0,0,.09); }
#close { background: #ff6059; }
#minimize { background: #ffbd44; }
#maximize { background: #29c840; }
headerbar.smalt button.dot:hover { box-shadow: inset 0 0 0 3px rgba(0,0,0,.25); }
notebook, notebook > stack { border: none; }
notebook > header { padding: 0; background: alpha(@theme_fg_color,.09); }
notebook > header > tabs > tab { padding: 0 10px; min-height: 30px; font-size: 12px; }
notebook > header > tabs > tab:checked { background: @theme_bg_color; box-shadow: none; }
notebook > header > tabs button { min-height: 16px; min-width: 16px; padding: 1px; }
#hint { background: @theme_bg_color; color: @theme_fg_color; padding: 3px 7px;
 border-top-right-radius: 6px; font-size: 12px; }
#find { padding: 4px 10px; }
"""


def address(text):
    text = text.strip()
    if not text or text.startswith(("/", "~/", "./", "../")):
        return None
    if re.match(r"^(?:view-source:)?https?://", text, re.I):
        try:
            parsed = urlsplit(text.removeprefix("view-source:"))
            if parsed.hostname and not any(c.isspace() for c in parsed.netloc):
                return text
        except ValueError:
            pass
        return None
    if re.match(r"^[^\s/@.:?#]+(?:\.[^\s/@.:?#]+)*\.[^\s/@.:?#]{2,}(:\d+)?([/#?]|$)", text):
        return "https://" + text
    if re.match(r"^[\w+-]+:", text):
        return None
    return "https://duckduckgo.com/?" + urlencode({"q": text})


def modifiers(state):
    return "".join(c for flag, c in [(SHIFT, "s"), (CTRL, "c"), (ALT, "a")] if state & flag)


def button(icon, title, action):
    b = Gtk.Button.new_from_icon_name(icon, Gtk.IconSize.MENU)
    b.set_relief(Gtk.ReliefStyle.NONE)
    b.set_tooltip_text(title)
    b.get_accessible().set_name(title)
    b.set_focus_on_click(False)
    b.connect("clicked", lambda _: action())
    return b


class Symbol(Gtk.DrawingArea):
    """Thin, theme-aware toolbar strokes at native display resolution."""
    def __init__(self, name):
        super().__init__(width_request=18, height_request=18)
        self.name = name

    def change(self, name):
        if self.name != name:
            self.name = name
            self.queue_draw()

    def do_draw(self, cr):
        ctx = self.get_style_context()
        Gdk.cairo_set_source_rgba(cr, ctx.get_color(ctx.get_state()))
        cr.translate((self.get_allocated_width()-18)/2, (self.get_allocated_height()-18)/2)
        cr.set_line_width(1.45)
        cr.set_line_join(cairo.LINE_JOIN_ROUND)
        cr.set_line_cap(cairo.LINE_CAP_ROUND)

        def line(x, y, *points):
            cr.move_to(x, y)
            for a, b in zip(points[::2], points[1::2]):
                cr.line_to(a, b)
            cr.stroke()

        if self.name in ("back", "forward"):
            if self.name == "forward":
                cr.translate(18, 0)
                cr.scale(-1, 1)
            line(11.5, 3, 5.5, 9, 11.5, 15)
        elif self.name == "stop":
            line(4, 4, 14, 14)
            line(4, 14, 14, 4)
        elif self.name == "reload":
            cr.arc_negative(9, 9.5, 5.9, -.5*pi, -2.6*pi+.6)
            cr.stroke()
            line(9, 1, 12, 3.6, 9, 6.1)
        elif self.name == "downloads":
            cr.arc(9, 9, 7.25, 0, 2*pi)
            cr.stroke()
            line(9, 5, 9, 12)
            line(5.8, 9.3, 9, 12.5, 12.2, 9.3)
        elif self.name == "report":
            cr.move_to(5, 13)
            cr.curve_to(0, 10, 0, 2, 9, 2)
            cr.curve_to(19, 2, 19, 14, 9, 14)
            cr.line_to(4, 16)
            cr.close_path()
            cr.stroke()
            line(9, 5, 9, 8.5)
            line(9, 11, 9, 11)
        else:
            cr.move_to(9, 1.5)
            for x, y in [(11.2,6.1), (16.5,6.9), (12.6,10.6), (13.5,15.9), (9,13.5),
                         (4.5,15.9), (5.4,10.6), (1.5,6.9), (6.8,6.1)]:
                cr.line_to(x, y)
            cr.close_path()
            if self.name == "filled":
                cr.fill_preserve()
            cr.stroke()
        return False


def toolbar_button(symbol, title, action):
    b = Gtk.Button()
    b.symbol = Symbol(symbol)
    b.add(b.symbol)
    b.set_tooltip_text(title)
    b.get_accessible().set_name(title)
    b.set_focus_on_click(False)
    b.connect("clicked", lambda _: action())
    return b


def copy(text):
    Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_text(text, -1)


def popup(widget, items):
    menu = Gtk.Menu()
    for name, action in items:
        item = Gtk.MenuItem.new_with_label(name[:100])
        if action:
            item.connect("activate", lambda _, a=action: a())
        else:
            item.set_sensitive(False)
        menu.append(item)
    menu.attach_to_widget(widget)
    menu.show_all()
    menu.popup_at_widget(widget, Gdk.Gravity.SOUTH_EAST, Gdk.Gravity.NORTH_EAST, None)


class Tab(Gtk.Overlay):
    def __init__(self, window, ident):
        super().__init__()
        self.window, self.ident = window, ident
        self.url = self.title = ""
        self.loading = self.article = False
        self.gesture = 0
        self.document = 0
        self.history, self.index, self.base = [], -1, -1
        self.target = self.restore = None
        self.last = -1
        self.last_size = None
        self.hint = Gtk.Label(name="hint", halign=Gtk.Align.START, valign=Gtk.Align.END)
        self.hint.set_ellipsize(Pango.EllipsizeMode.END)
        self.canvas = Canvas()
        self.view = Gtk.EventBox(can_focus=True, visible_window=False, above_child=True)
        self.view.add(self.canvas)
        self.add(self.view)
        self.add_overlay(self.hint)
        self.set_overlay_pass_through(self.hint, True)
        self.hint.set_no_show_all(True)
        self.label = Gtk.Label(label="New Tab", max_width_chars=32, ellipsize=Pango.EllipsizeMode.END)
        self.view.add_events(Gdk.EventMask.BUTTON_PRESS_MASK | Gdk.EventMask.BUTTON_RELEASE_MASK |
                             Gdk.EventMask.POINTER_MOTION_MASK | Gdk.EventMask.SCROLL_MASK |
                             Gdk.EventMask.SMOOTH_SCROLL_MASK)
        self.view.connect("button-press-event", self.mouse, "d")
        self.view.connect("button-release-event", self.mouse, "u")
        self.view.connect("motion-notify-event", self.mouse, "m")
        self.view.connect("scroll-event", self.scroll)
        self.position = Gtk.Adjustment()
        self.bar = Gtk.Scrollbar(orientation=Gtk.Orientation.VERTICAL, adjustment=self.position,
                                 halign=Gtk.Align.END)
        self.bar.set_opacity(.65)
        self.bar.set_no_show_all(True)
        self.add_overlay(self.bar)
        self.position.connect("value-changed", self.scrolled)
        self.placing = False
        self.hide_bar = 0
        self.connect("destroy", self.clear_timer)
        self.view.connect("size-allocate", self.resize)
        self.view.connect("notify::scale-factor", self.resize)
        self.im = Gtk.IMMulticontext()
        self.im.connect("commit", lambda _, text: self.send("k" if len(text) == 1 else "t", text))
        self.view.connect("realize", lambda view: self.im.set_client_window(view.get_window()))
        self.view.connect("focus-in-event", lambda *_: self.im.focus_in())
        self.view.connect("focus-out-event", lambda *_: self.im.focus_out())
        self.send("h", 1)

    @property
    def frame(self):
        return self.canvas.frame

    def send(self, kind, *fields):
        self.window.app.broker.send(kind, self.ident, *fields)

    def resize(self, *_):
        w, h = self.view.get_allocated_width(), self.view.get_allocated_height()
        zoom = self.frame.zoom
        size = int(w / zoom), int(h / zoom), self.view.get_scale_factor() * zoom
        if min(w, h) > 1 and size != self.last_size:
            self.last_size = size
            self.send("r", *size)

    def zoom(self, by):
        self.frame.zoom = min(4, max(.4, self.frame.zoom * by)) if by else 1
        self.resize()

    def mouse(self, _, e, kind):
        x, y = e.x / self.frame.zoom, e.y / self.frame.zoom
        if kind == 'm':
            if e.x > self.view.get_allocated_width() - 12:
                self.scrollbar(reveal=True)
            self.send(kind, x, y)
        elif e.button in (8, 9):
            if kind == "d":
                self.step(-1 if e.button == 8 else 1)
        elif e.type in (Gdk.EventType.BUTTON_PRESS, Gdk.EventType.BUTTON_RELEASE):
            self.gesture = time.monotonic()
            self.view.grab_focus()
            self.send(kind, x, y, 1, e.button - 1, modifiers(e.state))
        return True

    def scroll(self, _, e):
        smooth, dx, dy = e.get_scroll_deltas()
        if not smooth:
            dx, dy = {Gdk.ScrollDirection.UP: (0, -1), Gdk.ScrollDirection.DOWN: (0, 1),
                      Gdk.ScrollDirection.LEFT: (-1, 0), Gdk.ScrollDirection.RIGHT: (1, 0)}[e.direction]
        if e.state & CTRL:
            if dy:
                self.zoom(1.1 if dy < 0 else 1/1.1)
        else:
            z = self.frame.zoom
            self.wheel(e.x/z, e.y/z, dx*48/z, dy*48/z)
        return True

    def wheel(self, x, y, dx, dy):
        f = self.frame
        direction = ("l" if dx < 0 else "r") if abs(dx) > abs(dy) else ("u" if dy < 0 else "d")
        for still, ways, (left, up, right, bottom) in f.zones:
            if (left <= x < right and up <= (y if still else y+f.top) < bottom
                    and ("a" in ways or direction in ways)):
                self.send("w", x, y, dx, dy)
                return
        if not f.locked:
            f.top = min(f.end, max(0, f.top + dy))
            self.tell()
            self.canvas.queue_draw()

    def clear_timer(self, *_):
        if self.hide_bar:
            GLib.source_remove(self.hide_bar)
            self.hide_bar = 0

    def scrollbar(self, reveal=False):
        f = self.frame
        self.placing = True
        self.position.configure(f.top, 0, f.high, 40, .875*f.height, f.height)
        self.placing = False
        if not f.end or f.locked:
            self.bar.hide()
        elif reveal:
            self.clear_timer()
            self.bar.show()
            def finished():
                if self.bar.get_state_flags() & (Gtk.StateFlags.PRELIGHT | Gtk.StateFlags.ACTIVE):
                    return True
                self.bar.hide()
                self.hide_bar = 0
                return False
            self.hide_bar = GLib.timeout_add(900, finished)

    def scrolled(self, adjustment):
        if not self.placing:
            self.frame.top = adjustment.get_value()
            self.tell()
            self.canvas.queue_draw()

    def tell(self):
        self.scrollbar(reveal=True)
        self.send("y", self.frame.top, self.frame.moves, 0,
                  (160 if self == self.window.current else 40) << 20)

    def key(self, e):
        self.gesture = time.monotonic()
        name = Gdk.keyval_name(e.keyval) or ""
        if name in KEYS or name in ("Tab", "Escape", "Delete", "Home", "End") or name.startswith("F"):
            self.send("k", KEYS.get(name, name), modifiers(e.state))
        elif e.state & CTRL:
            if name == "v":
                clipboard = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
                text = clipboard.wait_for_text()
                if text and len(text) < 1 << 20:
                    self.send("t", text)
            elif len(name) == 1:
                self.send("k", name.lower(), modifiers(e.state).replace("c", "m") if
                          name.lower() in "acxz" else modifiers(e.state))
        else:
            return self.im.filter_keypress(e)
        return True

    def status(self, value):
        self.hint.set_text(value[:256])
        self.hint.set_visible(bool(value))

    def go(self, url, target=None, ticket=0):
        if not url:
            return
        self.resize()
        if not ticket:
            self.gesture = time.monotonic()
        self.target = target
        self.restore = None
        self.send("o", url, ticket)
        if self == self.window.current:
            self.view.grab_focus()

    def reload(self):
        if self.loading:
            self.send("X")
        elif self.url:
            self.go(self.url, self.index)

    def step(self, by):
        to = self.index + by
        if 0 <= to < len(self.history):
            if self.base <= to <= self.last:
                self.send("V", by)
            else:
                self.go(self.history[to][0], to)

    def arrived(self, url):
        if self.index >= 0:
            self.history[self.index][1] = self.frame.top
        if self.target is None or self.target < 0:
            self.history = self.history[:self.index+1][-499:] + [[url, 0]]
            self.index = len(self.history) - 1
        else:
            self.index = self.target
            self.history[self.index][0] = url
            self.restore = self.history[self.index][1]
        self.base = self.last = self.index
        self.url, self.title = url, ""
        self.target = None
        self.window.app.visit(self)

    def requested(self):
        # A page cannot keep opening tabs or overwrite the system clipboard
        # without another user action in this tab.
        if self != self.window.current or time.monotonic() - self.gesture > 2:
            return False
        self.gesture = 0
        return True

    def hear(self, kind, fields):
        if kind in ("i", "g", "f"):
            old_top = self.frame.top
            self.frame.receive(kind, fields)
            if kind == "f":
                self.scrollbar(reveal=self.frame.top != old_top)
            if kind == "f" and self.restore is not None:
                self.frame.top = min(self.frame.end, self.restore)
                if self.frame.end >= self.restore or not self.loading:
                    self.restore = None
                self.tell()
            self.canvas.queue_draw()
            return
        def text(n):
            return fields[n].decode(errors="replace").replace("\0", "") if n < len(fields) else ""
        value = text(0)
        if kind == "E" and value in ("location-stop", "location-share"):
            if text(1) != "1":
                self.status("Check the coordinates and the site's location policy")
            else:
                self.status("Location sharing stopped" if value == "location-stop" else "Location shared with this page")
        elif kind == "N":
            self.loading = True
            self.status("Opening " + (urlsplit(value).hostname or value))
            if self.target is None and text(1) == "1":
                self.target = self.index
        elif kind == "D":
            self.document += 1
            self.gesture = 0
            self.frame.plan = None
            self.frame.next.clear()
            self.frame.queued = 0
            self.bar.hide()
            self.article = text(2) == "1"
            if text(2) in ("", "0"):
                self.arrived(value)
        elif kind == "T":
            if not self.article:
                self.title = value[:1024]
                self.window.app.visit(self)
        elif kind == "U" and self.index >= 0:
            pos, count = int(text(1)), int(text(2))
            if 0 <= pos <= count <= 10000:
                to = self.base + pos
                if pos == count and (to >= len(self.history) or self.history[to][0] != value):
                    self.history = self.history[:min(self.index+1, to)]
                start = len(self.history)
                while len(self.history) <= to:
                    self.history.append([text(3 + len(self.history)-start) or value, 0])
                self.index, self.last = to, self.base + count
                self.history[to][0] = self.url = value
                self.window.app.visit(self)
        elif kind == "L":
            self.loading = value == "1"
            if not self.loading:
                self.status("")
        elif kind == "Z":
            self.loading = False
            self.status(value or "This page stopped responding")
        elif kind in ("C", "~"):
            if not self.loading:
                self.status(text(1))
            if kind == "C" and self.view.get_window() and self == self.window.current:
                name = ("default", "pointer", "text")[min(2, max(0, int(value)))]
                self.view.get_window().set_cursor(Gdk.Cursor.new_from_name(self.get_display(), name))
            return
        elif kind == "V":
            if value == "reload":
                self.go(self.url, self.index)
            else:
                left = int(text(1))
                self.step((self.base if left < 0 else self.last) + left - self.index)
        elif kind == "P" and self.requested():
            self.window.add_tab(text(1), ticket=value, behind=text(2) == "behind")
        elif kind == "n" and self == self.window.current:
            self.window.count.set_text(value + " of " + text(1) if text(1) != "0" else "Not found")
        elif kind == "B" and self.requested():
            copy(value)
        elif kind == "A":
            if self == self.window.current:
                self.window.ask(self, value, text(1), text(2))
            elif value != "alert":
                self.send("z", 0, "")
        elif kind == "O" and self == self.window.current:
            popup(self, [(text(i+2), lambda node=text(i): self.send("p", node))
                         for i in range(0, len(fields)-2, 3)])
        elif kind == "w" and len(fields) >= 4:
            self.loading = False
            if self.requested():
                self.window.save(text(1), fields[3])
            else:
                self.status("A download was held back")
        elif kind == "W":
            self.status("This download requires a separate network request.")
        else:
            return
        self.label.set_text(self.title or self.url or "New Tab")
        if self == self.window.current:
            self.window.refresh()


class Window(Gtk.Window):
    def __init__(self, app):
        super().__init__(title="Smalt", default_width=1280, default_height=860)
        self.app = app
        self.current = None
        self.full = False
        app.windows.add(self)
        self.set_size_request(460, 300)
        icon = Path(__file__).with_name("smalt.svg")
        if icon.exists():
            self.set_icon_from_file(str(icon))
        self.connect("destroy", self.closed)
        self.connect("key-press-event", self.key)

        header = Gtk.HeaderBar()
        header.get_style_context().add_class("smalt")
        self.set_titlebar(header)
        row = Gtk.Box(spacing=7, valign=Gtk.Align.CENTER)
        header.pack_start(row)
        for name, action in [("close", self.close), ("minimize", self.iconify),
                             ("maximize", self.toggle_maximized)]:
            dot = Gtk.Button(name=name, valign=Gtk.Align.CENTER, can_focus=False)
            dot.get_style_context().add_class("dot")
            dot.set_tooltip_text(name.title())
            dot.get_accessible().set_name(name.title())
            dot.connect("clicked", lambda _, fn=action: fn())
            row.add(dot)
        self.back = toolbar_button("back", "Back", lambda: self.current.step(-1))
        self.forward = toolbar_button("forward", "Forward", lambda: self.current.step(1))
        self.reload = toolbar_button("reload", "Reload", lambda: self.current.reload())
        self.star = toolbar_button("star", "Bookmark This Page", self.bookmark)
        self.saved = toolbar_button("downloads", "Downloads", self.downloads)
        self.report = toolbar_button("report", "Report a Problem", self.report_page)
        self.back.set_margin_start(10)
        for b in (self.back, self.forward, self.reload):
            header.pack_start(b)
        for b in (self.report, self.saved, self.star):
            header.pack_end(b)
        self.entry = Gtk.Entry(placeholder_text="Search or enter an address", hexpand=True)
        self.entry.set_max_length(8192)
        self.entry.connect("activate", self.open_address)
        self.entry.connect("populate-popup", self.page_actions)
        self.entry.connect("button-press-event", self.click_address)
        self.entry.connect("focus-out-event", self.leave_entry)
        self.suggestions = Gtk.ListStore(str)
        completion = Gtk.EntryCompletion(text_column=0, minimum_key_length=2)
        completion.set_model(self.suggestions)
        completion.set_match_func(lambda c, key, it: key in self.suggestions[it][0].lower())
        completion.connect("match-selected", self.selected)
        self.entry.set_completion(completion)
        header.set_custom_title(self.entry)

        body = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.add(body)
        self.findbar = Gtk.Box(name="find", spacing=6, halign=Gtk.Align.END)
        self.find = Gtk.SearchEntry(placeholder_text="Find in page")
        self.count = Gtk.Label()
        self.find.connect("search-changed", lambda _: self.look(0))
        self.find.connect("activate", lambda _: self.look(1))
        for w in (self.find, self.count, button("go-up-symbolic", "Previous", lambda: self.look(-1)),
                  button("go-down-symbolic", "Next", lambda: self.look(1)),
                  button("window-close-symbolic", "Done", self.hide_find)):
            self.findbar.add(w)
        body.pack_start(self.findbar, False, False, 0)
        self.tabs = Gtk.Notebook(scrollable=True, show_border=False)
        self.tabs.connect("switch-page", self.select)
        plus = button("list-add-symbolic", "New Tab", self.add_tab)
        self.tabs.set_action_widget(plus, Gtk.PackType.END)
        plus.show()
        body.pack_start(self.tabs, True, True, 0)
        self.show_all()
        self.findbar.hide()

    def toggle_maximized(self):
        self.unmaximize() if self.is_maximized() else self.maximize()

    def add_tab(self, url=None, ticket=0, behind=False):
        self.app.serial += 1
        tab = Tab(self, self.app.serial)
        self.app.tabs[tab.ident] = tab
        label = Gtk.Box(spacing=4)
        label.pack_start(tab.label, True, True, 0)
        label.add(button("window-close-symbolic", "Close Tab", lambda: self.close_tab(tab)))
        label.show_all()
        tab.show_all()
        index = self.tabs.append_page(tab, label)
        self.tabs.set_tab_reorderable(tab, True)
        self.tabs.child_set_property(tab, "tab-expand", True)
        self.tabs.set_show_tabs(index > 0)
        if not behind:
            self.tabs.set_current_page(index)
        tab.send("Q", int(tab != self.current))
        if url:
            tab.go(url, ticket=ticket)
        elif not behind:
            self.location()
        return tab

    def select(self, _, tab, index):
        if self.current:
            if self.findbar.get_visible():
                self.hide_find()
            self.current.send("Q", 1)
        self.current = tab
        tab.send("Q", 0)
        self.hide_find()
        self.entry.set_text(tab.url)
        self.refresh()

    def close_tab(self, tab):
        if self.tabs.get_n_pages() == 1:
            self.close()
            return
        self.app.drop(tab)
        self.tabs.remove_page(self.tabs.page_num(tab))
        self.tabs.set_show_tabs(self.tabs.get_n_pages() > 1)

    def closed(self, _):
        for tab in self.tabs.get_children():
            self.app.drop(tab)
        self.app.windows.discard(self)
        if not self.app.windows:
            Gtk.main_quit()

    def update_suggestions(self):
        self.suggestions.clear()
        for url in dict.fromkeys([*self.app.marks, *reversed(self.app.history)]):
            self.suggestions.append((url,))

    def selected(self, _, model, it):
        self.current.go(model[it][0])
        return True

    def page_actions(self, _, menu):
        tab = self.current
        if not tab or tab.article or not tab.url.startswith("https://"):
            return
        item = Gtk.MenuItem(label="Location for This Page…")
        item.connect("activate", lambda *_: self.share_location(tab))
        menu.append(item)
        item.show()

    def share_location(self, tab):
        if tab is not self.current or tab.loading or tab.article:
            return
        url = urlsplit(tab.url)
        if url.scheme != "https" or not url.hostname:
            return
        host = f"[{url.hostname}]" if ":" in url.hostname else url.hostname
        site = "https://" + host + (f":{url.port}" if url.port not in (443, None) else "")
        document = tab.document
        dlg = Gtk.MessageDialog(transient_for=self, modal=True, text="Location for " + site)
        dlg.format_secondary_text("Share only with this page until it closes or reloads. Enter latitude, longitude and an optional radius in metres (default 10000).")
        field = Gtk.Entry(placeholder_text="51.5, -0.12, 5000")
        dlg.get_content_area().add(field)
        dlg.add_buttons("Stop Sharing", Gtk.ResponseType.REJECT, "Cancel", Gtk.ResponseType.CANCEL, "Share", Gtk.ResponseType.OK)
        locate = Gtk.Button(label="Use System Location…")
        dlg.get_content_area().add(locate)
        pending = None
        timer = None

        def cancel(*_):
            nonlocal pending, timer
            if timer is not None:
                GLib.source_remove(timer)
                timer = None
            if pending is not None:
                request, pending = pending, None
                request.cancel()

        def request_city(button):
            nonlocal pending, timer
            cancel()
            request = pending = Gio.Cancellable()
            button.set_sensitive(False)
            before = field.get_text()

            def finish(point):
                nonlocal timer
                if pending is not request:
                    return
                cancel()
                button.set_sensitive(True)
                if tab is not self.current or tab.document != document or tab.loading:
                    dlg.destroy()
                elif field.get_text() == before:
                    if point:
                        field.set_text(point)
                        dlg.format_secondary_text("Approximate location. Check the coordinates and radius in metres before sharing.")
                    else:
                        dlg.format_secondary_text("System location unavailable. Enter coordinates manually or try again.")

            def expired():
                nonlocal timer
                timer = None
                finish(None)
                return False

            timer = GLib.timeout_add_seconds(20, expired)
            system_city(request, finish)

        locate.connect("clicked", request_city)
        dlg.connect("destroy", cancel)
        def respond(d, response):
            text = field.get_text().strip()
            d.destroy()
            if tab is not self.current or tab.document != document or tab.loading:
                return
            if response == Gtk.ResponseType.REJECT:
                tab.send("?", "location-stop", site, "")
            elif response == Gtk.ResponseType.OK and text:
                tab.send("?", "location-share", site, text)
        dlg.connect("response", respond)
        dlg.show_all()
        field.grab_focus()

    def click_address(self, entry, event):
        if event.button == 1 and not entry.is_focus() and not event.state & Gdk.ModifierType.SHIFT_MASK:
            self.location()
            return True
        return False

    def location(self):
        self.update_suggestions()
        self.entry.grab_focus()
        self.entry.select_region(0, -1)

    def open_address(self, entry):
        url = address(entry.get_text())
        if url:
            self.current.go(url)
        else:
            self.current.status("Enter a web address or search term")

    def leave_entry(self, *_):
        if self.current:
            self.entry.set_text(self.current.url)

    def refresh(self):
        t = self.current
        self.set_title((t.title or t.url or "Smalt") + (" — Private" if self.app.private else ""))
        if not self.entry.is_focus():
            self.entry.set_text(t.url)
        self.back.set_sensitive(t.index > 0)
        self.forward.set_sensitive(t.index+1 < len(t.history))
        self.reload.set_sensitive(t.loading or bool(t.url))
        self.star.set_sensitive(bool(t.url))
        self.report.set_sensitive(bool(t.url))
        self.reload.symbol.change("stop" if t.loading else "reload")
        self.reload.set_tooltip_text("Stop" if t.loading else "Reload")
        self.star.symbol.change("filled" if t.url in self.app.marks else "star")

    def bookmark(self):
        t = self.current
        if not t.url:
            return
        if t.url in self.app.marks:
            del self.app.marks[t.url]
        else:
            self.app.marks[t.url] = t.title
        self.app.store()
        self.refresh()

    def list_pages(self, marks):
        pages = self.app.marks if marks else self.app.history
        items = [(title or url, lambda u=url: self.current.go(u))
                 for url, title in reversed(pages.items())]
        popup(self.star, items or [("No bookmarks" if marks else "No history", None)])

    def downloads(self):
        folder = GLib.get_user_special_dir(GLib.UserDirectory.DIRECTORY_DOWNLOAD) or str(Path.home())
        Gtk.show_uri_on_window(self, Path(folder).as_uri(), Gdk.CURRENT_TIME)

    def save(self, name, data):
        chooser = Gtk.FileChooserDialog(title="Save As", transient_for=self,
                                        action=Gtk.FileChooserAction.SAVE)
        chooser.add_buttons("Cancel", Gtk.ResponseType.CANCEL, "Save", Gtk.ResponseType.OK)
        chooser.set_do_overwrite_confirmation(True)
        chooser.set_current_name(Path(name or "Download").name)
        if chooser.run() == Gtk.ResponseType.OK:
            try:
                Path(chooser.get_filename()).write_bytes(data)
            except OSError as e:
                self.current.status(str(e))
        chooser.destroy()

    def report_page(self):
        t = self.current
        info = {"url": t.url, "title": t.title, "viewport": t.last_size,
                "compositor": t.canvas.renderer, "tiles": len(t.frame.tiles)}
        self.save("Smalt report.json", json.dumps(info, ensure_ascii=False, indent=2).encode())

    def ask(self, tab, kind, message, default):
        dlg = Gtk.MessageDialog(transient_for=self, modal=True, text=tab.url[:180],
                                buttons=Gtk.ButtonsType.OK if kind == "alert" else Gtk.ButtonsType.OK_CANCEL)
        dlg.format_secondary_text(message[:2000])
        field = Gtk.Entry(text=default[:2000])
        if kind == "prompt":
            dlg.get_content_area().add(field)
            field.show()
        document = tab.document
        def respond(d, response):
            if kind != "alert" and tab.ident in self.app.tabs and document == tab.document:
                tab.send("z", int(response == Gtk.ResponseType.OK), field.get_text())
            d.destroy()
        dlg.connect("response", respond)
        dlg.show()

    def look(self, by):
        if self.current:
            self.current.send("n", self.find.get_text(), by)

    def hide_find(self):
        if self.findbar.get_visible():
            self.findbar.hide()
            self.current.send("n", "", 0)
        self.current.view.grab_focus()

    def key(self, _, e):
        t = self.current
        name = Gdk.keyval_name(e.keyval) or ""
        key = name.lower()
        shift = bool(e.state & SHIFT)
        if key == "f11":
            self.full = not self.full
            self.fullscreen() if self.full else self.unfullscreen()
        elif key == "escape" and self.findbar.get_visible():
            self.hide_find()
        elif key == "escape" and self.entry.is_focus():
            self.entry.set_text(t.url)
            t.view.grab_focus()
        elif key == "f5":
            t.go(t.url, t.index)
        elif e.state & ALT and key in ("left", "right"):
            t.step(-1 if key == "left" else 1)
        elif e.state & CTRL:
            if key == "l":
                self.location()
            elif key == "n":
                if shift:
                    from subprocess import Popen
                    Popen([str(Path(__file__).with_name("smalt")), "--private"])
                else:
                    Window(self.app).add_tab()
            elif key == "t":
                self.add_tab(self.app.closed.pop() if shift and self.app.closed else None)
            elif key == "w":
                self.close_tab(t)
            elif key == "q":
                for window in list(self.app.windows):
                    window.close()
            elif key == "f":
                self.findbar.show()
                self.find.grab_focus()
            elif key == "g":
                self.look(-1 if shift else 1)
            elif key == "r" and shift:
                t.send("|") if t.article else t.send("~", t.url)
            elif key == "r":
                t.go(t.url, t.index)
            elif key == "period":
                t.send("X")
            elif key == "u" and t.url.startswith("https://"):
                self.add_tab("view-source:" + t.url)
            elif key == "d":
                self.bookmark()
            elif key in ("b", "y", "h"):
                self.list_pages(key == "b")
            elif key == "j":
                self.downloads()
            elif key == "i" and shift:
                self.report_page()
            elif key == "c" and shift:
                copy(t.url)
            elif key in ("plus", "equal", "minus", "0"):
                t.zoom(0 if key == "0" else 1/1.1 if key == "minus" else 1.1)
            elif key in ("tab", "iso_left_tab"):
                self.tabs.set_current_page((self.tabs.get_current_page() + (-1 if shift else 1))
                                           % self.tabs.get_n_pages())
            elif key in ("bracketleft", "bracketright"):
                t.step(-1 if key == "bracketleft" else 1)
            else:
                return t.view.is_focus() and t.key(e)
        else:
            return t.view.is_focus() and t.key(e)
        return True


class Browser:
    def __init__(self, private):
        self.serial = 0
        self.tabs = {}
        self.windows = set()
        self.private = private
        self.closed = []
        self.history, self.marks = {}, {}
        if not private:
            try:
                doc = json.loads((DATA / "library.json").read_text())
                self.history, self.marks = doc["history"], doc["bookmarks"]
            except (OSError, ValueError, KeyError):
                pass
        self.broker = Broker(self.hear, None if private else DATA / "Sites")

    def store(self):
        if not self.private:
            temp = DATA / ("library-%d.tmp" % os.getpid())
            temp.write_text(json.dumps({"bookmarks": self.marks, "history": self.history}))
            temp.replace(DATA / "library.json")

    def visit(self, tab):
        if tab.url:
            self.history.pop(tab.url, None)
            self.history[tab.url] = tab.title
            if len(self.history) > 500:
                del self.history[next(iter(self.history))]

    def drop(self, tab):
        if tab.url:
            self.closed = self.closed[-24:] + [tab.url]
        tab.send("x")
        self.tabs.pop(tab.ident, None)

    def hear(self, kind, ident, fields):
        if ident == 0 and kind == "Z":
            for tab in self.tabs.values():
                tab.hear(kind, fields)
        elif ident in self.tabs:
            try:
                self.tabs[ident].hear(kind, fields)
            except (ValueError, TypeError, IndexError, KeyError, OverflowError):
                self.tabs[ident].status("The engine sent an invalid page update")


def main():
    parser = argparse.ArgumentParser(description="Smalt for Ubuntu")
    parser.add_argument("url", nargs="?")
    parser.add_argument("--private", action="store_true")
    parser.add_argument("--screenshot", metavar="FILE", help="Save a PNG after loading and exit")
    args = parser.parse_args()
    GLib.set_prgname("Smalt")
    GLib.set_application_name("Smalt")
    Gtk.init([])
    if args.private:
        Gtk.Settings.get_default().set_property("gtk-application-prefer-dark-theme", True)
    css = Gtk.CssProvider()
    css.load_from_data(CSS)
    Gtk.StyleContext.add_provider_for_screen(Gdk.Screen.get_default(), css, 800)
    app = Browser(args.private)
    try:
        window = Window(app)
        tab = window.add_tab(address(args.url) if args.url else None)
        result = 0
        if args.screenshot:
            started = time.monotonic()
            shown = None
            def capture():
                nonlocal result, shown
                now = time.monotonic()
                if args.url and (tab.frame.plan is None or tab.loading):
                    if now - started < 30:
                        return True
                    print("Page timed out:", tab.hint.get_text(), file=sys.stderr)
                    result = 1
                elif shown is None or now-shown < .5:
                    shown = shown or now
                    return True
                image = cairo.ImageSurface(cairo.FORMAT_ARGB32, window.get_allocated_width(),
                                           window.get_allocated_height())
                window.draw(cairo.Context(image))
                image.write_to_png(args.screenshot)
                print(tab.title, len(tab.frame.tiles), "tiles,", tab.canvas.renderer)
                window.close()
                return False
            GLib.timeout_add(100, capture)
        Gtk.main()
        app.store()
        return result
    finally:
        app.broker.close()
