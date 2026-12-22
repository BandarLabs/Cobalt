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
    for (const authority of ["localhost:443", "127.0.0.1:443", "[::1]:443", "localhost:8443", "192.168.1.3:8080", "example.org:0", "example.org:70000"]) {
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
  for (const url of ["file:///tmp/page", "http://example.org/", "https://user@example.org/", "https://example.org/#private"]) {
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

test("a page for the clipper keeps its lazy pictures and the address it ended at", () => {
  const html = '<html><body><article><p>Story</p><img data-src="/a.jpg" srcset="/a-2x.jpg 2x"></article><noscript><img src="/b.jpg"></noscript></body></html>';
  const saved = { document: globalThis.document, location: globalThis.location };
  globalThis.document = {
    readyState: "complete", contentType: "text/html",
    body: { innerText: "Story ".repeat(60), querySelector: () => null },
    documentElement: { outerHTML: html },
  };
  globalThis.location = { href: "https://example.org/story/" };
  try {
    assert.deepEqual(renderer.snapshot(renderer.stillLoading, true, 4096),
      { url: "https://example.org/story/", html });
    assert.equal(renderer.snapshot(renderer.stillLoading, true, 64), undefined);
  } finally {
    Object.assign(globalThis, saved);
  }
});

import live from "../crates/kobo-sidekickd/src/live.cjs";

test("interactive tabs accept only public HTTPS starts and bounded even viewports", () => {
  const start = { width: 1072, height: 1172, url: "https://www.google.com/maps" };
  assert.equal(live.validateStart(start).pathname, "/maps");
  const search = { ...start, url: "https://www.google.com/maps/search/?api=1&query=harbour" };
  assert.equal(live.validateStart(search).search, "?api=1&query=harbour");
  for (const url of ["http://example.org/", "https://localhost/", "https://127.0.0.1/",
    "https://host.tail.ts.net/", "https://reader.local/", "https://user@example.org/",
    "https://example.org/#fragment", "file:///tmp/test"]) {
    assert.throws(() => live.validateStart({ ...start, url }));
  }
  for (const width of [0, -10, 1071, 1072.5, 3000, "1072"]) {
    assert.throws(() => live.validateStart({ ...start, width }));
  }
  assert.throws(() => live.validateStart({ ...start, width: 2400, height: 2400 }));
});

test("Maps search padding extends the field without moving taps on nearby controls", () => {
  const field = {
    type: "text",
    closest: () => true,
    getBoundingClientRect: () => ({ left: 72, right: 310, top: 15, bottom: 39, height: 24 }),
  };
  const bar = { closest: () => false, querySelectorAll: () => [field] };
  const doc = { elementFromPoint: (_, y) => y === 27 ? field : bar };
  assert.equal(live.mapSearchY(189, 43, doc), 27);
  assert.equal(live.mapSearchY(173, 41.5, doc), 27);
  assert.equal(live.mapSearchY(321, 43, doc), 43);
  assert.equal(live.mapSearchY(189, 56, doc), 56);
  bar.closest = () => true;
  assert.equal(live.mapSearchY(189, 43, doc), 43);
});

test("only direct same-origin file links are offered to the reader", () => {
  const baseURI = "https://example.org/books/";
  const link = href => live.fileLink(1, 2, {
    baseURI,
    location: new URL(baseURI),
    elementFromPoint: () => ({ closest: () => ({ href }) }),
  });
  for (const ext of ["pdf", "EPUB", "txt", "png", "jpg", "jpeg"]) {
    assert.equal(link("book." + ext), baseURI + "book." + ext);
  }
  for (const href of ["book.zip", "/search?x=.pdf", "http://example.org/book.pdf",
    "https://user@example.org/book.pdf", "https://other.org/book.pdf", "blob:https://example.org/book.pdf"]) {
    assert.equal(link(href), null);
  }
});

test("PDF previews fill the panel and HTML keeps its high-DPI viewport", () => {
  const view = path => live.liveViewport(new URL(path, "https://example.org"), 1072, 1172);
  assert.deepEqual(view("/book.PDF"), { pdf: true, scale: 1, width: 1072, height: 1172 });
  assert.deepEqual(view("/book.pdf.html"), { pdf: false, scale: 2, width: 536, height: 586 });
});

test("Maps waits for missing tiles even when the search field has appeared", () => {
  const pixels = Buffer.alloc(20000);
  pixels.fill(255, 0, 3000);
  assert.equal(live.emptyTiles(pixels), true);
  pixels.fill(204, 5000, 11000);
  assert.equal(live.emptyTiles(pixels), true);
  pixels.fill(238, 3000, 10000);
  pixels.fill(170, 10000);
  assert.equal(live.emptyTiles(pixels), false);
  // A single missing strip can cover less than 5% of the whole frame.
  pixels.fill(0, 12000, 12800);
  assert.equal(live.emptyTiles(pixels), true);
});

test("inline editing uses the visible input interior in device pixels", () => {
  const view = {
    innerWidth: 536, innerHeight: 586,
    getComputedStyle: () => ({ transform: "none", writingMode: "horizontal-tb", direction: "ltr" }),
  };
  const input = {
    tagName: "INPUT", clientLeft: 2, clientTop: 1, clientWidth: 240, clientHeight: 24,
    getBoundingClientRect: () => ({ x: 60, y: 12, right: 304, bottom: 38 }),
  };
  assert.deepEqual(live.inputRect(input, 2, view), { x: 124, y: 26, width: 480, height: 48 });
  assert.deepEqual(live.inputRect({ ...input, currentCSSZoom: 0.5 }, 2, view),
    { x: 122, y: 25, width: 240, height: 24 });
  assert.equal(live.inputRect({ ...input, tagName: "TEXTAREA" }, 2, view), null);
  assert.equal(live.inputRect(input, 2, { ...view, innerWidth: 280 }), null);
});

test("toolbar taps do not open a keyboard for a hidden focus sink", () => {
  const view = { innerWidth: 536, innerHeight: 586 };
  const box = { left: 1, top: 1, right: 121, bottom: 31, width: 120, height: 30 };
  const field = (changes, visible = true) => ({
    getBoundingClientRect: () => ({ ...box, ...changes }),
    checkVisibility: () => visible,
  });
  assert.equal(live.editable(field({ width: 1 }), view), false);
  assert.equal(live.editable(field({ right: -5 }), view), false);
  assert.equal(live.editable(field({}, false), view), false);
});

test("canvas sampling stops at rest and bounds continuously moving pages", async () => {
  for (const [samples, expected] of [[[null], 0], [[1, 2, 3, 3], 3], [[1, null], 1]]) {
    let waits = 0;
    await live.settleCanvas(() => samples.shift(), () => waits++);
    assert.equal(waits, expected);
  }
  let time = 0;
  await live.settleCanvas(() => time, ms => { time += ms; });
  assert.equal(time, 800);
});

test("only a solid background counts as an empty live frame", () => {
  assert.ok(live.blankFrame(Buffer.alloc(1000, 0xff)));
  assert.ok(live.blankFrame(Buffer.alloc(1000, 0x22)));
  assert.equal(live.blankFrame(Buffer.alloc(1000, 0x0f)), false);
  const screen = Buffer.alloc(1000, 0xff);
  screen[999] = 0x0f;
  assert.equal(live.blankFrame(screen), false);
});

test("desktop pages fit the reader once and zoom out to the same width", () => {
  const root = { style: {}, scrollWidth: 1164 };
  const view = {
    document: { documentElement: root, scrollingElement: root },
    innerWidth: 536, scrollX: 0, scrollY: 0,
    getComputedStyle: () => ({ zoom: root.style.zoom || "1" }),
    scrollTo: ({ left, top }) => assert.deepEqual([left, top], [0, 0]),
  };
  live.fitDocument(view);
  const fit = 536 / 1164;
  assert.equal(Number(root.style.zoom), fit);
  live.zoomDocument(0, 0, true, view);
  live.fitDocument(view);
  assert.equal(Number(root.style.zoom), fit + 0.25);
  live.zoomDocument(0, 0, false, view);
  assert.ok(Math.abs(Number(root.style.zoom) - fit) < 0.0001);
  for (const width of [536, 538, 4000]) {
    root.style = {};
    root.scrollWidth = width;
    live.fitDocument(view);
    assert.equal(root.style.zoom, undefined);
  }
});

test("a search header alone is not a painted results page", () => {
  const frame = Buffer.alloc(12000, 255);
  frame.fill(0, 100, 1500);
  assert.equal(live.emptyResults(frame), true);
  frame.fill(0, 6200, 6300);
  assert.equal(live.emptyResults(frame), false);
});

test("a late stylesheet can widen a fitted page without overriding manual zoom", () => {
  const root = { style: {}, scrollWidth: 768 };
  const view = {
    document: { documentElement: root, scrollingElement: root }, innerWidth: 536,
    getComputedStyle: () => ({ zoom: root.style.zoom || "1" }),
  };
  live.fitDocument(view);
  root.scrollWidth = 812;
  live.fitDocument(view);
  const adjusted = 536 / 768 * 536 / 812;
  assert.equal(Number(root.style.zoom), adjusted);
  view.cobaltManualZoom = true;
  live.fitDocument(view);
  assert.equal(Number(root.style.zoom), adjusted);
});
