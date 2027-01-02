"""One fresh desktop page process per WPT navigation, with only local WPT servers."""

import asyncio
import http.client
import io
import json
import socket
import ssl
import struct
import zlib
from threading import Event, Lock
from functools import lru_cache
from urllib.parse import urlsplit, urljoin

MAX = 64 << 20
REDIRECT = b"\x1d"


class PageError(Exception):
    def __init__(self, status, message):
        self.status = status
        super().__init__(message)


@lru_cache(maxsize=1)
def tls(ca):
    return ssl.create_default_context(cafile=ca)


class Transfers(Event):
    """Interrupt blocking header reads as well as response bodies on teardown."""

    def __init__(self):
        super().__init__()
        self.lock = Lock()
        self.sockets = set()

    def add(self, sock):
        with self.lock:
            if self.is_set():
                raise OSError("Page closed")
            self.sockets.add(sock)

    def discard(self, sock):
        with self.lock:
            self.sockets.discard(sock)

    def close(self):
        with self.lock:
            self.set()
            for sock in self.sockets:
                try:
                    sock.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass  # Already closed by the worker.


def read_response(response, closed):
    # A server can keep the socket alive indefinitely by sending a trickle of
    # bytes. Cancelling to_thread does not stop a blocking read in that thread.
    body = io.BytesIO()
    while not closed.is_set():
        part = response.read1(min(65536, MAX + 1 - body.tell()))
        if not part:
            return body.getvalue()
        body.write(part)
        if body.tell() > MAX:
            raise ValueError("body exceeds page pipe limit")
    raise OSError("Page closed")


def decoded(data, encoding):
    # The desktop pipe receives expanded bytes and the original wire headers.
    coding = (encoding or "identity").strip().lower()
    if coding == "identity":
        return data
    if coding in ("gzip", "x-gzip"):
        try:
            stream = zlib.decompressobj(16 + zlib.MAX_WBITS)
            body = stream.decompress(data, MAX + 1)
            if not stream.eof:
                raise ValueError("incomplete or oversized gzip body")
        except zlib.error as exc:
            raise ValueError("invalid gzip body") from exc
    elif coding == "br":
        import brotli

        try:
            stream = brotli.Decompressor()
            body = stream.process(data, output_buffer_limit=MAX + 1)
            if not stream.is_finished():
                raise ValueError("incomplete or oversized Brotli body")
        except brotli.error as exc:
            raise ValueError("invalid Brotli body") from exc
    elif coding == "zstd":
        import zstandard

        try:
            # max_output_size is ignored when the frame declares its size.
            if zstandard.frame_content_size(data) > MAX:
                raise ValueError("oversized Zstandard frame")
            body = zstandard.ZstdDecompressor().decompress(
                data, max_output_size=MAX + 1, allow_extra_data=False
            )
        except zstandard.ZstdError as exc:
            raise ValueError("invalid Zstandard body") from exc
    else:
        raise ValueError("unsupported content encoding")
    if len(body) > MAX:
        raise ValueError("decoded body exceeds page pipe limit")
    return body


def fetch(ca, url, closed=None):
    # The navigation packet only carries the status code.
    return response(ca, url, closed=closed)[:4]


def response(
    ca, url, method="GET", body=None, headers=None, *, redirect="follow", closed=None
):
    # This transport replaces the desktop broker. Use its fixed language
    # preference unless the caller supplied one, including an empty value.
    headers = headers or {}
    if not any(name.lower() == "accept-language" for name in headers):
        headers = {**headers, "Accept-Language": "en-US,en;q=0.5"}

    # Preserve the original host, port, TLS server name and origin. The only
    # peer of this transport is the isolated wptrunner server on loopback.
    for _ in range(12):
        if closed is not None and closed.is_set():
            raise OSError("Page closed")
        u = urlsplit(url)
        port = u.port
        if (
            u.hostname is None
            or u.username is not None
            or not any(
                u.hostname == host or u.hostname.endswith("." + host)
                for host in (
                    "web-platform.test",
                    "not-web-platform.test",
                    "localhost",
                    "127.0.0.1",
                )
            )
        ):
            raise ValueError("not a local WPT origin")
        if u.scheme == "http" and port in (8000, 8001, 8002, 8003):
            conn = http.client.HTTPConnection(u.hostname, port, timeout=3)
        elif u.scheme == "https" and port in (8443, 8444, 8445, 8446):
            conn = http.client.HTTPSConnection(
                u.hostname, port, context=tls(ca), timeout=3
            )
        else:
            raise ValueError("unsupported WPT transport")
        conn._create_connection = lambda addr, *a, **kw: socket.create_connection(
            ("127.0.0.1", port), timeout=3
        )
        sock = None
        try:
            if closed is not None:
                conn.connect()
                sock = conn.sock
                closed.add(sock)
            conn.request(
                method,
                (u.path or "/") + ("?" + u.query if u.query else ""),
                body,
                headers,
            )
            if sock is not None:
                # Loopback connections should be quick, but WPT intentionally
                # delays some replies. The runner owns the page deadline and
                # Transfers.close interrupts pending reads when it expires.
                sock.settimeout(10)
            r = conn.getresponse()
            if r.status in (301, 302, 303, 307, 308):
                location = r.getheader("location")
                if redirect == "page" and location is not None:
                    # Only the headers go back for a redirect decision. The
                    # server need not finish sending the discarded body.
                    pairs = [v for pair in r.getheaders() for v in pair]
                    return r.status, url, None, pairs, r.reason
                if redirect == "follow" and location:
                    url = urljoin(url, location)
                    if r.status == 303 or (method == "POST" and r.status in (301, 302)):
                        body = None
                        method = "GET"
                    continue
            data = r.read(MAX + 1) if closed is None else read_response(r, closed)
            if len(data) > MAX:
                raise ValueError("body exceeds page pipe limit")
            if method != "HEAD" and r.status not in (204, 205, 304):
                data = decoded(data, r.getheader("Content-Encoding"))
            pairs = [v for pair in r.getheaders() for v in pair]
            return r.status, url, data, pairs, r.reason
        finally:
            if sock is not None:
                closed.discard(sock)
            conn.close()
    raise ValueError("redirect limit")


