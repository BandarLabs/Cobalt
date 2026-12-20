// One tab, owned by one live session. The helper talks to Chrome over its
// private debugging pipe. No debugging port or persistent profile.
const { randomBytes } = require("node:crypto");
const { deflateSync: compress } = require("node:zlib");
const { createInterface } = require("node:readline");

function validateStart(request) {
  const { width, height, url } = request;
  if (
    ![width, height].every((n) => Number.isInteger(n) && !(n % 2) && n >= 320 && n <= 2400) ||
    width * height > 3 * 1024 * 1024
  )
    throw Error("viewport");
  const target = new URL(url);
  if (
    target.protocol !== "https:" ||
    target.hash ||
    target.username ||
    target.password ||
    !target.hostname.includes(".") ||
    /(?:^|\.)(?:local|localhost|internal|lan|invalid|test|ts\.net|home\.arpa|\d+)$/i.test(
      target.hostname,
    )
  )
    throw Error("destination");
  return target;
}

// Evaluated only in the isolated world. Do not expose the contents of
// password, payment or one-time-code controls to the reader.
function editable(field, view = window) {
  // Graphing and drawing tools keep focus in an invisible keyboard sink
  // even when the user operates their zoom or toolbar controls.
  if (!field) return false;
  const box = field.getBoundingClientRect();
  if (box.width < 8 || box.height < 8 || box.bottom <= 0 || box.right <= 0 ||
      box.left >= view.innerWidth || box.top >= view.innerHeight ||
      field.checkVisibility?.({ opacityProperty: true, visibilityProperty: true }) === false) return false;
  return (
    (field instanceof HTMLTextAreaElement ||
      (field instanceof HTMLInputElement &&
        ["text", "search", "url", "email", "tel", "number"].includes(field.type))) &&
    !field.disabled &&
    !field.readOnly &&
    field.value.length <= 1024 &&
    !/password|cc-|one-time-code/i.test(field.autocomplete)
  );
}

// Describe the visible input interior in the same physical pixels as the
// screenshot. Leave clipped, transformed and multiline fields to the editor.
function inputRect(el, scale, view = window) {
  if (el.tagName !== "INPUT") return null;
  const r = el.getBoundingClientRect();
  const style = view.getComputedStyle(el);
  if (style.transform !== "none" || style.writingMode !== "horizontal-tb" ||
      style.direction !== "ltr" || r.x < 0 || r.y < 0 ||
      r.right > view.innerWidth || r.bottom > view.innerHeight) return null;
  const zoom = el.currentCSSZoom || 1;
  const x = Math.round((r.x + el.clientLeft * zoom) * scale);
  const y = Math.round((r.y + el.clientTop * zoom) * scale);
  return { x, y, width: Math.round(el.clientWidth * zoom * scale), height: Math.round(el.clientHeight * zoom * scale) };
}

// Maps draws a 48px search bar around a 24px input. A finger on
// the padding should focus that input without stealing nearby buttons.
function mapSearchY(x, y, doc = document) {
  const hit = doc.elementFromPoint(x, y);
  if (!hit || hit.closest("button,a,input,[role=button]")) return y;
  for (const field of hit.querySelectorAll("input")) {
    if (field.disabled || field.readOnly || !["search", "text"].includes(field.type)) continue;
    if (!field.closest('[role="search"]') && field.getAttribute("role") !== "searchbox") continue;
    const box = field.getBoundingClientRect();
    if (x < box.left || x >= box.right || y < box.top - 16 || y > box.bottom + 16) continue;
    const centre = box.top + box.height / 2;
    if (doc.elementFromPoint(x, centre) === field) return centre;
  }
  return y;
}

// Fit a desktop layout once, before Chrome hit-tests any input. Leave
// responsive pages, authored zoom and subsequent reader zoom alone.
function fitDocument(view = window) {
  const { document: doc, innerWidth: width } = view;
  const root = doc.documentElement;
  const content = doc.scrollingElement?.scrollWidth;
  const zoom = Number(view.getComputedStyle(root).zoom);
  if (view.cobaltManualZoom || (!view.cobaltFit && (root.style.zoom || zoom !== 1))) return;
  if (view.cobaltFit && Math.abs(zoom - view.cobaltFit) > 0.001) return;
  if (content > width + 2 && content <= width * 3 * zoom) {
    view.cobaltFit = zoom * width / content;
    root.style.zoom = String(view.cobaltFit);
  }
}

