import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";

// The removal page lives in its own folder; its tests sit here so the same
// `node --test docs/install/*.test.mjs` that checks the installer runs them.
const script = await readFile(new URL("./remove/remove.js", import.meta.url), "utf8");
const html = await readFile(new URL("./remove/index.html", import.meta.url), "utf8");

// A folder tree held in memory, refusing missing entries the way File System
// Access does. `refuse` names entries whose removal the system turns down,
// and `unreadable` entries that are there but cannot be opened.
function directory(name, contents = {}, refuse = new Set(), unreadable = new Set()) {
  const entries = new Map(Object.entries(contents).map(([key, value]) => [key,
    typeof value === "string"
      ? { kind: "file", text: value, async getFile() { return new Blob([this.text]); } }
      : directory(key, value, refuse, unreadable)
  ]));
  return {
    name, kind: "directory",
    async queryPermission() { return "granted"; },
    async getDirectoryHandle(key) {
      if (entries.has(key) && unreadable.has(key)) throw new DOMException(key, "NotReadableError");
      const entry = entries.get(key);
      if (entry?.kind !== "directory") throw new DOMException(key, "NotFoundError");
      return entry;
    },
    async getFileHandle(key) {
      const entry = entries.get(key);
      if (entry?.kind !== "file") throw new DOMException(key, "NotFoundError");
      return entry;
    },
    async removeEntry(key) {
      if (!entries.has(key)) throw new DOMException(key, "NotFoundError");
      if (refuse.has(key)) throw new DOMException(key, "NoModificationAllowedError");
      entries.delete(key);
    },
    has(key) { return entries.has(key); }
  };
}

function reader(name, refuse = new Set()) {
  return directory(name, {
    ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n" },
    ".adds": {
      "cobalt-launch.sh": "#!/bin/sh\n",
      nm: { cobalt: "menu_item :main :Cobalt :cmd_spawn :quiet :/mnt/onboard/.adds/cobalt-launch.sh\n" },
      cobalt: { VERSION: "0.3.58\n", bin: { kobod: "binary" }, data: { draft: { "a.txt": "mine" } } }
    }
  }, refuse);
}

function page(picks) {
  function element() {
    return {
      dataset: {}, attributes: {}, handlers: {}, disabled: false, hidden: false, innerHTML: "",
      set textContent(value) {
        this.innerHTML = String(value).replaceAll("&", "&amp;").replaceAll("<", "&lt;")
          .replaceAll(">", "&gt;").replaceAll('"', "&quot;");
      },
      get textContent() { return this.innerHTML; },
      setAttribute(key, value) { this.attributes[key] = value; },
      removeAttribute(key) { delete this.attributes[key]; },
      addEventListener(event, handler) { this.handlers[event] = handler; }
    };
  }
  const nodes = new Map([...html.matchAll(/<[^>]*\bid="([^"]+)"[^>]*>/g)].map(([tag, id]) => {
    const node = element();
    node.disabled = /\sdisabled(?:\s|>)/.test(tag);
    return [`#${id}`, node];
  }));
  const context = createContext({
    document: { querySelector: selector => nodes.get(selector) || element(), createElement: element },
    window: { async showDirectoryPicker() { return picks.shift(); } }
  });
  runInContext(script, context, { filename: "remove.js" });
  return {
    node: selector => nodes.get(selector),
    click: selector => nodes.get(selector).handlers.click()
  };
}

async function version(drive) {
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  try {
    return await (await (await cobalt.getFileHandle("VERSION")).getFile()).text();
  } catch {
    return null;
  }
}

test("a reader is removed and the owner's data stays", async () => {
  const drive = reader("KOBOeReader");
  const ui = page([drive]);
  await ui.click("#remove-pick");
  assert.equal(ui.node("#remove-go").disabled, false);
  await ui.click("#remove-go");

  assert.match(ui.node("#remove-result").innerHTML, /Cobalt is off the reader/);
  assert.equal(await version(drive), null);
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(cobalt.has("data"), true);
});

