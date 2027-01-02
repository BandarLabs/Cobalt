"""Keep the current plan visible until the replacement tiles arrive."""
import ctypes as ffi
from dataclasses import dataclass
from math import isfinite
import os
from pathlib import Path
import sys
import weakref

import cairo
from gi.repository import Gtk, GLib


def numbers(text, count, sep=","):
    values = tuple(float(v) for v in text.split(sep))
    if len(values) != count or not all(isfinite(x) and abs(x) <= 1e8 for x in values):
        raise ValueError("Invalid geometry")
    return values


def places(text):
    return [tuple(map(int, part.split(":"))) for part in text.split()]


def shift(way, top, height):
    if way == 'screen':
        return 0, top
    if way.startswith("moved:"):
        return numbers(way[6:], 2)
    dy = 0
    if way.startswith("stick:"):
        for item in way[6:].split(";")[:200]:
            start, end, low, high = item.split(",")
            low, high = numbers(low + "," + high, 2)
            down = min(top - numbers(start, 1)[0], high) if start != "-" else 0
            up = max(top + height - numbers(end, 1)[0], low) if end != "-" else 0
            dy += down if down > 0 else min(up, 0)
    return 0, dy


@dataclass(eq=False)
class Tile:
    pixels: object
    color: tuple
    rect: tuple
    part: bool

    @classmethod
    def decode(cls, fields):
        plan, sheet, row, x, y, w, h = map(int, fields[:7])
        style, data = fields[7:]
        if not (0 <= sheet < 100000 and 0 <= row < 100000 and row * 512 <= y < (row + 1) * 512
                and 0 <= x < 20000 and 1 <= w <= 20000 and 1 <= h <= 512):
            raise ValueError("Invalid tile bounds")
        surface, color = None, None
        if style == b"flat" and len(data) == 3:
            color = tuple(c / 255 for c in data) + (1,)
        elif style != b"none":
            stride = {b"rgb": 3, b"rgba": 4, b"part": 3, b"part with holes": 4}[style]
            if len(data) != w * h * stride:
                raise ValueError("Invalid pixel buffer")
            # Tiles are already premultiplied, in RGB(A) byte order. Cairo and
            # desktop GL share one little-endian BGRA buffer on x86_64.
            pixels = bytearray(w * h * 4)
            pixels[0::4] = data[2::stride]
            pixels[1::4] = data[1::stride]
            pixels[2::4] = data[0::stride]
            pixels[3::4] = data[3::4] if stride == 4 else b"\xff" * (w * h)
            surface = cairo.ImageSurface.create_for_data(pixels, cairo.FORMAT_ARGB32, w, h)
        return plan, (sheet, row), cls(surface, color, (x, y, w, h), style.startswith(b"part"))

    @property
    def size(self):
        return self.rect[2] * self.rect[3] * 4 if self.pixels else 0

    def patch(self, part):
        x, y, w, h = part.rect
        left, top, width, height = self.rect
        if not (self.pixels and left <= x <= left + width - w and top <= y <= top + height - h):
            return
        cr = cairo.Context(self.pixels)
        cr.set_operator(cairo.OPERATOR_SOURCE)
        cr.set_source_surface(part.pixels, x-left, y-top)
        cr.rectangle(x-left, y-top, w, h)
        cr.fill()


