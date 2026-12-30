"""Run in an isolated Xvfb display. Set SMALT_UI_TESTS=1 for the live HTTPS case."""
from io import BytesIO
import os
import struct
import time
import unittest
from unittest.mock import patch

from browser import Browser, Window, Gtk, GLib, Gdk, address, city_point
from tiles import Frame, Tile, shift
from wire import read, pack


class ProtocolTests(unittest.TestCase):
    def test_city_point(self):
        self.assertEqual(city_point(-33.867, 151.213, 700), "-33.9, 151.2, 25000")
        self.assertEqual(city_point(0, 1, 31000), "0.0, 1.0, 39000")
        for invalid in [(1, 2, -1), (0, 0, float("nan")), (91, 0, 1), (0, 181, 1)]:
            self.assertIsNone(city_point(*invalid))

    def test_messages(self):
        frame = pack("d", 123, "B", 0, b"\0\xff")
        self.assertEqual(read(BytesIO(frame)), ("d", 123, [b"B", b"0", b"\0\xff"]))
        for bad in (frame[:-1], b"\xff"*4, b"\0"*4, frame[:-6]+b"\xff"*6):
            with self.assertRaises((ValueError, EOFError, struct.error)):
                read(BytesIO(bad))

    def test_addresses(self):
        self.assertEqual(address("example.org"), "https://example.org")
        self.assertEqual(address("C++ library"), "https://duckduckgo.com/?q=C%2B%2B+library")
        for text in ("", "/home/user/foo", "file:///etc/hosts", "~/test", "https:///example"):
            self.assertIsNone(address(text))

    def test_pixels(self):
        f = Frame()
        f.receive("i", [b"4", b"3", b"0", b"0", b"0", b"2", b"1", b"rgb", b"\xff\0\0"*2])
        self.assertFalse(f.tiles)
        f.receive("f", [b"4", b"500", b"600", b"1200", b"1", b"255,255,255", b"0",
                        b"", b"0", b"3 page\n", b"", b"", b"", b""])
        self.assertEqual(f.used, 8)
        f.receive("i", [b"4", b"3", b"0", b"1", b"0", b"1", b"1", b"part", b"\0\xff\0"])
        self.assertEqual(bytes(f.tiles[3, 0].pixels.get_data()), b"\0\0\xff\xff\0\xff\0\xff")
        f.receive("g", [b"3:0"])
        self.assertEqual(f.used, 0)
        with self.assertRaises(ValueError):
            Tile.decode([b"0"]*8 + [b""])
        self.assertEqual(shift("stick:50,-,0,100", 120, 500), (0, 70))
        self.assertEqual(shift("screen", 120, 500), (0, 120))


def wait(test, timeout=10):
    until = time.monotonic()+timeout
    while time.monotonic() < until:
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        if test():
            return
        time.sleep(.01)
    raise TimeoutError("Timed out waiting for page")


