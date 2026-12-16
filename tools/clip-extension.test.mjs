import test from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import vm from "node:vm";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const extension = join(root, "extensions/clip");
const manifest = JSON.parse(readFileSync(join(extension, "manifest.json"), "utf8"));
const background = readFileSync(join(extension, "background.js"), "utf8");
const installer = readFileSync(join(root, "crates/kobo-cli/src/clip_install.rs"), "utf8");

function rustConstant(name) {
  const found = new RegExp(`pub const ${name}: &str = "([^"]+)";`).exec(installer);
  assert.ok(found, `${name} is declared in clip_install.rs`);
  return found[1];
}

test("the extension asks for exactly the five permissions it uses and no sites", () => {
  assert.deepEqual(
    [...manifest.permissions].sort(),
    ["activeTab", "contextMenus", "nativeMessaging", "notifications", "scripting"]
  );
  for (const wider of ["host_permissions", "optional_permissions", "optional_host_permissions", "content_scripts", "externally_connectable", "web_accessible_resources"]) {
    assert.equal(manifest[wider], undefined, `${wider} is not asked for`);
  }
});

test("the manifest is version 3 and runs the same background script in every browser", () => {
  assert.equal(manifest.manifest_version, 3);
  assert.equal(manifest.background.service_worker, "background.js");
  assert.deepEqual(manifest.background.scripts, ["background.js"]);
  assert.match(manifest.version, /^\d+\.\d+\.\d+$/);
  for (const icon of Object.values(manifest.icons)) {
    assert.ok(existsSync(join(extension, icon)), `${icon} is in the extension`);
  }
});

test("the pinned key gives the Chromium ID the host manifest lets in", () => {
  const digest = createHash("sha256").update(Buffer.from(manifest.key, "base64")).digest("hex");
  const id = [...digest.slice(0, 32)].map(hex => String.fromCharCode(97 + parseInt(hex, 16))).join("");
  assert.equal(id, rustConstant("CHROMIUM_ID"));
  assert.equal(manifest.browser_specific_settings.gecko.id, rustConstant("FIREFOX_ID"));
});

test("the extension talks to the host install registers, and to nothing on the network", () => {
  assert.ok(background.includes(`const HOST = "${rustConstant("HOST_NAME")}";`));
  for (const network of ["fetch(", "XMLHttpRequest", "WebSocket", "sendBeacon", "EventSource"]) {
    assert.ok(!background.includes(network), `background.js does not use ${network}`);
  }
  assert.doesNotThrow(() => new vm.Script(background, { filename: "background.js" }));
});

test("the right-click menu offers the page, a link and a selection", () => {
  for (const title of ["Send page to Kobo", "Send link to Kobo", "Send selection to Kobo"]) {
    assert.ok(background.includes(`title: "${title}"`), title);
  }
});

test("the toolbar button has no popup, so one click is the whole gesture", () => {
  assert.equal(manifest.action.default_title, "Send page to Kobo");
  assert.equal(manifest.action.default_popup, undefined);
  for (const icon of Object.values(manifest.action.default_icon)) {
    assert.ok(existsSync(join(extension, icon)), `${icon} is in the extension`);
  }
});

test("the one keyboard shortcut presses the toolbar button, in keys every browser accepts", () => {
  assert.deepEqual(Object.keys(manifest.commands), ["_execute_action"]);
  const keys = manifest.commands._execute_action.suggested_key;
  assert.deepEqual(keys, { default: "Alt+Shift+K" });
  // Chromium wants Ctrl or Alt in a shortcut and Firefox takes the same
  // spelling. No per-platform override, so the README can name one shortcut.
  assert.match(keys.default, /^(Ctrl|Alt)\+(Shift\+)?[A-Z0-9]$/);
  assert.ok(installer.includes(keys.default), "kobo clip install names the same keys");
});