class Frame:
    def __init__(self):
        self.scale = 1
        self.zoom = 1
        self.top = self.height = self.high = self.moves = 0
        self.locked = False
        self.plan = None
        self.ground = (1, 1, 1)
        self.sheets, self.zones, self.marks = [], [], []
        self.tiles, self.next = {}, []
        self.used = self.queued = 0

    def drop(self, key):
        tile = self.tiles.pop(key, None)
        if tile:
            self.used -= tile.size

    def put(self, key, tile):
        if tile.part:
            if key in self.tiles:
                whole = self.tiles[key]
                whole.patch(tile)
                # A new identity invalidates the cached texture.
                self.tiles[key] = Tile(whole.pixels, whole.color, whole.rect, False)
        else:
            self.drop(key)
            if self.used + tile.size <= 400 << 20 and len(self.tiles) < 20000:
                self.tiles[key] = tile
                self.used += tile.size

    def receive(self, kind, fields):
        if kind == 'i':
            plan, key, tile = Tile.decode(fields)
            if plan == self.plan:
                self.put(key, tile)
            elif len(self.next) < 2000 and self.queued + tile.size <= 200 << 20:
                self.next.append((plan, key, tile))
                self.queued += tile.size
            return
        if kind == 'g':
            for key in places(fields[0].decode()):
                self.drop(key)
            return
        if len(fields) != 14:
            raise ValueError("Invalid plan")
        f = [v.decode() for v in fields]
        height, high, scale = map(float, f[2:5])
        if not (1 <= height <= 20000 and 0 <= high <= 20000000 and .1 <= scale <= 16):
            raise ValueError("Invalid scale or height")
        if self.plan is None:
            self.tiles.clear()
            self.top = self.used = 0
        self.height, self.high, self.scale = height, high, scale
        self.plan, self.moves = int(f[0]), int(f[6])
        self.ground = tuple(c / 255 for c in numbers(f[5], 3))
        if f[7]:
            how, amount = f[7].split()
            self.top = (0 if how == "to" else self.top) + float(amount)
        self.top = min(max(0, self.top), self.end)
        self.locked = f[8] == "1"
        self.sheets = []
        for line in f[9].splitlines()[:200]:
            ident, way, *clip = line.split()
            shift(way, self.top, self.height)  # Validate before entering GTK's render callback.
            self.sheets.append((int(ident), way, numbers(clip[0], 4) if clip else None))
        self.zones, self.marks = [], []
        for line in f[10].splitlines()[:400]:
            still, ways, rect = line.split(maxsplit=2)
            self.zones.append((still == "s", ways, numbers(rect, 4, " ")))
        for line in f[12].splitlines()[:3000]:
            still, rect = line.split(maxsplit=1)
            self.marks.append((still == "s", numbers(rect, 4, " ")))
        valid = {s[0] for s in self.sheets}
        for key in list(self.tiles):
            if key[0] not in valid:
                self.drop(key)
        for key in places(f[11]):
            self.drop(key)
        for plan, key, tile in self.next:
            if plan == self.plan and key[0] in valid:
                self.put(key, tile)
        self.next.clear()
        self.queued = 0

    @property
    def end(self):
        return max(0, self.high - self.height)

    def draw(self, target, width, height, dots):
        unit = dots * self.zoom
        full = (0, 0, width, height)
        size = unit / self.scale
        for ident, way, clip in self.sheets:
            dx, dy = shift(way, self.top, self.height)
            left, top = round(dx * unit), round((dy - self.top) * unit)
            bounds = full
            if clip:
                x1, y1, x2, y2 = clip
                bounds = (round(x1*unit), round((y1-self.top)*unit),
                          round((x2-x1)*unit), round((y2-y1)*unit))
            target.clip(*bounds)
            start = max(0, int(-top / size / 512))
            stop = min(100000, int((height-top) / size / 512) + 1)
            for row in range(start, stop):
                tile = self.tiles.get((ident, row))
                if tile and (tile.pixels or tile.color):
                    x, y, w, h = tile.rect
                    target.paint(left + x*size, top + y*size, w*size, h*size, tile, tile.color)
        target.clip(*full)
        for still, (x, y, w, h) in self.marks:
            target.paint(x*unit, (y if still else y-self.top)*unit, w*unit, h*unit,
                         None, (.17, .5, 1, .32))


class Software:
    def __init__(self, cr):
        self.cr = cr

    def clip(self, x, y, w, h):
        self.cr.restore()
        self.cr.save()
        self.cr.rectangle(x, y, w, h)
        self.cr.clip()

    def paint(self, x, y, w, h, tile, color):
        cr = self.cr
        if color:
            cr.set_source_rgba(*color)
            cr.rectangle(x, y, w, h)
            cr.fill()
        else:
            cr.save()
            cr.translate(x, y)
            cr.scale(w/tile.rect[2], h/tile.rect[3])
            cr.set_source_surface(tile.pixels, 0, 0)
            cr.get_source().set_extend(cairo.EXTEND_PAD)
            cr.rectangle(0, 0, *tile.rect[2:])
            cr.fill()
            cr.restore()


