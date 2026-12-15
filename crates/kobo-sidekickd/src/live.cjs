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
    target.search ||
    target.hash ||
    target.port ||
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
function editable(field) {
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

// A wheel event zooms Maps but scrolls an ordinary document. Let Chrome
// reflow those documents at the new scale, keeping the focus point in view.
function zoomDocument(x, y, zoomIn) {
  const root = document.documentElement;
  const before = Number(getComputedStyle(root).zoom) || 1;
  const after = Math.max(0.75, Math.min(2, before + (zoomIn ? 0.25 : -0.25)));
  const ratio = after / before;
  const left = (scrollX + x) * ratio - x;
  const top = (scrollY + y) * ratio - y;
  root.style.zoom = String(after);
  scrollTo({ left, top, behavior: "instant" });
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

async function liveTab(child, start, commands) {
  const target = validateStart(start);
  const isMap = target.hostname === "www.google.com" && target.pathname.startsWith("/maps");
  const session = randomBytes(16).toString("hex");
  const w = start.width,
    h = start.height;
  const send = protocol(child, () => {});
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const tab = (method, params) => send(method, params, sessionId);
  await send("Browser.setDownloadBehavior", { behavior: "deny" });
  await send("Browser.setPermission", { permission: { name: "geolocation" }, setting: "denied" });
  await tab("Emulation.setDeviceMetricsOverride", {
    width: w / 2,
    height: h / 2,
    deviceScaleFactor: 2,
    mobile: false,
  });
  await tab("Network.enable");
  await tab("Network.setBlockedURLs", { urls: ["*.mp4", "*.webm"] });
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
      const x = r.x / 2;
      let y = r.y / 2;
      if (op === "tap" && !isMap) {
        download = await current.evaluate(`(${fileLink.toString()})(${x}, ${y})`);
        if (download) return true;
      }
      if (isMap && op === "tap") {
        y = await current.evaluate(`(${mapSearchY.toString()})(${x}, ${y})`);
      }
      await mouse("mouseMoved", x, y);
      await mouse("mousePressed", x, y, { button: "left", buttons: 1, clickCount: 1 });
      const dx = op === "pan" ? w / 4 - x : 0,
        dy = op === "pan" ? h / 4 - y : 0;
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
      await mouse("mouseWheel", w / 4, h / 4, {
        deltaX: 0,
        deltaY: (op === "up" ? -1 : 1) * Math.floor(h * 0.42),
      });
    } else if (op === "in" || op === "out") {
      const x = anchored ? r.x / 2 : w / 4,
        y = anchored ? r.y / 2 : h / 4;
      if (isMap) {
        // Maps caps large individual wheel deltas. Four short ticks give
        // roughly one map level and a single e-ink update.
        for (let tick = 0; tick < 4; tick++) {
          if (tick) await pause(80);
          await mouse("mouseWheel", x, y, { deltaX: 0, deltaY: op === "in" ? -120 : 120 });
        }
      } else {
        await current.evaluate(`(${zoomDocument.toString()})(${x}, ${y}, ${op === "in"})`);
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
    await pause(
      op === "start"
        ? isMap
          ? 3000
          : 1100
        : op === "submit"
          ? isMap
            ? 2500
            : 850
          : op === "tap"
            ? 450
            : isMap
              ? 1100
              : 250,
    );
    await mouse("mouseMoved", -1, -1);
    const doc = await world();
    const { data } = await tab("Page.captureScreenshot", { format: "png", fromSurface: true });
    const encoded = await doc.evaluate(
      "(" + eink.toString() + ")(" + JSON.stringify(data) + "," + w + "," + h + ")",
    );
    if (!encoded || (await doc.evaluate("location.origin")) !== target.origin)
      throw Error("frame changed");
    await doc.evaluate("globalThis.cobaltDocument = true");
    let value = null,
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
        address: doc.href.slice(0, 4096),
        download,
        value,
        search,
      }),
    );
    const header = Buffer.alloc(4);
    header.writeUInt32LE(meta.length);
    return Buffer.concat([header, meta, compress(Buffer.from(encoded, "base64"))]);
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
    await writeFrame(await frame(r.op));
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
module.exports.validateStart = validateStart;
module.exports.mapSearchY = mapSearchY;
module.exports.fileLink = fileLink;
if (process.env.KOBO_LIVE === "1")
  liveMain().then(
    () => process.exit(0),
    () => process.exit(1),
  );