// Runs background.js against a stand-in for the browser and hands back what
// it registered and what it did. `page` is what reading the tab answers;
// `readable: false` is a tab the browser will not let an extension read.
function loaded({ page = null, readable = true } = {}) {
  const listeners = {};
  const listen = name => ({ addListener: listener => { listeners[name] = listener; } });
  const did = { menus: [], scripts: [], sent: [], notices: [], badges: [], titles: [], closed: 0, timers: [] };
  const api = {
    runtime: {
      onInstalled: listen("installed"),
      onStartup: listen("startup"),
      getURL: path => `extension://${path}`,
      connectNative: host => ({
        onMessage: listen("reply"),
        onDisconnect: listen("gone"),
        postMessage: message => did.sent.push({ host, message }),
        disconnect() { did.closed += 1; }
      })
    },
    contextMenus: {
      removeAll: done => done(),
      create: menu => did.menus.push(menu),
      onClicked: listen("menu")
    },
    action: {
      onClicked: listen("action"),
      setBadgeText: ({ text }) => did.badges.push(text),
      setBadgeBackgroundColor() {},
      setTitle: ({ title }) => did.titles.push(title)
    },
    notifications: {
      clear: (id, done) => done(),
      create: (id, notice) => did.notices.push(notice)
    },
    scripting: {
      executeScript: call => {
        did.scripts.push(call);
        return readable ? Promise.resolve([{ result: page }]) : Promise.reject(new Error("not allowed"));
      }
    }
  };
  // Timers are held rather than run, so a test can say when time passes.
  const timers = {
    setTimeout: (run, ms) => did.timers.push({ run, ms }),
    clearTimeout() {}
  };
  vm.runInNewContext(background, { chrome: api, ...timers }, { filename: "background.js" });
  return { listeners, did };
}

// Lets the promise the script is read through settle.
const settled = () => new Promise(resolve => setImmediate(resolve));

// Values made inside the script, as plain data to compare.
const plain = value => JSON.parse(JSON.stringify(value));

const TAB = { id: 7, url: "https://example.org/tides", title: "Tides" };
const PAGE = { url: TAB.url, title: TAB.title, html: "<!DOCTYPE html>\n<html></html>", selection: "" };

test("a click on the toolbar button reads the page in its tab and hands it to kobo", async () => {
  const { listeners, did } = loaded({ page: PAGE });
  listeners.action(TAB);
  await settled();
  assert.equal(did.scripts.length, 1);
  assert.deepEqual(plain(did.scripts[0].target), { tabId: 7 });
  assert.equal(did.scripts[0].args, undefined);
  assert.equal(did.scripts[0].func.name, "capturePage");
  assert.deepEqual(plain(did.sent), [{ host: rustConstant("HOST_NAME"), message: PAGE }]);
  assert.equal(did.notices[0].title, "Sending to your Kobo");
});

test("a page the browser will not let the button read is sent by its address", async () => {
  const { listeners, did } = loaded({ readable: false });
  listeners.action(TAB);
  await settled();
  assert.deepEqual(plain(did.sent), [
    { host: rustConstant("HOST_NAME"), message: { url: TAB.url, title: TAB.title } }
  ]);
});

test("the button on a page that is not a web page says so and sends nothing", async () => {
  for (const tab of [{ id: 3, url: "chrome://extensions", title: "Extensions" }, { id: 4 }, undefined]) {
    const { listeners, did } = loaded({ page: PAGE });
    listeners.action(tab);
    await settled();
    assert.equal(did.scripts.length, 0);
    assert.equal(did.sent.length, 0);
    assert.equal(did.notices.at(-1).message, "Only web pages can be sent.");
  }
});

test("the menu still sends the page, a selection or a link, the link without reading the tab", async () => {
  const { listeners, did } = loaded({ page: PAGE });
  listeners.installed();
  assert.deepEqual(did.menus.map(menu => menu.id), ["send-page", "send-link", "send-selection"]);
  did.sent.length = 0;
  listeners.menu({ menuItemId: "send-selection", pageUrl: TAB.url, selectionText: "Spring tides" }, TAB);
  await settled();
  assert.equal(did.scripts[0].func.name, "captureSelection");
  listeners.menu({ menuItemId: "send-link", linkUrl: "https://example.org/other", linkText: "Other" }, TAB);
  await settled();
  assert.equal(did.scripts.length, 1);
  assert.deepEqual(plain(did.sent[1].message), { url: "https://example.org/other", title: "Other" });
});

test("a selection is read from the frame it was made in and sent as a selection of the page", async () => {
  const { listeners, did } = loaded({ page: "<p>Spring tides</p>" });
  listeners.menu({ menuItemId: "send-selection", pageUrl: TAB.url, frameId: 3, selectionText: "Spring tides" }, TAB);
  await settled();
  assert.deepEqual(plain(did.scripts[0].target), { tabId: 7, frameIds: [3] });
  assert.deepEqual(plain(did.sent[0].message), {
    kind: "selection", url: TAB.url, title: TAB.title, selection: "<p>Spring tides</p>"
  });
});