@unittest.skipUnless(os.environ.get("SMALT_UI_TESTS") == "1", "needs isolated display and network")
class LiveTest(unittest.TestCase):
    def test_browser(self):
        app = Browser(private=True)
        self.addCleanup(app.broker.close)
        w = Window(app)
        tab = w.add_tab("https://example.org/")
        wait(lambda: tab.title == "Example Domain" and not tab.loading and tab.frame.tiles)
        print("Compositor", tab.canvas.renderer)
        result = {}

        def receive(kind, ident, fields):
            if kind == "E" and fields[0] == b"1":
                result["value"] = fields[1].decode()
            else:
                app.hear(kind, ident, fields)

        app.broker.handler = receive

        def script(code):
            tab.send("e", 1, code)
            wait(lambda: "value" in result)
            return result.pop("value")

        self.assertEqual(script("document.title"), "Example Domain")
        def geolocation():
            script("""window.fix='waiting';navigator.geolocation.getCurrentPosition(
                p=>window.fix=[p.coords.latitude,p.coords.longitude,p.coords.accuracy].join('/'),
                e=>window.fix='error'+e.code)""")
            wait(lambda: script("window.fix") != "waiting")
            return script("window.fix")

        def share(response):
            w.share_location(tab)
            dlg = next(d for d in Gtk.Window.list_toplevels() if isinstance(d, Gtk.MessageDialog))
            field = next(v for v in dlg.get_content_area().get_children() if isinstance(v, Gtk.Entry))
            field.set_text("13.5, -30.45, 600")
            dlg.response(response)

        self.assertEqual(geolocation(), "error1")
        with patch("browser.system_city") as locate:
            w.share_location(tab)
            dlg = next(d for d in Gtk.Window.list_toplevels() if isinstance(d, Gtk.MessageDialog))
            controls = dlg.get_content_area().get_children()
            field = next(v for v in controls if isinstance(v, Gtk.Entry))
            button = next(v for v in controls if isinstance(v, Gtk.Button))
            locate.assert_not_called()
            button.clicked()
            locate.call_args.args[1]("13.5, -30.4, 25000")
            self.assertEqual(field.get_text(), "13.5, -30.4, 25000")
            self.assertEqual(geolocation(), "error1")
            button.clicked()
            field.set_text("1,2")
            locate.call_args.args[1]("0,0,25000")
            self.assertEqual(field.get_text(), "1,2")
            button.clicked()
            request, finish = locate.call_args.args
            dlg.response(Gtk.ResponseType.CANCEL)
            self.assertTrue(request.is_cancelled())
            finish("1,1,25000")
        self.assertEqual(geolocation(), "error1")
        share(Gtk.ResponseType.CANCEL)
        self.assertEqual(geolocation(), "error1")
        share(Gtk.ResponseType.OK)
        self.assertEqual(geolocation(), "13.5/-30.45/600")
        share(Gtk.ResponseType.REJECT)
        self.assertEqual(geolocation(), "error1")
        tab.view.grab_focus()
        event = Gdk.EventButton()
        event.button, event.state = 1, Gdk.ModifierType(0)
        self.assertTrue(w.click_address(w.entry, event))
        self.assertEqual(w.entry.get_selection_bounds(), (0, len(tab.url)))
        w.entry.emit("backspace")
        self.assertEqual(w.entry.get_text(), "")
        w.entry.insert_text("example.com", 0)
        self.assertEqual(w.entry.get_text(), "example.com")
        self.assertFalse(w.click_address(w.entry, event))
        tab.view.grab_focus()
        script("""document.head.innerHTML='<style>body{margin:0;height:3000px}button,input{display:block;width:200px;height:70px}</style>';
            document.body.innerHTML='<button>Click</button><input>';
            document.querySelector('button').onclick=()=>document.title='Clicked'""")
        wait(lambda: tab.frame.end > 1500)
        for y in (35, 100):
            for kind in ("d", "u"):
                e = Gdk.EventButton()
                e.type = Gdk.EventType.BUTTON_PRESS if kind == "d" else Gdk.EventType.BUTTON_RELEASE
                e.x, e.y, e.button, e.state = 80, y, 1, Gdk.ModifierType(0)
                tab.mouse(tab.view, e, kind)
        wait(lambda: tab.title == "Clicked")
        tab.im.emit("commit", "A")
        self.assertEqual(script("document.querySelector('input').value"), "A")
        tab.wheel(300, 300, 0, 600)
        self.assertEqual(script("scrollY"), "600")
        tab.wheel(300, 300, 0, -600)
        self.assertEqual(script("scrollY"), "0")
        # The root controls viewport scrolling even with a clipped body
        # and a fixed overlay covering more than a quarter of the screen.
        script("""document.documentElement.style.overflow='auto';
            document.body.style.overflow='hidden';
            document.body.insertAdjacentHTML('beforeend',
              '<div style="position:fixed;inset:0 0 60%;background:gray"></div>')""")
        wait(lambda: script("getComputedStyle(document.body).overflowY") == "hidden")
        script("document.documentElement.style.overflow='hidden'")
        wait(lambda: tab.frame.locked)
        tab.wheel(300, 500, 0, 400)
        self.assertEqual(script("scrollY"), "0")
        script("document.documentElement.style.overflow='auto'")
        wait(lambda: not tab.frame.locked)
        tab.wheel(300, 500, 0, 400)
        self.assertEqual(script("scrollY"), "400")
        tab.wheel(300, 500, 0, -400)
        self.assertEqual(script("scrollY"), "0")
        script("document.body.lastElementChild.remove()")
        w.find.set_text("Click")
        w.look(0)
        wait(lambda: "of 1" in w.count.get_text())
        w.bookmark()
        self.assertIn(tab.url, app.marks)
        w.bookmark()
        self.assertNotIn(tab.url, app.marks)
        another = w.add_tab()
        self.assertIs(w.current, another)
        w.close_tab(another)
        self.assertIs(w.current, tab)
        tab.zoom(1.1)
        wait(lambda: abs(tab.frame.scale - 1.1) < .01)
        self.assertEqual(script("document.title"), "Clicked")
        GLib.idle_add(w.close)
        Gtk.main()


if __name__ == "__main__":
    unittest.main()