def pack(field):
    b = field if isinstance(field, bytes) else str(field).encode()
    return struct.pack(">I", len(b)) + b


# WebDriver normalized key values supported by the desktop key packet.
# Held modifiers and keypad locations need separate down and up events.
KEYS = {
    "\ue003": "Backspace",
    "\ue004": "Tab",
    "\ue006": "Enter",
    "\ue007": "Enter",
    "\ue00c": "Escape",
    "\ue00d": " ",
    "\ue00e": "PageUp",
    "\ue00f": "PageDown",
    "\ue010": "End",
    "\ue011": "Home",
    "\ue012": "ArrowLeft",
    "\ue013": "ArrowUp",
    "\ue014": "ArrowRight",
    "\ue015": "ArrowDown",
    "\ue016": "Insert",
    "\ue017": "Delete",
}


def lookup(target):
    selectors = json.dumps(target["selectors"])
    return (
        "(()=>{let e=document;"
        "for(const s of %s){if(!e)return null;e=(e.shadowRoot||e).querySelector(s);}"
        % selectors
    )


def mouse_ticks(sources):
    """Validate the whole gesture before pressing a button in the page."""
    devices = [s for s in sources if s["type"] != "none"]
    if len(devices) != 1:
        raise PageError("ERROR", "Expected a single input source")
    device = devices[0]
    wheel = device["type"] == "wheel"
    if not wheel and (
        device["type"] != "pointer"
        or (device.get("parameters") or {}).get("pointerType", "mouse") != "mouse"
    ):
        raise PageError("ERROR", "Unsupported input device")

    actions = device["actions"]
    delays = [0] * len(actions)
    for source in sources:
        if len(source["actions"]) != len(actions):
            raise PageError("ERROR", "Unequal action tick counts")
        for i, step in enumerate(source["actions"]):
            if step["type"] == "pause":
                delay = step.get("duration", 0)
                if type(delay) is not int or not 0 <= delay <= 2**53 - 1:
                    raise PageError("ERROR", "Invalid pause")
                delays[i] = max(delays[i], delay)
            elif source["type"] == "none":
                raise PageError("ERROR", "Expected a pause")

    movement = "scroll" if wheel else "pointerMove"
    coords = ("x", "y", "deltaX", "deltaY") if wheel else ("x", "y")
    positioned = pressed = False
    for step in actions:
        kind = step["type"]
        if kind == "pause":
            continue
        if kind == movement:
            origin = step.get("origin", "viewport")
            if origin != "viewport" and not (
                not wheel and isinstance(origin, dict) and origin.get("selectors")
            ):
                raise PageError("ERROR", "Unsupported input origin")
            if (
                step.get("duration", 0) != 0
                or step.keys() - {"type", "origin", "duration", *coords}
                or any(type(step[k]) is not int for k in coords)
            ):
                raise PageError("ERROR", "Unsupported move or scroll")
            positioned = True
            continue
        expected = "pointerUp" if pressed else "pointerDown"
        if wheel or not positioned or step != {"type": expected, "button": 0}:
            raise PageError("ERROR", "Unsupported mouse gesture")
        pressed = not pressed
    if pressed:
        raise PageError("ERROR", "Held mouse button unsupported")
    return zip(actions, delays)


