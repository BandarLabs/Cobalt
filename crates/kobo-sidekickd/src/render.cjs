// Embedded in Sidekick. No packages, browser profile, debugging port or shell.
// Receive one URL on stdin. A failed render produces no document.
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const net = require("node:net");
const dns = require("node:dns").promises;
const http = require("node:http");
const { spawn } = require("node:child_process");
const { once } = require("node:events");
const { setTimeout: pause } = require("node:timers/promises");

// Export to Reader asks for the whole page, as a browser holds it, for the
// clipper on this computer to make into a book. Browse asks for a snapshot
// small enough for the reader to lay out itself.
const ARTICLE = process.env.KOBO_ARTICLE === "1";
const PAGE_LIMIT = ARTICLE ? 4 * 1024 * 1024 : 512 * 1024;

const blocked = new net.BlockList();
for (const entry of [
  "0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8",
  "169.254.0.0/16", "172.16.0.0/12", "192.0.0.0/24", "192.0.2.0/24",
  "192.88.99.0/24", "192.168.0.0/16", "198.18.0.0/15", "198.51.100.0/24",
  "203.0.113.0/24", "224.0.0.0/3",
]) {
  const [ip, bits] = entry.split("/");
  blocked.addSubnet(ip, Number(bits));
}

// Apply the same policy to redirects, scripts and subresources. Dial the
// checked IP itself, leaving TLS and certificate validation to Chromium.
async function connect(target, client, head) {
  // Any port, but only on a public address: the check that keeps a page's
  // scripts off the owner's home network is the resolved address, not the port.
  const parts = /^([a-z0-9.-]+):(\d{1,5})$/i.exec(target);
  if (!parts) throw Error();
  const [, host, digits] = parts;
  const port = Number(digits);
  if (port < 1 || port > 65535 || !host.includes(".") || net.isIP(host)) throw Error();
  const { address } = await dns.lookup(host, { family: 4 });
  if (blocked.check(address) || client.destroyed) throw Error();
  const remote = net.connect(port, address);
  remote.on("error", () => client.destroy());
  client.on("close", () => remote.destroy());
  await once(remote, "connect");
  client.write("HTTP/1.1 200 Connection Established\r\n\r\n");
  remote.write(head);
  client.pipe(remote).pipe(client);
}

function proxyServer() {
  const proxy = http.createServer((_, res) => res.writeHead(403).end());
  proxy.maxConnections = 32;
  proxy.on("connect", (req, client, head) => {
    client.on("error", () => client.destroy());
    connect(req.url, client, head).catch(() => client.destroy());
  });
  return proxy;
}

function protocol(child, event) {
  const pending = new Map();
  let buffer = "", next = 0;
  child.stdio[4].setEncoding("utf8").on("data", chunk => {
    buffer += chunk;
    if (buffer.length > 4 * PAGE_LIMIT + 1024 * 1024) throw Error();
    let end;
    while ((end = buffer.indexOf("\0")) !== -1) {
      const msg = JSON.parse(buffer.slice(0, end));
      buffer = buffer.slice(end + 1);
      if (msg.method) event(msg);
      const reply = pending.get(msg.id);
      if (reply) {
        pending.delete(msg.id);
        if (msg.error) reply.reject(Error());
        else reply.resolve(msg.result);
      }
    }
  });
  return (method, params = {}, sessionId) => new Promise((resolve, reject) => {
    const id = ++next;
    pending.set(id, { resolve, reject });
    child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + "\0");
  });
}

function stillLoading(text, body) {
  if (!text) return true;
  // A canvas cannot travel in an HTML snapshot. Ignore its loading image
  // even when the surrounding toolbar already has labels and login links.
  if (body.querySelector('canvas') && body.querySelector('img[alt="Loading" i]') &&
      !body.querySelector('form[action],p,article,h1')) return true;
  if (text.length >= 256) return false;
  if (/^(loading|please wait|starting)[. …]*$/im.test(text)) return true;
  // Some script shells have only a spinner and toolbar buttons. Preserve
  // small documents with readable content or a real search destination.
  return !!body.querySelector('img[alt="Loading" i]') &&
    !body.querySelector('a[href],form[action],p,article,h1');
}

