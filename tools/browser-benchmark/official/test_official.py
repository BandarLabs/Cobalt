import asyncio
import socket
import sys
import gzip
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, Mock, patch

import results
import status
from smalt_page import (
    Page,
    PageError,
    Transfers,
    decoded,
    fetch,
    response,
    pack,
    stop_page,
    read_response,
)
from threading import Event
import io


class Reports(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        plan = patch.object(
            results, "PLAN", {"testharness": 1, "test262": 1, "reftest": 1}
        )
        plan.start()
        self.addCleanup(plan.stop)
        self.folder = self.make("20270101T000000Z")

    def make(self, stamp):
        folder = self.root / stamp
        folder.mkdir()
        (folder / "commit").write_text("beta-sha")
        (folder / "inputs.json").write_text('{"conditions":{}}')
        (folder / "runner").write_text("runner")
        urls = {
            "testharness": [
                "/infrastructure/assumptions/html-elements.html",
                "/infrastructure/expected-fail/failing-test.html",
            ],
            "test262": [
                "/infrastructure/test262/basic.test262.html",
                "/infrastructure/test262/basic-failure.test262.html",
            ],
            "reftest": ["/test.html", "/skip.html"],
            "aamtest": ["/a"],
            "manual": ["/manual"],
        }
        with gzip.open(folder / "inventory.json.gz", "wt") as f:
            json.dump(urls, f)
        for index, kind in enumerate(results.PLAN):
            d = folder / (kind + "-1")
            d.mkdir()
            rows = [
                dict(test=url, status="OK", subtests=[dict(name="one", status=state)])
                for url, state in zip(urls[kind], ("PASS", "FAIL"))
            ]
            if kind == "reftest":
                for row, state in zip(rows, ("PASS", "SKIP")):
                    row.update(status=state, subtests=[])
            report = dict(
                run_info=dict(product="smalt", browser_version="beta-sha"),
                time_start=index,
                time_end=index + 2,
                subsuites={},
                results=rows,
            )
            with gzip.open(d / "report.json.gz", "wt") as f:
                json.dump(report, f)
        return folder

    def change(self, folder, kind, edit):
        path = folder / (kind + "-1") / "report.json.gz"
        with gzip.open(path) as f:
            data = json.load(f)
        edit(data)
        with gzip.open(path, "wt") as f:
            json.dump(data, f)

    def test_complete_report(self):
        results.publish(self.folder)
        info = json.loads((self.folder / "summary.json").read_text())
        self.assertEqual((info["reported"], info["attempted"]), (6, 5))
        self.assertEqual(info["scores"]["testharness"]["FAIL"], 1)
        with gzip.open(self.folder / "wptreport.json.gz") as f:
            report = json.load(f)
        self.assertEqual((report["time_start"], report["time_end"]), (0, 4))
        self.assertEqual(len(report["results"]), 6)
        self.assertEqual(report["results"][3]["subtests"][0]["status"], "FAIL")
        self.assertEqual(
            results.verdict("testharness", dict(status="OK", subtests=[])), "EMPTY"
        )

    def test_reject_incomplete_or_mixed(self):
        for n, edit in enumerate(
            (
                lambda d: d["results"].pop(),
                lambda d: d["results"].append(d["results"][0]),
                lambda d: d["run_info"].update(product="other"),
                lambda d: d["run_info"].update(browser_version="other"),
                lambda d: d["run_info"].update(os="other"),
                lambda d: d["results"][1]["subtests"][0].update(status="PASS"),
            )
        ):
            folder = self.make(str(n))
            self.change(folder, "test262", edit)
            with self.assertRaises(ValueError):
                results.publish(folder)
            self.assertFalse((self.root / "latest").exists())

    def test_comparison(self):
        results.publish(self.folder)
        b = self.make("20270102T000000Z")
        self.assertEqual(results.baseline(b), self.folder)
        (b / "inputs.json").write_text('{"conditions":{"viewport":"changed"}}')
        self.assertIsNone(results.baseline(b))
        (b / "inputs.json").write_text('{"conditions":{}}')
        original = (b / "inventory.json.gz").read_bytes()
        (b / "inventory.json.gz").write_bytes(gzip.compress(b"{}"))
        self.assertIsNone(results.baseline(b))
        (b / "inventory.json.gz").write_bytes(original)
        (b / "runner").write_text("changed")
        self.assertIsNone(results.baseline(b))
        (b / "runner").write_text("runner")
        self.change(b, "reftest", lambda d: d["results"].reverse())
        results.publish(b)
        self.assertEqual((b / "changes.tsv").read_text().count("\n"), 1)

    def test_partial(self):
        (self.folder / "reftest-1/report.json.gz").unlink()
        with patch.object(status, "PLAN", results.PLAN):
            self.assertIn("4 of 7", status.status(self.folder))
        with self.assertRaises(FileNotFoundError):
            results.publish(self.folder)
        self.assertFalse((self.root / "latest").exists())

    def test_streaming_resource(self):
        closed = Event()
        self.assertEqual(
            read_response(io.BytesIO(b"ab" * 50000), closed), b"ab" * 50000
        )
        with patch("smalt_page.MAX", 3), self.assertRaises(ValueError):
            read_response(io.BytesIO(b"abcd"), closed)

        class Trickle:
            def read1(self, size):
                closed.set()
                return b"x"

        with self.assertRaisesRegex(OSError, "Page closed"):
            read_response(Trickle(), closed)

    def check_codec(self, encoding, packed, original):
        self.assertEqual(decoded(packed, encoding), original)
        with self.assertRaises(ValueError):
            decoded(packed[:-1], encoding)
        with patch("smalt_page.MAX", len(original) - 1), self.assertRaises(ValueError):
            decoded(packed, encoding)

    def test_gzip(self):
        data = b"foo" * 500
        self.check_codec("GZip", gzip.compress(data), data)
        self.assertIs(decoded(data, None), data)
        with self.assertRaises(ValueError):
            decoded(data, "unknown")

    def test_installed_codecs(self):
        try:
            import brotli
            import zstandard
        except ImportError:
            self.skipTest("install the runner codecs to test Brotli and Zstandard")
        data = b"foo" * 500
        self.check_codec("br", brotli.compress(data), data)
        for size in (True, False):
            packed = zstandard.ZstdCompressor(write_content_size=size).compress(data)
            self.check_codec("zstd", packed, data)

    def test_closed_page_rejects_late_connections(self):
        transfers = Transfers()
        with socket.socket() as sock:
            transfers.close()
            with self.assertRaises(OSError):
                transfers.add(sock)

    def test_delayed_reply_has_more_time_than_loopback_connect(self):
        closed = Transfers()
        with patch("smalt_page.http.client.HTTPConnection") as connection:
            conn = connection.return_value
            reply = conn.getresponse.return_value
            reply.status = 204
            reply.read1.return_value = b""
            reply.getheaders.return_value = []
            conn.getresponse.side_effect = lambda: self.delayed_reply(conn, reply)
            fetch(None, "http://localhost:8000/slow", closed)
            self.assertEqual(connection.call_args.kwargs["timeout"], 3)
            self.assertFalse(closed.sockets)

    def delayed_reply(self, conn, reply):
        self.assertGreater(conn.sock.settimeout.call_args.args[0], 3)
        return reply

    def test_default_language_matches_the_broker_and_respects_overrides(self):
        with patch("smalt_page.http.client.HTTPConnection") as connection:
            conn = connection.return_value
            reply = conn.getresponse.return_value
            reply.status = 204
            reply.getheaders.return_value = []
            reply.read.return_value = b""
            url = "http://web-platform.test:8000/"
            response(None, url)
            self.assertEqual(
                conn.request.call_args.args[3]["Accept-Language"], "en-US,en;q=0.5"
            )
            headers = {"X-Test": "test"}
            response(None, url, headers=headers)
            self.assertEqual(headers, {"X-Test": "test"})
            self.assertEqual(
                conn.request.call_args.args[3],
                {"X-Test": "test", "Accept-Language": "en-US,en;q=0.5"},
            )
            for value in ("bzh", ""):
                response(None, url, headers={"aCcEpT-LaNgUaGe": value})
                self.assertEqual(
                    conn.request.call_args.args[3], {"aCcEpT-LaNgUaGe": value}
                )

    def test_http_reason_is_independent_of_status_and_headers(self):
        with patch("smalt_page.http.client.HTTPConnection") as connection:
            reply = connection.return_value.getresponse.return_value
            reply.status = 200
            reply.reason = "Nonstandard"
            reply.getheaders.return_value = [("X-Example", "yes")]
            reply.getheader.return_value = None
            reply.read.return_value = b"data"
            url = "http://web-platform.test:8000/sample"
            self.assertEqual(
                response(None, url), (200, url, b"data", ["X-Example", "yes"], "Nonstandard")
            )

    def test_transport(self):
        self.assertEqual(pack("λ"), b"\x00\x00\x00\x02" + "λ".encode())
        for url in [
            "http://example.com:8000",
            "file:///tmp/page",
            "http://web-platform.test:22",
            "http://web-platform.test.example.org:8000",
        ]:
            with self.assertRaises(ValueError):
                fetch(None, url)


class Input(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.page = Page(None, None)
        self.page.js = AsyncMock(return_value="true")
        self.page.send = Mock()

    async def test_request_header_bytes_and_response_reason(self):
        url = "http://web-platform.test:8000/sample"
        fields = [b"7", b"GET", url.encode(), b""] + [b"0"] * 12
        fields.extend([b"X-Test", "øå".encode()])
        with patch("smalt_page.response") as get:
            get.return_value = (201, url, b"data", ["X-Name", "123"], "Special")
            await self.page.resource(fields)
        self.assertEqual(get.call_args.args[4], {"X-Test": "øå"})
        self.page.send.assert_called_once_with(
            "H", b"7", 201, url, b"data", "X-Name", "123", "Special"
        )

    async def test_only_a_redirect_for_the_page_skips_the_body(self):
        url = "http://web-platform.test:8000/sample"
        fields = [b"7", b"GET", url.encode(), b""] + [b"0"] * 12
        fields[6] = b"1"
        with patch("smalt_page.http.client.HTTPConnection") as connection:
            conn = connection.return_value
            reply = conn.getresponse.return_value
            reply.status = 302
            reply.reason = "Moved"
            reply.getheaders.return_value = [("Location", "/new")]
            reply.getheader.side_effect = lambda name: (
                "/new" if name.lower() == "location" else None
            )
            reply.read1.side_effect = TimeoutError("stalled redirect body")
            await self.page.resource(fields)
            reply.read1.assert_not_called()
            self.assertEqual(self.page.send.call_args.args[0], chr(29))
            conn.close.assert_called_once()
            self.assertFalse(self.page.closed.sockets)

            # A manual redirect and a 302 without Location both have a body.
            fields[6] = b"0"
            reply.read1.side_effect = [b"manual", b""]
            await self.page.resource(fields)
            self.assertEqual(self.page.send.call_args.args[4], b"manual")
            fields[6] = b"1"
            reply.getheaders.return_value = []
            reply.getheader.side_effect = None
            reply.getheader.return_value = None
            reply.read1.side_effect = [b"ordinary", b""]
            await self.page.resource(fields)
            self.assertEqual(self.page.send.call_args.args[4], b"ordinary")

    async def test_redirects_return_the_original_request_only_when_following(self):
        url = "http://web-platform.test:8000/sample"
        fields = [b"7", b"GET", url.encode(), b""] + [b"0"] * 12
        with patch("smalt_page.response") as get:
            get.return_value = (302, url, b"", ["Location", "/new"], "Moved")
            await self.page.resource(fields)
            self.assertEqual(self.page.send.call_args.args[0], "H")
            fields[6] = b"1"
            get.return_value = (302, url, None, ["Location", "/new"], "Moved")
            await self.page.resource(fields)
            self.assertEqual(
                self.page.send.call_args.args,
                (chr(29), b"7", 302, 1, 1, "Location", "/new", *fields[1:]),
            )
            await self.page.resource(fields, hops=11)
            self.assertEqual(self.page.send.call_args.args, ("X", b"7", "redirect limit"))

    def keys(self, text):
        return self.page.action(
            dict(id=3, action="send_keys", params=dict(selectors=["input"], keys=text))
        )

    async def test_key_presses_without_clicking(self):
        await self.keys("a\ue003\ue004\ue00c\ue012\ue007")
        self.assertEqual(
            [c.args for c in self.page.send.call_args_list],
            [
                ("k", k)
                for k in ("a", "Backspace", "Tab", "Escape", "ArrowLeft", "Enter")
            ],
        )
        self.assertIn("testdriver-complete", self.page.js.call_args.args[0])

    async def test_no_partial_sequence_for_unsupported_modifier(self):
        with self.assertRaises(PageError):
            await self.keys("a\ue008b")
        self.page.js.assert_not_called()
        self.page.send.assert_not_called()

    async def test_missing_focus_gets_no_keys_or_success(self):
        self.page.js.return_value = "false"
        with self.assertRaises(PageError):
            await self.keys("a")
        self.page.send.assert_not_called()
        self.assertEqual(self.page.js.call_count, 1)

    async def test_click_still_uses_the_pointer(self):
        self.page.js.return_value = "[5,8]"
        await self.page.action(dict(id=4, action="click", params=dict(selectors=["a"])))
        self.assertEqual(
            [c.args for c in self.page.send.call_args_list],
            [("d", 5, 8, 0, 0), ("u", 5, 8, 0, 0)],
        )

    async def sequence(self, steps, device="pointer", **fields):
        source = dict(type=device, actions=steps, **fields)
        await self.page.action(
            dict(id=5, action="action_sequence", params=dict(actions=[source]))
        )

    async def test_drag_resolves_element_origin_and_releases_at_pointer(self):
        self.page.js.side_effect = ["[50,30]", "0", "0", "true"]
        await self.sequence(
            [
                dict(
                    type="pointerMove",
                    origin=dict(selectors=["#host", "button"]),
                    x=-5,
                    y=2,
                ),
                dict(type="pointerDown", button=0),
                dict(type="pointerMove", origin="viewport", x=70, y=40),
                dict(type="pointerUp", button=0),
            ]
        )
        self.assertEqual(
            [c.args for c in self.page.send.call_args_list],
            [("m", 45, 32), ("d", 45, 32, 0, 0), ("m", 70, 40), ("u", 70, 40, 0, 0)],
        )
        self.assertIn("getClientRects", self.page.js.call_args_list[0].args[0])
        self.assertIn("testdriver-complete", self.page.js.call_args.args[0])

    async def test_wheel_waits_for_longest_pause_each_tick(self):
        sources = [
            dict(
                type="none",
                actions=[
                    dict(type="pause", duration=16),
                    dict(type="pause", duration=10),
                ],
            ),
            dict(
                type="wheel",
                actions=[
                    dict(type="scroll", x=10, y=5, deltaX=3, deltaY=-80),
                    dict(type="pause", duration=30),
                ],
            ),
        ]
        with patch.object(self.page, "pause", new_callable=AsyncMock) as wait:
            await self.page.action(
                dict(id=6, action="action_sequence", params=dict(actions=sources))
            )
        self.page.send.assert_called_once_with("w", 10, 5, 3, -80)
        self.assertEqual([c.args for c in wait.await_args_list], [(0.016,), (0.03,)])

    async def test_consecutive_moves_wait_for_the_page(self):
        events = []
        self.page.send.side_effect = lambda *fields: events.append(fields[0])
        self.page.js.side_effect = lambda code: events.append(
            "reply" if code == "0" else "done"
        )
        await self.sequence([dict(type="pointerMove", x=x, y=10) for x in (8, 12)])
        self.assertEqual(events, ["m", "reply", "m", "reply", "done"])

    async def test_pause_services_resources_and_preserves_split_frames(self):
        reader = asyncio.StreamReader()
        page = Page(Mock(stdout=reader), None)
        page.resource = AsyncMock()
        request = pack(b"R" + bytes(4) + pack(b"7"))
        reader.feed_data(request + request[:4])

        def send(cmd, serial, code):
            self.assertEqual((cmd, code), ("e", "0"))
            self.assertEqual(page.resource.await_count, 1)
            reader.feed_data(
                request[4:] + pack(b"E" + bytes(4) + pack(serial) + pack("0"))
            )

        page.send = send
        await asyncio.wait_for(page.pause(0.02), 1)
        await asyncio.gather(*page.pending)
        self.assertEqual(page.resource.await_count, 2)

    async def test_cancelling_a_pause_does_not_send_a_late_command(self):
        page = Page(Mock(stdout=asyncio.StreamReader()), None)
        page.send = Mock()
        task = asyncio.create_task(page.pause(0.01))
        await asyncio.sleep(0)
        task.cancel()
        with self.assertRaises(asyncio.CancelledError):
            await task
        await asyncio.sleep(0.02)
        page.send.assert_not_called()

    async def test_unsupported_gestures_have_no_partial_input_or_ack(self):
        move = dict(type="pointerMove", x=4, y=5)
        down = dict(type="pointerDown", button=0)
        for steps in (
            [move, down],
            [move, dict(move, duration=100)],
            [move, dict(move, origin="pointer")],
            [move, dict(down, button=1)],
            [move, dict(move, pressure=1)],
            [down],
            [dict(move, x=800)],
        ):
            with self.subTest(steps=steps), self.assertRaises(PageError):
                await self.sequence(steps)
        for device in ("touch", "pen"):
            with self.assertRaises(PageError):
                await self.sequence([move], parameters=dict(pointerType=device))
        with self.assertRaises(PageError):
            await self.sequence([dict(type="keyDown", value="a")], device="key")
        self.page.send.assert_not_called()
        self.page.js.assert_not_called()

    async def test_blank_navigation_uses_page_process(self):
        # End the test at document readiness. The normal page loop takes over.
        self.page.js.side_effect = asyncio.CancelledError
        with patch("smalt_page.fetch") as fetch, self.assertRaises(
            asyncio.CancelledError
        ):
            await self.page.run("about:blank", "about:blank", "reftest-wait", "")
        fetch.assert_not_called()
        self.assertEqual(
            self.page.send.call_args_list[0].args,
            (
                "I",
                800,
                600,
                1,
                "about:blank",
                200,
                b"",
                "",
                "Content-Type",
                "text/html",
            ),
        )


class Cleanup(unittest.IsolatedAsyncioTestCase):
    async def test_cancel_during_response_headers(self):
        client, server = socket.socketpair()
        closed = Transfers()
        with (
            client,
            server,
            patch(
                "http.client.HTTPConnection.connect",
                lambda conn: setattr(conn, "sock", client),
            ),
        ):
            server.settimeout(2)
            task = asyncio.create_task(
                asyncio.to_thread(fetch, None, "http://localhost:8000/", closed=closed)
            )
            request = await asyncio.to_thread(server.recv, 4096)
            self.assertIn(b"GET / ", request)
            server.sendall(b"HTTP/1.1 200")
            closed.close()
            await asyncio.wait_for(asyncio.gather(task, return_exceptions=True), 1)
            self.assertFalse(closed.sockets)

    async def test_cancel_with_pending_frame(self):
        # A large frame can fill the pipe before navigation times out.
        p = await asyncio.create_subprocess_exec(
            sys.executable,
            "-c",
            "import sys;sys.stdout.buffer.write(b'x' * 1440000)",
            stdin=-1,
            stdout=-1,
            limit=8192,
        )
        try:
            await asyncio.wait_for(p.stdout.readexactly(1), 5)
            await asyncio.sleep(0.05)
            await asyncio.wait_for(stop_page(p), 3)
            self.assertIsNotNone(p.returncode)
            self.assertTrue(p.stdout.at_eof())
        finally:
            if p.returncode is None:
                p.kill()
            await p.communicate()