test("an older copy that cannot be read is kept, and the page says it could not be checked", async () => {
  const drive = directory("KOBOeReader", {
    ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n" },
    ".adds": {
      "cobalt-launch.sh": "#!/bin/sh\n",
      cobalt: { VERSION: "0.3.58\n", bin: { kobod: "binary" } },
      "cobalt.prev": { data: { draft: { "a.txt": "the only copy" } } }
    }
  }, new Set(), new Set(["cobalt.prev"]));
  const ui = page([drive]);
  await ui.click("#remove-pick");
  await ui.click("#remove-go");

  assert.equal(await version(drive), null);
  assert.equal((await drive.getDirectoryHandle(".adds")).has("cobalt.prev"), true);
  assert.doesNotMatch(ui.node("#remove-result").innerHTML, /your data is still there/);
  assert.match(ui.node("#remove-result").innerHTML, /cobalt\.prev/);
});

test("an older copy that holds a stopped restore's set-aside data is kept", async () => {
  const drive = directory("KOBOeReader", {
    ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n" },
    ".adds": {
      cobalt: { VERSION: "0.3.58\n", bin: { kobod: "binary" } },
      "cobalt.prev": { ".restore-old": { data: { "a.txt": "before the restore" } } }
    }
  });
  const ui = page([drive]);
  await ui.click("#remove-pick");
  await ui.click("#remove-go");

  assert.match(ui.node("#remove-result").innerHTML, /Cobalt is off the reader/);
  assert.equal((await drive.getDirectoryHandle(".adds")).has("cobalt.prev"), true);
});

test("an older copy with nothing of the owner's in it goes", async () => {
  const drive = directory("KOBOeReader", {
    ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n" },
    ".adds": {
      cobalt: { VERSION: "0.3.58\n", bin: { kobod: "binary" } },
      "cobalt.prev": { bin: { kobod: "older binary" } }
    }
  });
  const ui = page([drive]);
  await ui.click("#remove-pick");
  await ui.click("#remove-go");

  assert.match(ui.node("#remove-result").innerHTML, /your data is still there/);
  assert.equal((await drive.getDirectoryHandle(".adds")).has("cobalt.prev"), false);
});

test("a drive refused after a reader was chosen leaves Remove dark, and the reader untouched", async () => {
  const first = reader("KOBOeReader");
  const stick = directory("USB STICK", { photos: {} });
  const ui = page([first, stick]);
  await ui.click("#remove-pick");
  assert.equal(ui.node("#remove-go").disabled, false);

  await ui.click("#remove-pick");
  assert.match(ui.node("#remove-note").innerHTML, /not a Kobo/);
  assert.equal(ui.node("#remove-go").disabled, true);
  assert.equal(ui.node("#step-go").attributes["aria-disabled"], "true");
  assert.equal(await version(first), "0.3.58\n");
});

test("a removal the system refuses is reported as not done", async () => {
  const drive = reader("KOBOeReader", new Set(["VERSION"]));
  const ui = page([drive]);
  await ui.click("#remove-pick");
  await ui.click("#remove-go");

  assert.doesNotMatch(ui.node("#remove-result").innerHTML, /off the reader/);
  assert.match(ui.node("#remove-result").innerHTML, /class="bad"/);
  assert.equal(await version(drive), "0.3.58\n");
  assert.equal(ui.node("#remove-go").disabled, false);
});

test("a removal stopped part way keeps the version, so choosing the reader again offers the rest", async () => {
  const drive = reader("KOBOeReader", new Set(["cobalt-launch.sh"]));
  const ui = page([drive, drive]);
  await ui.click("#remove-pick");
  await ui.click("#remove-go");
  assert.match(ui.node("#remove-result").innerHTML, /class="bad"/);
  assert.equal(await version(drive), "0.3.58\n");

  await ui.click("#remove-pick");
  assert.equal(ui.node("#remove-go").disabled, false);
});