test("a selection the frame cannot hand over is sent as the text the browser saw, never as the page", async () => {
  for (const readable of [true, false]) {
    const { listeners, did } = loaded({ page: "", readable });
    listeners.menu({ menuItemId: "send-selection", pageUrl: TAB.url, frameId: 0, selectionText: "Neap <tides>" }, TAB);
    await settled();
    const message = plain(did.sent[0].message);
    assert.equal(message.kind, "selection");
    assert.equal(message.url, TAB.url);
    assert.match(message.selection, /Neap &lt;tides&gt;/);
    assert.equal(message.html, undefined);
  }
});

test("with nothing selected the menu says so and sends nothing", async () => {
  const { listeners, did } = loaded({ page: "" });
  listeners.menu({ menuItemId: "send-selection", pageUrl: TAB.url, frameId: 0, selectionText: "" }, TAB);
  await settled();
  assert.equal(did.sent.length, 0);
  assert.equal(did.notices.at(-1).message, "Nothing was selected.");
});

test("loading the extension and starting the browser say hello to kobo, and only hello", () => {
  for (const event of ["installed", "startup"]) {
    const { listeners, did } = loaded();
    listeners[event]();
    assert.deepEqual(plain(did.sent), [{ host: rustConstant("HOST_NAME"), message: { type: "hello" } }]);
    assert.equal(did.notices.length, 0, "a hello is not announced");
    assert.equal(did.badges.length, 0, "a hello leaves the button alone");
    listeners.reply({ type: "hello" });
    assert.equal(did.closed, 1, "the connection is closed once kobo answers");
    assert.doesNotThrow(() => listeners.gone(), "a host that is not set up yet is not an error");
  }
});

test("the toolbar button shows the outcome, so a send is seen with notifications turned off", async () => {
  const { listeners, did } = loaded({ page: PAGE });
  listeners.action(TAB);
  await settled();
  assert.equal(did.badges.at(-1), "\u2026");
  assert.equal(did.titles.at(-1), "Sending to your Kobo: Tides");
  assert.equal(did.timers.length, 0, "the sending mark stays until there is an outcome");
  listeners.reply({ type: "done", outcome: "landed", title: "Tides", message: "Landed on your Kobo: Tides" });
  assert.equal(did.badges.at(-1), "\u2713");
  assert.equal(did.titles.at(-1), "Landed on your Kobo: Tides");
  assert.equal(did.notices.at(-1).title, "Landed on your Kobo");
  // The outcome goes after a few seconds and the button reads as before.
  const [clear] = did.timers;
  assert.ok(clear.ms >= 3000 && clear.ms <= 15000, `${clear.ms} ms`);
  clear.run();
  assert.equal(did.badges.at(-1), "");
  assert.equal(did.titles.at(-1), manifest.action.default_title);
});

test("an article that replaced an older copy or was there already is said to be, not to have landed", async () => {
  for (const [landing, heading] of [["updated", "Updated on your Kobo"], ["already", "Already on your Kobo"], ["new", "Landed on your Kobo"], [undefined, "Landed on your Kobo"]]) {
    const { listeners, did } = loaded({ page: PAGE });
    listeners.action(TAB);
    await settled();
    listeners.reply({ type: "done", outcome: "landed", landing, title: "Tides", message: `${heading}: Tides` });
    assert.equal(did.badges.at(-1), "\u2713");
    assert.equal(did.titles.at(-1), `${heading}: Tides`, String(landing));
    assert.equal(did.notices.at(-1).title, heading, String(landing));
  }
});

test("a send that fails, or a page that cannot be sent, marks the button and says why in its title", async () => {
  const { listeners, did } = loaded({ page: PAGE });
  listeners.action({ id: 3, url: "chrome://extensions", title: "Extensions" });
  await settled();
  assert.equal(did.badges.at(-1), "!");
  assert.equal(did.titles.at(-1), "Could not send to your Kobo: Only web pages can be sent.");
  listeners.action(TAB);
  await settled();
  listeners.gone();
  assert.equal(did.badges.at(-1), "!");
  assert.match(did.titles.at(-1), /kobo clip install/);
});