def library():
    lib = ffi.CDLL(str(Path(__file__).with_name("tiles_gl.so")))
    ptr, i, u, f = ffi.c_void_p, ffi.c_int, ffi.c_uint, ffi.c_float
    for name, result, args in [
            ("create", ptr, []), ("renderer", ffi.c_char_p, []), ("destroy", None, [ptr]),
            ("begin", None, [ptr, i, i, f, f, f]), ("clip", None, [i]*4),
            ("upload", u, [i, i, ptr]), ("release", None, [u]),
            ("paint", None, [ptr, u] + [f]*8), ("end", None, [])]:
        fn = getattr(lib, "smalt_" + name)
        fn.argtypes, fn.restype = args, result
    return lib


class Canvas(Gtk.Stack):
    """A GL texture per visible tile. Software uses the same plan and pixels."""
    def __init__(self):
        super().__init__()
        self.frame = Frame()
        self.cpu = Gtk.DrawingArea()
        self.cpu.connect("draw", self.draw_pixels)
        self.add(self.cpu)
        self.renderer = "Cairo"
        self.gl = None
        self.context = None
        self.cache = {}
        if os.environ.get("SMALT_SOFTWARE") != "1":
            try:
                self.lib = library()
            except OSError:
                return
            self.gl = Gtk.GLArea()
            self.gl.set_required_version(3, 2)
            self.gl.connect("realize", self.start_gl)
            self.gl.connect("unrealize", self.stop_gl)
            self.gl.connect("render", self.render)
            self.add(self.gl)
            self.gl.show()
            self.set_visible_child(self.gl)

    def draw_pixels(self, widget, cr):
        cr.set_source_rgb(*self.frame.ground)
        cr.paint()
        dots = self.get_scale_factor()
        cr.save()
        cr.scale(1/dots, 1/dots)
        cr.save()
        self.frame.draw(Software(cr), self.get_allocated_width()*dots,
                        self.get_allocated_height()*dots, dots)
        cr.restore()
        cr.restore()

    def start_gl(self, area):
        area.make_current()
        if area.get_error() is None:
            self.context = self.lib.smalt_create()
        if not self.context:
            GLib.idle_add(self.fallback)
        else:
            self.renderer = self.lib.smalt_renderer().decode(errors="replace")
            if os.environ.get("SMALT_GRAPHICS_INFO"):
                print("Smalt compositor:", self.renderer, file=sys.stderr)

    def fallback(self):
        self.renderer = "Cairo"
        self.set_visible_child(self.cpu)

    def stop_gl(self, area):
        if self.context:
            area.make_current()
            if area.get_error() is None:
                for texture in self.cache.values():
                    self.lib.smalt_release(texture)
                self.lib.smalt_destroy(self.context)
            self.context = None
            self.cache.clear()

    def render(self, area, context):
        if not self.context:
            return True
        dots = self.get_scale_factor()
        self.width = max(1, area.get_allocated_width()*dots)
        self.height = max(1, area.get_allocated_height()*dots)
        self.lib.smalt_begin(self.context, self.width, self.height, *self.frame.ground)
        self.used = {}
        try:
            self.frame.draw(self, self.width, self.height, dots)
        finally:
            self.lib.smalt_end()
            for key in self.cache.keys() - self.used.keys():
                self.lib.smalt_release(self.cache[key])
            self.cache = self.used
        return True

    def clip(self, x, y, w, h):
        self.lib.smalt_clip(x, self.height-y-h, max(0, w), max(0, h))

    def paint(self, x, y, w, h, tile, color):
        texture = 0
        if tile and tile.pixels:
            key = weakref.ref(tile)
            texture = self.cache.get(key) or self.used.get(key)
            if not texture:
                pixels = tile.pixels.get_data()
                address = ffi.addressof(ffi.c_byte.from_buffer(pixels))
                texture = self.lib.smalt_upload(*tile.rect[2:], address)
                if not texture:
                    GLib.idle_add(self.fallback)
                    return
            self.used[key] = texture
        self.lib.smalt_paint(self.context, texture, 2*x/self.width-1, 1-2*y/self.height,
                             2*w/self.width, -2*h/self.height, *(color or (0, 0, 0, 0)))
