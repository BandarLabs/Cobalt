"""The process boundary shared with the Swift desktop shell (engine/src/wire.rs)."""
import os
from pathlib import Path
from queue import Queue, Full
import struct
from subprocess import Popen, PIPE, TimeoutExpired
import threading

from gi.repository import GLib

LIMIT = 128 << 20


def pack(kind, tab, *values):
    body = bytearray(struct.pack(">cI", kind.encode("ascii"), tab))
    for item in values:
        data = item if isinstance(item, bytes) else str(item).encode()
        body.extend(struct.pack(">I", len(data)))
        body.extend(data)
    if len(body) > LIMIT or len(values) > 65536:
        raise ValueError("Message too large")
    return struct.pack(">I", len(body)) + body


def read(pipe):
    size, = struct.unpack(">I", pipe.read(4))
    if not 5 <= size <= LIMIT:
        raise ValueError("Invalid message size")
    data = pipe.read(size)
    if len(data) != size:
        raise EOFError
    kind, tab = struct.unpack_from(">cI", data)
    pos = 5
    fields = []
    while pos < size:
        length, = struct.unpack_from(">I", data, pos)
        pos += 4
        if length > size - pos or len(fields) >= 65536:
            raise ValueError("Invalid field")
        fields.append(data[pos:pos + length])
        pos += length
    return kind.decode("ascii"), tab, fields


class Broker:
    """Read and write off the UI thread, applying back pressure on incoming tiles."""

    def __init__(self, handler, folder):
        engine = os.environ.get("SMALT_ENGINE") or Path(__file__).with_name("browse-engine")
        command = [engine, "broker"]
        if folder is not None:
            folder.mkdir(mode=0o700, parents=True, exist_ok=True)
            command.append(folder)
        self.child = Popen(command, stdin=PIPE, stdout=PIPE, bufsize=65536)
        self.handler = handler
        self.pending = threading.BoundedSemaphore(8)
        self.outgoing = Queue(maxsize=512)
        self.closed = False
        for target in (self.receive, self.write):
            threading.Thread(target=target, daemon=True).start()

    def receive(self):
        try:
            with self.child.stdout as source:
                while not self.closed:
                    message = read(source)
                    self.pending.acquire()
                    GLib.idle_add(self.dispatch, message)
        except (EOFError, OSError, ValueError, struct.error):
            if not self.closed:
                GLib.idle_add(self.handler, "Z", 0, [b"The browser engine stopped."])

    def dispatch(self, message):
        try:
            if not self.closed:
                self.handler(*message)
        finally:
            self.pending.release()

    def send(self, kind, tab, *values):
        if not self.closed:
            try:
                self.outgoing.put_nowait(pack(kind, tab, *values))
            except Full:
                self.close()
                self.handler("Z", 0, [b"The browser engine stopped responding."])

    def write(self):
        try:
            with self.child.stdin as sink:
                while not self.closed:
                    data = self.outgoing.get()
                    if data is None:
                        break
                    sink.write(data)
                    sink.flush()
        except OSError:
            pass

    def close(self):
        if self.closed:
            return
        self.closed = True
        try:
            self.outgoing.put_nowait(None)
        except Full:
            pass
        try:
            self.child.wait(timeout=3)
        except TimeoutExpired:
            self.child.kill()
            self.child.wait()