// Both functions run in an isolated world with the browser’s DOM methods.
function snapshot(stillLoading, whole, limit) {
  if (document.readyState === "loading" || !document.body ||
      document.contentType !== "text/html") return;
  const text = document.body.innerText.trim();
  if (stillLoading(text, document.body)) return;
  // The clipper finds lazy pictures in data- attributes, srcset and
  // noscript, so a page for it keeps all of them.
  if (whole) {
    const html = document.documentElement.outerHTML;
    if (html.length < limit) return { url: location.href, html };
    return;
  }
  const root = document.documentElement.cloneNode(true);
  // Keep the same style inputs that the native renderer sees. Removing
  // stylesheets flattens a rendered news table back into unrelated cells.
  root.querySelectorAll("script,noscript,link:not([rel~=stylesheet]),iframe,object,embed,template,svg,video,audio,[hidden]").forEach(n => n.remove());
  for (const el of root.querySelectorAll("*")) {
    for (const attr of [...el.attributes]) {
      if (/^(on|data-|srcset$)/i.test(attr.name) || attr.value.length > 4096)
        el.removeAttribute(attr.name);
    }
  }
  const html = root.outerHTML;
  if (html.length < 512 * 1024) return { url: location.href, html };
}

// Keep the Chrome renderer isolated. Only monochrome pixels and regular
// navigable links leave it. Dynamic controls stay in the HTML reader.
function geometry() {
  const root = document.scrollingElement;
  if (!root || root.scrollWidth > innerWidth + 2 || scrollY || scrollX) return;
  // Only anchors have hit targets in a capture. Prefer native forms if an
  // editable control is visible. An index with a search box below the fold
  // still offers the form through Reader.
  for (const field of document.querySelectorAll("input,textarea,select,[contenteditable=true]")) {
    const box = field.getBoundingClientRect();
    if (box.width && box.height && box.top < innerHeight && box.bottom > 0) return;
  }
  const links = [];
  for (const a of document.querySelectorAll("a[href]")) {
    if (!/^https?:$/.test(a.protocol) || a.href.length > 4096 || a.username || a.password) continue;
    for (const box of a.getClientRects()) {
      const { x, y, width, height } = box;
      if (width < 1 || height < 1 || x < 0 || y < 0 || x >= innerWidth || y >= root.scrollHeight) continue;
      if (y + height / 2 < innerHeight &&
          !a.contains(document.elementFromPoint(x + width / 2, y + height / 2))) continue;
      links.push([Math.round(x*2),Math.round(y*2),Math.round(width*2),Math.round(height*2),a.href]);
      if (links.length > 512) return;
    }
  }
  return { height: root.scrollHeight, links, url: location.href };
}

// Screen captures contain the page only. Convert in the isolated world,
// without injecting script into the site or trusting any page functions.
async function eink(data, width, height) {
  const bytes = Uint8Array.from(atob(data), c => c.charCodeAt(0));
  const image = await createImageBitmap(new Blob([bytes], { type: "image/png" }));
  if (image.width !== width || image.height !== height) return;
  const ctx = new OffscreenCanvas(width, height).getContext("2d");
  ctx.drawImage(image, 0, 0); image.close();
  const rgb = ctx.getImageData(0, 0, width, height).data;
  const grey = i => Math.round((77*rgb[i] + 150*rgb[i+1] + 29*rgb[i+2]) / 4352);
  const packed = new Uint8Array(width * height / 2);
  for (let i=0; i<packed.length; i++) packed[i] = (grey(8*i)<<4) | grey(8*i+4);
  let result = "";
  for (let i=0; i<packed.length; i+=8192) result += String.fromCharCode(...packed.subarray(i, i+8192));
  return btoa(result);
}