// Bing can paint a header over an empty page even after the results
// are in the DOM. Check the captured pixels below the header.
function emptyResults(pixels) {
  return blankFrame(pixels.subarray(Math.floor(pixels.length / 3)));
}

// A wheel event zooms Maps but scrolls an ordinary document. Let Chrome
// reflow those documents at the new scale, keeping the focus point in view.
function zoomDocument(x, y, zoomIn, view = window) {
  const root = view.document.documentElement;
  const before = Number(view.getComputedStyle(root).zoom) || 1;
  const after = Math.max(view.cobaltFit || 0.75, Math.min(2, before + (zoomIn ? 0.25 : -0.25)));
  const ratio = after / before;
  const left = (view.scrollX + x) * ratio - x;
  const top = (view.scrollY + y) * ratio - y;
  view.cobaltManualZoom = true;
  root.style.zoom = String(after);
  view.scrollTo({ left, top, behavior: "instant" });
}

// A direct file link goes to the reader's confirmation dialog. Chrome
// never downloads the file or forwards cookies to the reader.
function fileLink(x, y, doc = document) {
  const link = doc.elementFromPoint(x, y)?.closest("a[href]");
  if (!link) return null;
  const url = new URL(link.href, doc.baseURI);
  if (url.protocol !== "https:" || url.origin !== doc.location.origin || url.username || url.password ||
      url.href.length > 4096 || !/\.(?:pdf|epub|txt|png|jpe?g)$/i.test(url.pathname)) return null;
  return url.href;
}

// Chrome's PDF viewer already paints at the device resolution. Emulating
// a high-DPI screen here leaves the viewer in one corner of the frame.
function liveViewport(target, width, height) {
  const pdf = /\.pdf$/i.test(target.pathname);
  const scale = pdf ? 1 : 2;
  return { pdf, scale, width: width / scale, height: height / scale };
}

// A delayed script can leave only the page background in the first
// screenshot. Each byte holds two grayscale pixels.
function blankFrame(pixels) {
  const first = pixels[0];
  return (first >> 4) === (first & 15) && pixels.every(byte => byte === first);
}

// An empty tile grid can appear well before Maps starts painting. Sample
// below the search bar so the controls alone don't count as a loaded map.
function emptyTiles(pixels) {
  const counts = new Uint32Array(16);
  let total = 0;
  for (let i = Math.floor(pixels.length / 5); i < pixels.length; i += 53) {
    counts[pixels[i] >> 4]++;
    total++;
  }
  return counts[0] > total * 0.025 || Math.max(...counts) > total * 0.94;
}

// Sample a thumbnail in the isolated world. Never send intermediate
// animation frames across the network or read a tainted canvas.
function canvasSample() {
  const canvases = document.getElementsByTagName("canvas");
  for (let i = 0; i < Math.min(8, canvases.length); i++) {
    const source = canvases[i];
    const r = source.getBoundingClientRect();
    if (r.width < 80 || r.height < 48 || r.bottom <= 0 || r.right <= 0 ||
        r.left >= innerWidth || r.top >= innerHeight || !source.width || !source.height) continue;
    try {
      const context = new OffscreenCanvas(48, 32).getContext("2d", { willReadFrequently: true });
      context.drawImage(source, 0, 0, 48, 32);
      const pixels = context.getImageData(0, 0, 48, 32).data;
      let hash = 0;
      for (const byte of pixels) hash = (Math.imul(hash, 31) + byte) | 0;
      return hash;
    } catch {
      // Cross-origin images can prevent readback. Use the usual screenshot.
      return null;
    }
  }
  return null;
}

async function settleCanvas(sample, sleep) {
  let previous = await sample();
  // Bound the wait for games, clocks and perpetual animations.
  for (let i = 0; previous !== null && i < 8; i++) {
    await sleep(100);
    const current = await sample();
    if (current === previous) return;
    previous = current;
  }
}