class Page:
    def __init__(self, proc, ca):
        self.proc = proc
        self.ca = ca
        self.pending = set()
        self.closed = Transfers()
        self.serial = 0

    def send(self, cmd, *fields):
        msg = cmd.encode() + bytes(4) + b"".join(map(pack, fields))
        if len(msg) > MAX * 2:
            raise ValueError("command too large")
        self.proc.stdin.write(pack(msg))

    async def resource(self, f, hops=0):
        try:
            method, url = f[1].decode(), f[2].decode()
            start = 16 + 2 * int(f[15])
            headers = {
                # The page pipe encodes characters as UTF-8. HTTPConnection
                # maps each character back to the original header byte.
                k.decode("ascii"): v.decode("utf-8")
                for k, v in zip(f[start::2], f[start + 1 :: 2])
                if k.lower()
                not in (
                    b"host",
                    b"connection",
                    b"content-length",
                    b"accept-encoding",
                    b"transfer-encoding",
                )
            }
            status, final, body, pairs, reason = await asyncio.to_thread(
                response,
                self.ca,
                url,
                method,
                f[3] or None,
                headers,
                redirect="page" if f[6][:1] == b"1" else "manual",
                closed=self.closed,
            )
            # The page can apply its own referrer, origin and method rules.
            # Every resulting request goes through the same loopback checks.
            if body is None:
                hops += 1
                if hops >= 12:
                    raise ValueError("redirect limit")
                self.send(REDIRECT.decode(), f[0], status, hops, len(pairs) // 2, *pairs, *f[1:])
                return
            self.send("H", f[0], status, final, body, *pairs, reason)
        except (OSError, ValueError, IndexError, http.client.HTTPException) as exc:
            self.send("X", f[0], str(exc)[:200])

    async def request(self, cmd, *args):
        self.serial += 1
        self.send(cmd, self.serial, *args)
        return await self.reply()

    async def pause(self, seconds):
        # Continue handling resource requests until the page acknowledges the
        # end of the tick. Keep a single reader even across partial packets.
        self.serial += 1
        timer = asyncio.get_running_loop().call_later(
            seconds, self.send, "e", self.serial, "0"
        )
        try:
            await self.reply()
        finally:
            timer.cancel()

    async def reply(self):
        read = self.proc.stdout.readexactly
        while True:
            size = int.from_bytes(await read(4), "big")
            if not 5 <= size <= MAX * 2:
                raise PageError("ERROR", "Invalid desktop packet size")
            packet = await read(size)
            kind = packet[:1]
            if kind == b"Q":
                self.send("l", 0)
                continue
            if kind not in (b"E", b"R", REDIRECT):
                continue
            fields = []
            pos = 5
            while pos < len(packet):
                n = int.from_bytes(packet[pos : pos + 4], "big")
                pos += 4
                if pos + n > size:
                    raise PageError("ERROR", "Invalid desktop field size")
                fields.append(packet[pos : pos + n])
                pos += n
            if kind in (b"R", REDIRECT):
                if len(self.pending) >= 128:
                    raise PageError("ERROR", "Too many concurrent requests")
                hops = 0
                if kind == REDIRECT:
                    if not fields or fields[0] not in {str(i).encode() for i in range(1, 12)}:
                        raise PageError("ERROR", "Invalid redirect count")
                    hops = int(fields.pop(0))
                task = asyncio.create_task(self.resource(fields, hops))
                self.pending.add(task)
                task.add_done_callback(self.pending.discard)
            elif fields[0] == str(self.serial).encode():
                return fields[1:]

    async def js(self, code):
        result = await self.request("e", code)
        if len(result) != 1:
            raise PageError("ERROR", "No script result")
        return result[0].decode()

    async def action(self, action):
        command = action["action"]
        params = action["params"]
        if params.get("context") or command not in (
            "click",
            "send_keys",
            "action_sequence",
        ):
            raise PageError("ERROR", "Unsupported testdriver action: " + command)
        if command == "action_sequence":
            await self.mouse(params["actions"])
        else:
            await self.element(command, params)
        reply = dict(
            cmd_id=action["id"],
            type="testdriver-complete",
            status="success",
            message='{"result":null}',
        )
        await self.js("window.postMessage(" + json.dumps(reply) + ", '*')")

    async def mouse(self, sources):
        # A move must establish the coordinates before any button event.
        for step, delay in mouse_ticks(sources):
            kind = step["type"]
            if kind in ("pointerMove", "scroll"):
                x, y = step["x"], step["y"]
                origin = step.get("origin", "viewport")
                if origin != "viewport":
                    # WebDriver uses the in-view center of the first client
                    # rect. Resolve it at this tick, after any previous move.
                    center = await self.js(
                        lookup(origin)
                        + """const r=e&&e.getClientRects()[0]; if(!r)return null;
                        return JSON.stringify([
                          Math.floor((Math.max(0,r.left)+Math.min(800,r.right))/2),
                          Math.floor((Math.max(0,r.top)+Math.min(600,r.bottom))/2)
                        ])})()"""
                    )
                    point = json.loads(center)
                    if not point:
                        raise PageError("ERROR", "Missing mouse target")
                    x += point[0]
                    y += point[1]
                if not (0 <= x < 800 and 0 <= y < 600):
                    raise PageError("ERROR", "Mouse outside viewport")
                if kind == "scroll":
                    self.send("w", x, y, step["deltaX"], step["deltaY"])
                else:
                    self.send("m", x, y)
            elif kind != "pause":
                self.send("d" if kind == "pointerDown" else "u", x, y, 0, 0)
            if delay:
                await self.pause(delay / 1000)
            elif kind == "pointerMove":
                # The window coalesces adjacent moves. Each WebDriver tick
                # must reach the page before the next one starts.
                await self.js("0")

    async def element(self, command, params):
        find = lookup(params)
        if command == "click":
            point = await self.js(
                find
                + """e.scrollIntoView({block:'nearest'}); const b=e.getBoundingClientRect();
                return JSON.stringify([b.x+b.width/2,b.y+b.height/2])})()"""
            )
            x, y = json.loads(point)
            self.send("d", x, y, 0, 0)
            self.send("u", x, y, 0, 0)
        else:
            keys = params["keys"]
            if any("\ue000" <= ch <= "\uf8ff" and ch not in KEYS for ch in keys):
                raise PageError("ERROR", "Special key unsupported")
            # A click would move an editing selection, dismiss a dialog or
            # steal focus from the control meant to receive a document key.
            ready = await self.js(
                find
                + """if(!e)return false;
                if(e===document.body||e===document.documentElement)return true;
                const root=e.getRootNode();
                if(root.activeElement!==e)e.focus();
                return root.activeElement===e})()"""
            )
            if ready != "true":
                raise PageError("ERROR", "Cannot focus keyboard target")
            for ch in keys:
                self.send("k", KEYS.get(ch, ch))

    async def run(self, url, path, mode, script):
        if url == "about:blank":
            # Let the page process paint the empty document, including any
            # default styling. It has no HTTP response to fetch.
            status, data, headers = 200, b"", ["Content-Type", "text/html"]
        else:
            status, url, data, headers = await asyncio.to_thread(
                fetch, self.ca, url, closed=self.closed
            )
        if not 200 <= status < 300:
            raise PageError("ERROR", f"Navigation HTTP {status}")
        self.send("I", 800, 600, 1, url, status, data, "", *headers)
        self.send("h", 0)
        # Wait for navigation before installing upstream's callback.
        delay = 0.001
        while await self.js("document.readyState") != "complete":
            await asyncio.sleep(delay)
            delay = min(0.04, delay * 2)
        while True:
            code = (
                "window.__smaltWpt=null;(function(){\n"
                + script
                + "\n})("
                + json.dumps(path)
                + ",m=>{window.__smaltWpt=JSON.stringify(m)});'started'"
            )
            if await self.js(code) != "started":
                raise PageError("ERROR", "WPT callback unavailable")
            delay = 0.002
            while True:
                await asyncio.sleep(delay)
                value = await self.js("window.__smaltWpt||''")
                if value:
                    break
                delay = min(0.05, delay * 1.6)
            name, event, payload = json.loads(value)
            if name != path:
                raise PageError("ERROR", "Wrong test URL")
            if event == "complete":
                break
            if event != "action":
                raise PageError("ERROR", "Unknown driver event")
            await self.action(payload)
        if mode == "harness":
            return payload
        if mode == "test-wait":
            return
        for _ in range(4):
            frame = await self.request("v", 0, 600)
            if (
                len(frame) == 3
                and frame[:2] == [b"800", b"600"]
                and len(frame[2]) == 800 * 600 * 3
            ):
                return frame[2]
            await asyncio.sleep(0.025)
        raise PageError("ERROR", "No 800x600 frame after WPT readiness")


async def visit(binary, ca, url, path, mode, script):
    process = await asyncio.create_subprocess_exec(
        binary, "page", stdin=-1, stdout=-1, stderr=-3, env={}
    )
    page = Page(process, ca)
    try:
        return await page.run(url, path, mode, script)
    except (BrokenPipeError, ConnectionResetError, asyncio.IncompleteReadError) as exc:
        raise PageError("CRASH", "Page process exited") from exc
    except (OSError, ValueError, KeyError, TypeError, http.client.HTTPException) as exc:
        raise PageError("ERROR", str(exc)) from exc
    finally:
        page.closed.close()
        for task in page.pending:
            task.cancel()
        await stop_page(process)


async def stop_page(process):
    if process.returncode is None:
        try:
            process.kill()
        except ProcessLookupError:
            pass
    # Drain a pending frame even on timeout. Waiting with a full stdout
    # pipe can leave asyncio waiting for the reader after the child exits.
    await process.communicate()