async function capture(tab, contextId, viewport, html, final) {
  const { deflateSync } = require("node:zlib");
  const evaluate = async expression => (await tab("Runtime.evaluate", {
    expression, contextId, awaitPromise: true, returnByValue: true,
  })).result.value;
  const measure = () => evaluate("(" + geometry.toString() + ")()");
  const layout = await measure();
  if (!layout || layout.url !== final) return;
  const [w, h] = viewport;
  const count = Math.ceil(layout.height * 2 / h);
  if (count < 1 || count > 10 || w*h*count > 16*1024*1024) return;
  const meta = Buffer.from(JSON.stringify({w,h,count,links:layout.links}));
  if (meta.length > 65536) return;
  const body = deflateSync(Buffer.from(html));
  const header = Buffer.alloc(12);
  header.write("CBP1"); header.writeUInt32LE(meta.length, 4); header.writeUInt32LE(body.length, 8);
  const parts = [header,meta,body];
  let total = header.length + meta.length + body.length;
  for (let i=0; i<count; i++) {
    const { data } = await tab("Page.captureScreenshot", {
      format: "png", captureBeyondViewport: true,
      clip: { x:0, y:i*h/2, width:w/2, height:h/2, scale:1 },
    });
    const pixels = await evaluate("(" + eink.toString() + ")(" + JSON.stringify(data) + "," + w + "," + h + ")");
    if (!pixels) return;
    const chunk = deflateSync(Buffer.from(pixels, "base64"));
    total += 4 + chunk.length;
    if (total > 512*1024) return;
    const len = Buffer.alloc(4); len.writeUInt32LE(chunk.length);
    parts.push(len,chunk);
  }
  if (JSON.stringify(layout) !== JSON.stringify(await measure())) return;
  return Buffer.concat(parts);
}

