import { test } from "node:test";
import assert from "node:assert/strict";
import { once } from "node:events";
import { connect } from "node:net";
import renderer from "../crates/kobo-sidekickd/src/render.cjs";

test("Chromium cannot dial a reader, another tailnet peer or a local service", async () => {
  for (const ip of ["0.0.0.0", "127.0.0.1", "192.168.1.3", "10.0.0.2", "172.31.1.2",
    "169.254.169.254", "100.100.100.100", "224.0.0.1", "255.255.255.255"]) {
    assert.ok(renderer.blocked.check(ip), ip);
  }
  assert.equal(renderer.blocked.check("8.8.8.8"), false);
  const proxy = renderer.proxyServer().listen(0, "127.0.0.1");
  try {
    await once(proxy, "listening");
    for (const authority of ["localhost:443", "127.0.0.1:443", "[::1]:443", "example.org:80"]) {
      const socket = connect(proxy.address().port, "127.0.0.1");
      await once(socket, "connect");
      socket.write(`CONNECT ${authority} HTTP/1.1\r\nHost: ${authority}\r\n\r\n`);
      let reply = "";
      socket.on("data", bytes => { reply += bytes; });
      await once(socket, "close");
      assert.equal(reply, "");
    }
  } finally {
    proxy.close();
  }
});

test("rendering rejects unsupported URLs before launching a browser", async () => {
  for (const url of ["file:///tmp/page", "http://example.org/", "https://example.org:9443", "https://user@example.org/", "https://example.org/?private", "https://example.org/#private"]) {
    await assert.rejects(renderer.render(new URL(url)));
  }
});

test("wait for script shells without discarding short articles or search forms", () => {
  const body = (spinner, content, canvas = false) => ({
    querySelector: selector => selector === "canvas" ? canvas : selector.startsWith("img") ? spinner : content,
  });
  for (const text of ["", "Starting...\nFile Edit View", "Loading…", "Please wait"]) {
    assert.ok(renderer.stillLoading(text, body(false, false)));
  }
  assert.ok(renderer.stillLoading("Toolbar ".repeat(40), body(true, false, true)));
  assert.ok(renderer.stillLoading("Menu\nSearch", body(true, false)));
  assert.equal(renderer.stillLoading("Search", body(true, true)), false);
  assert.equal(renderer.stillLoading("Starting a garden", body(false, false)), false);
  assert.equal(renderer.stillLoading("Welcome", body(false, false)), false);
});

import live from "../crates/kobo-sidekickd/src/live.cjs";

test("interactive tabs accept only public HTTPS starts and bounded even viewports", () => {
  const start = { width: 1072, height: 1172, url: "https://www.google.com/maps" };
  assert.equal(live.validateStart(start).pathname, "/maps");
  for (const url of ["http://example.org/", "https://localhost/", "https://127.0.0.1/",
    "https://host.tail.ts.net/", "https://reader.local/", "https://user@example.org/",
    "https://example.org/?secret", "https://example.org/#fragment", "file:///tmp/test"]) {
    assert.throws(() => live.validateStart({ ...start, url }));
  }
  for (const width of [0, -10, 1071, 1072.5, 3000, "1072"]) {
    assert.throws(() => live.validateStart({ ...start, width }));
  }
  assert.throws(() => live.validateStart({ ...start, width: 2400, height: 2400 }));
});