async function liveTab(child, start, commands) {
  const target = validateStart(start);
  const isMap = target.hostname === "www.google.com" && target.pathname.startsWith("/maps");
  const session = randomBytes(16).toString("hex");
  const w = start.width,
    h = start.height;
  const viewport = liveViewport(target, w, h);
  const { scale, pdf } = viewport;
  const send = protocol(child, () => {});
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const tab = (method, params) => send(method, params, sessionId);
  await send("Browser.setDownloadBehavior", { behavior: "deny" });
  await send("Browser.setPermission", { permission: { name: "geolocation" }, setting: "denied" });
  await tab("Emulation.setDeviceMetricsOverride", {
    width: viewport.width,
    height: viewport.height,
    deviceScaleFactor: scale,
    mobile: false,
  });
  await tab("Emulation.setEmulatedMedia", {
    features: [{ name: "prefers-reduced-motion", value: "reduce" }],
  });
  await tab("Network.enable");
  await tab("Network.setBlockedURLs", { urls: ["*.mp4", "*.webm"] });
  if (pdf) target.hash = "toolbar=0&view=FitH";
  const { frameId, errorText } = await tab("Page.navigate", { url: target.href });
  if (errorText) throw Error("navigation");
  let previous,
    revision = 0,
    field = null,
    download = null;
  async function world() {
    const { executionContextId: contextId } = await tab("Page.createIsolatedWorld", {
      frameId,
      worldName: "cobalt",
    });
    const evaluate = async (expression) => {
      const reply = await tab("Runtime.evaluate", {
        expression,
        contextId,
        awaitPromise: true,
        returnByValue: true,
      });
      if (reply.exceptionDetails) throw Error("document changed");
      return reply.result.value;
    };
    const href = await evaluate("location.href");
    if (new URL(href).origin !== target.origin) throw Error("origin changed");
    return { evaluate, href, contextId };
  }
  const mouse = (type, x, y, extra = {}) =>
    tab("Input.dispatchMouseEvent", { type, x, y, ...extra });
  async function command(r) {
    if (r.session !== session || r.revision !== revision) throw Error("stale frame");
    const current = await world();
    // Maps and other single-page apps update the URL after tiles settle.
    // A marker in the isolated world survives history.replaceState, but
    // cannot survive a navigation or be set by page script.
    if (
      current.contextId !== previous.contextId ||
      !(await current.evaluate("globalThis.cobaltDocument === true"))
    )
      throw Error("stale document");
    const { op } = r;
    download = null;
    const anchored = r.x !== undefined || r.y !== undefined;
    if (op === "tap" || op === "pan" || anchored) {
      if (![r.x, r.y].every(Number.isInteger) || r.x < 0 || r.y < 0 || r.x >= w || r.y >= h)
        throw Error("point");
    }
    if (op === "tap" || op === "pan") {
      const x = r.x / scale;
      let y = r.y / scale;
      if (op === "tap" && !isMap) {
        download = await current.evaluate(`(${fileLink.toString()})(${x}, ${y})`);
        if (download) return true;
      }
      if (isMap && op === "tap") {
        y = await current.evaluate(`(${mapSearchY.toString()})(${x}, ${y})`);
      }
      await mouse("mouseMoved", x, y);
      await mouse("mousePressed", x, y, { button: "left", buttons: 1, clickCount: 1 });
      const dx = op === "pan" ? viewport.width / 2 - x : 0,
        dy = op === "pan" ? viewport.height / 2 - y : 0;
      if (op === "pan") {
        for (let i = 1; i <= 12; i++) {
          await mouse("mouseMoved", x + (dx * i) / 12, y + (dy * i) / 12, {
            button: "left",
            buttons: 1,
          });
          await pause(16);
        }
        await pause(120);
      }
      await mouse("mouseReleased", x + dx, y + dy, { button: "left", clickCount: 1 });
    } else if (op === "dismiss") {
      if (field) await field.evaluate(`(() => {
        const el = globalThis.cobaltField;
        if (el && el === document.activeElement) el.blur();
      })()`);
    } else if (op === "type" || op === "submit") {
      if (
        !field ||
        typeof r.text !== "string" ||
        r.text.length > 1024 ||
        !(await field.evaluate(`(() => {
            const el = document.activeElement;
            if (el !== globalThis.cobaltField || !(${editable})(el)) return false;
            el.select(); return true;
          })()`))
      )
        throw Error("field changed");
      if (r.text) await tab("Input.insertText", { text: r.text });
      else {
        const key = { key: "Backspace", code: "Backspace", windowsVirtualKeyCode: 8 };
        await tab("Input.dispatchKeyEvent", { ...key, type: "rawKeyDown" });
        await tab("Input.dispatchKeyEvent", { ...key, type: "keyUp" });
      }
      if (op === "submit") {
        const key = { key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 };
        await tab("Input.dispatchKeyEvent", { ...key, type: "keyDown", text: "\r" });
        await tab("Input.dispatchKeyEvent", { ...key, type: "keyUp" });
      }
    } else if (op === "down" || op === "up") {
      await mouse("mouseWheel", viewport.width / 2, viewport.height / 2, {
        deltaX: 0,
        deltaY: (op === "up" ? -1 : 1) * Math.floor(viewport.height * 0.84),
      });
    } else if (op === "in" || op === "out") {
      const x = anchored ? r.x / scale : viewport.width / 2,
        y = anchored ? r.y / scale : viewport.height / 2;
      if (pdf) {
        const key = op === "in" ? "+" : "-";
        const event = { key, modifiers: 2, windowsVirtualKeyCode: key === "+" ? 187 : 189 };
        await tab("Input.dispatchKeyEvent", { ...event, type: "rawKeyDown" });
        await tab("Input.dispatchKeyEvent", { ...event, type: "keyUp" });
      } else if (isMap) {
        // Maps caps large individual wheel deltas. Four short ticks give
        // roughly one map level and a single e-ink update.
        for (let tick = 0; tick < 4; tick++) {
          if (tick) await pause(80);
          await mouse("mouseWheel", x, y, { deltaX: 0, deltaY: op === "in" ? -120 : 120 });
        }
      } else {
        await current.evaluate(`(${zoomDocument.toString()})(${anchored ? x : 0}, ${anchored ? y : 0}, ${op === "in"})`);
      }
    } else if (op === "back" || op === "forward") {
      const { currentIndex, entries } = await tab("Page.getNavigationHistory");
      const entry = entries[currentIndex + (op === "back" ? -1 : 1)];
      if (entry && new URL(entry.url).origin === target.origin)
        await tab("Page.navigateToHistoryEntry", { entryId: entry.id });
      else if (op === "back") return false;
    } else if (op !== "refresh") throw Error("unknown operation");
    return true;
  }
  async function frame(op) {
    // Capture after input has settled. A dynamic site may also be refreshed
    // manually without repeating the action that initiated the update.
    if (isMap) await mouse("mouseMoved", viewport.width - 8, Math.round(viewport.height / 3));
    else await mouse("mouseMoved", -1, -1);
    const editing = op === "tap" && !download &&
      await previous.evaluate(`(${editable})(document.activeElement)`).catch(() => false);
    if (isMap && op === "submit") {
      await pause(1400);
      for (let i = 0; i < 6; i++) {
        const page = await world();
        if (await page.evaluate(`(() => {
          const result = document.querySelector('[role="main"] h1, [role="feed"]');
          if (!result) return false;
          const photo = result.closest('[role="main"]')?.querySelector('img[width], img[src*="googleusercontent"]');
          return !photo || photo.complete;
        })()`)) break;
        await pause(200);
      }
    } else if (op === "start") {
      await pause(isMap ? 1900 : 1100);
    } else if (op === "submit") {
      await pause(850);
    } else if (!download && !editing && op !== "refresh") {
      await pause(op === "tap" ? 450 : isMap ? 500 : 250);
    }
    const doc = await world();
    // A dynamic page can become interactive while its controls still
    // lack styles or fonts. Never wait indefinitely for a slow resource.
    if (op === "start" && !isMap && !pdf) {
      for (let i = 0; i < 8; i++) {
        if (await doc.evaluate('document.readyState === "complete" && document.fonts.status === "loaded"')) break;
        await pause(200);
      }
    }
    if (!isMap && !pdf && !editing && !download && (op === "tap" || op === "start")) {
      await settleCanvas(() => doc.evaluate(`(${canvasSample})()`), pause);
    }
    const arriving = !pdf && !isMap && !editing && !download &&
      ["start", "submit", "tap", "back", "forward"].includes(op);
    const url = new URL(doc.href);
    const searchPage = arriving && url.hostname === "www.bing.com" && url.pathname === "/search";

    // Recheck layout after late styles arrive. Never replay the input.
    const deadline = Date.now() + (op === "submit" ? 5500 : 3500);
    let pixels;
    for (let attempt = 0; ; attempt++) {
      if (arriving || (op === "refresh" && !pdf && !isMap)) {
        await doc.evaluate(`(${fitDocument})()`);
      }
      const { data } = await tab("Page.captureScreenshot", { format: "png", fromSurface: true });
      const encoded = await doc.evaluate(
        "(" + eink.toString() + ")(" + JSON.stringify(data) + "," + w + "," + h + ")",
      );
      if (!encoded || (await doc.evaluate("location.origin")) !== target.origin)
        throw Error("frame changed");
      pixels = Buffer.from(encoded, "base64");
      if (editing || (searchPage ? Date.now() >= deadline : attempt >= 4)) break;
      const waiting = isMap ? emptyTiles(pixels) :
        searchPage ? emptyResults(pixels) : op === "start" && blankFrame(pixels);
      if (!waiting) break;
      await pause(350);
    }
    await doc.evaluate("globalThis.cobaltDocument = true");
    let value = null, input = null,
      search = false;
    field = null;
    if (!download && op === "tap" && (!previous || previous.contextId === doc.contextId)) {
      value = await doc.evaluate(`(() => {
        const el = document.activeElement;
        if (!(${editable})(el)) return null;
        globalThis.cobaltField = el;
        return el.value;
      })()`);
      if (value !== null) {
        field = doc;
        input = await doc.evaluate(`(${inputRect})(globalThis.cobaltField, ${scale})`);
        search = await doc.evaluate(`(() => {
          const el = globalThis.cobaltField;
          return el.type === "search" || el.getAttribute("role") === "searchbox" ||
            el.closest('[role="search"]') !== null || el.id === "searchboxinput";
        })()`);
      }
    }
    previous = doc;
    const meta = Buffer.from(
      JSON.stringify({
        session,
        revision: ++revision,
        width: w,
        height: h,
        origin: target.origin,
        address: (pdf ? doc.href.split("#")[0] : doc.href).slice(0, 4096),
        download,
        value,
        input,
        search,
      }),
    );
    const header = Buffer.alloc(4);
    header.writeUInt32LE(meta.length);
    return Buffer.concat([header, meta, compress(pixels)]);
  }
  await writeFrame(await frame("start"));
  for (;;) {
    const next = await Promise.race([
      commands.next(),
      pause(120000, { done: true }, { ref: false }),
    ]);
    if (next.done) return;
    const r = JSON.parse(next.value);
    if (r.op === "close" || !(await command(r))) return;
    let result;
    try {
      result = await frame(r.op);
    } catch (error) {
      // Navigation may replace the isolated world between Enter and
      // capture. Retry only on a new same-origin document.
      if (r.op !== "submit" || (await world()).contextId === previous.contextId) throw error;
      result = await frame(r.op);
    }
    await writeFrame(result);
  }
}

async function writeFrame(payload) {
  if (payload.length > 512 * 1024) throw Error("frame budget");
  const size = Buffer.alloc(4);
  size.writeUInt32LE(payload.length);
  if (!process.stdout.write(Buffer.concat([size, payload]))) await once(process.stdout, "drain");
}

async function liveMain() {
  const lines = createInterface({ input: process.stdin, crlfDelay: Infinity })[
    Symbol.asyncIterator
  ]();
  const first = JSON.parse((await lines.next()).value);
  validateStart(first);
  await withBrowser((child) => liveTab(child, first, lines), 15 * 60 * 1000);
}
module.exports.zoomDocument = zoomDocument;
module.exports.fitDocument = fitDocument;
module.exports.emptyResults = emptyResults;
module.exports.settleCanvas = settleCanvas;
module.exports.editable = editable;
module.exports.inputRect = inputRect;
module.exports.blankFrame = blankFrame;
module.exports.emptyTiles = emptyTiles;
module.exports.liveViewport = liveViewport;
module.exports.validateStart = validateStart;
module.exports.mapSearchY = mapSearchY;
module.exports.fileLink = fileLink;
if (process.env.KOBO_LIVE === "1")
  liveMain().then(
    () => process.exit(0),
    () => process.exit(1),
  );
