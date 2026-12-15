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
  if (!/^[a-z0-9.-]+:443$/i.test(target)) throw Error();
  const host = target.slice(0, -4);
  if (!host.includes(".") || net.isIP(host)) throw Error();
  const { address } = await dns.lookup(host, { family: 4 });
  if (blocked.check(address) || client.destroyed) throw Error();
  const remote = net.connect(443, address);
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
    if (buffer.length > 4 * 1024 * 1024) throw Error();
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
function snapshot(stillLoading) {
  if (document.readyState === "loading" || !document.body ||
      document.contentType !== "text/html") return;
  const text = document.body.innerText.trim();
  if (stillLoading(text, document.body)) return;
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

async function page(child, url) {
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
  await tab("Network.setBlockedURLs", { urls: ["*.woff*", "*.mp4", "*.webm"] });
  const { frameId, errorText } = await tab("Page.navigate", { url: url.href });
  if (errorText) throw Error();
  for (let attempt = 0; attempt < 12; attempt++) {
    await pause(attempt ? 250 : 1000);
    const { executionContextId } = await tab("Page.createIsolatedWorld", { frameId });
    const { result } = await tab("Runtime.evaluate", {
      expression: "(" + snapshot.toString() + ")(" + stillLoading.toString() + ")", contextId: executionContextId,
      returnByValue: true,
    });
    if (!result.value) continue;
    const status = documents.get(frameId);
    if (!(status >= 200 && status < 300)) return "";
    const { url: final, html } = result.value;
    if (new URL(final).origin !== url.origin || Buffer.byteLength(html) > 512 * 1024) return "";
    return html;
  }
  // The computer is reachable, but this page needs a native fetch.
  return "";
}

async function render(url) {
  if (url.protocol !== "https:" || url.username || url.password || url.port || url.search || url.hash) throw Error();
  const executable = process.env.KOBO_CHROMIUM || [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome",
    path.join(process.env.ProgramFiles || "C:\\Program Files", "Google/Chrome/Application/chrome.exe"),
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
      return await Promise.race([page(child, url), pause(8000).then(() => { throw Error(); }), closed.then(() => { throw Error(); })]);
    } finally {
      child.kill();
      await closed;
    }
  } finally {
    proxy.close();
    fs.rmSync(dir, { recursive: true, force: true, maxRetries: 3 });
  }
}

if (require.main === module || process.env.KOBO_SNAPSHOT_STDIN === "1") {
  render(new URL(fs.readFileSync(0, "utf8"))).then(html => {
    process.stdout.write(html, () => process.exit(0));
  }).catch(() => process.exit(1));
}
module.exports = { render, blocked, proxyServer, stillLoading };