async function page(child, url) {
  const dims = (process.env.KOBO_VIEWPORT || "").split("x").map(Number);
  const viewport = dims.length === 2 && dims.every(n => Number.isInteger(n) && n >= 320 && n <= 2400 && !(n%2)) &&
    dims[0]*dims[1] <= 3*1024*1024 ? dims : null;
  const documents = new Map();
  const send = protocol(child, ({ method, params }) => {
    if (method === "Network.responseReceived" && params.type === "Document")
      documents.set(params.frameId, params.response.status);
  });
  const { targetId } = await send("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
  const tab = (method, params) => send(method, params, sessionId);
  await send("Browser.setDownloadBehavior", { behavior: "deny" });
  await tab("Network.enable");
  await tab("Network.setBlockedURLs", { urls: viewport ? ["*.mp4", "*.webm"] : ["*.woff*", "*.mp4", "*.webm"] });
  if (viewport) await tab("Emulation.setDeviceMetricsOverride", {
    width: viewport[0]/2, height: viewport[1]/2, deviceScaleFactor: 2, mobile: false,
  });
  const { frameId, errorText } = await tab("Page.navigate", { url: url.href });
  if (errorText) throw Error();
  for (let attempt = 0; attempt < 12; attempt++) {
    await pause(attempt ? 250 : 1000);
    const { executionContextId } = await tab("Page.createIsolatedWorld", { frameId });
    const { result } = await tab("Runtime.evaluate", {
      expression: "(" + snapshot.toString() + ")(" + stillLoading.toString() + "," + ARTICLE + "," + PAGE_LIMIT + ")",
      contextId: executionContextId,
      returnByValue: true,
    });
    if (!result.value) continue;
    const status = documents.get(frameId);
    if (!(status >= 200 && status < 300)) return "";
    const { url: final, html } = result.value;
    if (new URL(final).origin !== url.origin || Buffer.byteLength(html) > PAGE_LIMIT) return "";
    // The clipper resolves the page's pictures and links against where it
    // ended, so that address goes first, on a line of its own.
    if (ARTICLE) return final + "\n" + html;
    if (viewport) {
      const visual = await capture(tab, executionContextId, viewport, html, final).catch(() => null);
      if (visual) return visual;
    }
    return html;
  }
  // The computer is reachable, but this page needs a native fetch.
  return "";
}

async function render(url) {
  if (url.protocol !== "https:" || url.username || url.password || url.hash) throw Error();
  const run = child => page(child, url);
  if (ARTICLE) return withBrowser(run, 15000);
  // Sidekick answered, but Chrome ran out of time. An empty snapshot lets
  // Browse keep the local page without trying the same computer twice.
  return withBrowser(run, 8000, () => "");
}

async function withBrowser(run, timeout, onTimeout = () => { throw Error(); }) {
  // The helper passes the browser it found as KOBO_CHROMIUM. This list is
  // the same one, for a renderer started some other way. Any Chromium-based
  // browser drives the same way, so Edge and Brave serve as well as Chrome.
  const macApps = ["Google Chrome.app/Contents/MacOS/Google Chrome", "Chromium.app/Contents/MacOS/Chromium",
    "Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "Brave Browser.app/Contents/MacOS/Brave Browser"];
  const flatpaks = ["com.google.Chrome", "org.chromium.Chromium", "com.microsoft.Edge", "com.brave.Browser"];
  const windowsRoots = [process.env.ProgramFiles || "C:\\Program Files", process.env["ProgramFiles(x86)"],
    process.env.LOCALAPPDATA].filter(Boolean);
  const executable = process.env.KOBO_CHROMIUM || [
    ...macApps.map(app => path.join("/Applications", app)),
    ...macApps.map(app => path.join(os.homedir(), "Applications", app)),
    "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome", "/usr/bin/google-chrome-stable",
    "/usr/bin/microsoft-edge", "/usr/bin/brave-browser", "/opt/google/chrome/chrome", "/snap/bin/chromium",
    ...flatpaks.map(name => path.join("/var/lib/flatpak/exports/bin", name)),
    ...flatpaks.map(name => path.join(os.homedir(), ".local/share/flatpak/exports/bin", name)),
    ...windowsRoots.flatMap(root => ["Google/Chrome/Application/chrome.exe", "Microsoft/Edge/Application/msedge.exe",
      "BraveSoftware/Brave-Browser/Application/brave.exe"].map(file => path.join(root, file))),
  ].find(file => fs.existsSync(file));
  if (!executable) throw Error();
  const proxy = proxyServer().listen(0, "127.0.0.1");
  await once(proxy, "listening");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "cobalt-browse-"));
  try {
    const child = spawn(executable, [
      "--headless", "--no-first-run", "--disable-background-networking",
      "--disable-extensions", "--disable-sync", "--disable-quic", "--disable-breakpad",
      "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
      "--remote-debugging-pipe", "--user-data-dir=" + dir,
      "--proxy-server=http://127.0.0.1:" + proxy.address().port,
      "--proxy-bypass-list=<-loopback>", "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
      "about:blank",
    ], { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
    const closed = once(child, "close");
    try {
      const deadline = pause(timeout, null, { ref: false }).then(onTimeout);
      return await Promise.race([run(child), deadline, closed.then(() => { throw Error(); })]);
    } finally {
      child.kill();
      await closed;
    }
  } finally {
    proxy.close();
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
}

if (!process.env.KOBO_LIVE && (require.main === module || process.env.KOBO_SNAPSHOT_STDIN === "1")) {
  render(new URL(fs.readFileSync(0, "utf8"))).then(html => {
    process.stdout.write(html, () => process.exit(0));
  }).catch(() => process.exit(1));
}
module.exports = { render, snapshot, blocked, proxyServer, stillLoading, withBrowser, protocol, eink };
