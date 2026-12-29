import test from "node:test";
import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createContext, runInContext } from "node:vm";
import { createHash, webcrypto } from "node:crypto";

const script = await readFile(new URL("./install.js", import.meta.url), "utf8");
const html = await readFile(new URL("./index.html", import.meta.url), "utf8");
const payload = new TextEncoder().encode("test release archive");
const release = {
  version: "0.3.10", archive: "cobalt-KoboRoot.tgz", bytes: payload.length,
  sha256: createHash("sha256").update(payload).digest("hex"), nickelmenu: "0.6.0"
};
const betaPayload = new TextEncoder().encode("test beta release archive");
const betaRelease = {
  version: "0.3.12", archive: "beta/cobalt-KoboRoot.tgz", bytes: betaPayload.length,
  sha256: createHash("sha256").update(betaPayload).digest("hex"), nickelmenu: "0.6.0"
};

// An application package as the site serves it: magic, format, manifest
// length, a signature, the manifest and the executable. The page splits it
// into the three files the reader expects, so the test needs the real shape.
function bundle(id, manifest = `{"id":"${id}"}`, binary = `binary of ${id}`) {
  const manifestBytes = new TextEncoder().encode(manifest);
  const binaryBytes = new TextEncoder().encode(binary);
  const bytes = new Uint8Array(78 + manifestBytes.length + binaryBytes.length);
  bytes.set(new TextEncoder().encode("COBALTAP"), 0);
  const view = new DataView(bytes.buffer);
  view.setUint16(8, 1);
  view.setUint32(10, manifestBytes.length);
  bytes.fill(0xab, 14, 78);
  bytes.set(manifestBytes, 78);
  bytes.set(binaryBytes, 78 + manifestBytes.length);
  return bytes;
}
const feeds = bundle("rss");
const catalogue = [{
  id: "rss", name: "Feeds", summary: "Follow feeds.", bytes: feeds.length,
  sha256: createHash("sha256").update(feeds).digest("hex")
}];
const profiles = [
  { code: "N249", model: "Kobo Clara HD", firmware: ["4.38.23697"], ready: true },
  { code: "N506", model: "Tolino Shine 5", firmware: ["4.38.23697"], ready: false }
];

// What a test wants to happen in the middle of the page's own work: a call
// made as a file is written, so the page can be acted on while a write is in
// flight. Cleared by the test that set it.
const hooks = { onWrite: null, failRemoval: null };

// Exercise the shipped script and its registered click handlers without USB
// hardware. Handles retain writes in memory and reject missing entries like
// File System Access does on a fresh reader.
function directory(name, contents = {}) {
  const entries = new Map(Object.entries(contents).map(([key, value]) => [key,
    typeof value === "string" ? {
      kind: "file",
      bytes: new TextEncoder().encode(value),
      async getFile() { return new Blob([this.bytes]); },
      async createWritable() {
        return {
          write: async bytes => {
            // A hook may hand back other bytes, standing in for a write the
            // system reports as done but stores wrongly.
            const stored = hooks.onWrite ? await hooks.onWrite(key, bytes) : undefined;
            this.bytes = stored ?? bytes;
          },
          close: async () => {}
        };
      }
    } : directory(key, value)
  ]));
  return {
    name, kind: "directory",
    async queryPermission() { return "granted"; },
    async getDirectoryHandle(key, options = {}) {
      if (!entries.has(key) && options.create) entries.set(key, directory(key));
      const entry = entries.get(key);
      if (entry?.kind !== "directory") throw new DOMException(key, "NotFoundError");
      return entry;
    },
    async getFileHandle(key, options = {}) {
      if (!entries.has(key) && options.create) {
        const source = directory("", { [key]: "" });
        entries.set(key, await source.getFileHandle(key));
      }
      const entry = entries.get(key);
      if (entry?.kind !== "file") throw new DOMException(key, "NotFoundError");
      return entry;
    },
    async removeEntry(key) {
      if (!entries.has(key)) throw new DOMException(key, "NotFoundError");
      if (hooks.failRemoval && hooks.failRemoval.key === key) throw hooks.failRemoval.error;
      entries.delete(key);
    },
    has(key) { return entries.has(key); },
    async *entries() { yield* entries; }
  };
}

async function textOf(folder, name) {
  return (await (await folder.getFileHandle(name)).getFile()).text();
}

// The catalogue loads behind the download rather than holding it up, so a
// test that wants the loaded catalogue lets that happen first.
function settled() {
  return new Promise(resolve => setTimeout(resolve, 5));
}

function reader(extra = {}, serial = "N249000000000", firmware = "4.38.23697") {
  return directory("KOBOeReader", { ".kobo": { version: `${serial},4.1.15,${firmware}\n` }, ...extra });
}

function page(drive = reader(), { devices, pickerError, beta, apps = [], bundles = {}, gate = {} } = {}) {
  function element() {
    return {
      dataset: {}, attributes: {}, handlers: {}, children: [], style: {},
      disabled: false, hidden: false, checked: false, innerHTML: "",
      set textContent(value) {
        this.innerHTML = String(value).replaceAll("&", "&amp;").replaceAll("<", "&lt;")
          .replaceAll(">", "&gt;").replaceAll('"', "&quot;");
      },
      get textContent() { return this.innerHTML; },
      setAttribute(name, value) { this.attributes[name] = value; },
      removeAttribute(name) { delete this.attributes[name]; },
      addEventListener(name, handler) { this.handlers[name] = handler; },
      querySelector() { return element(); },
      append(...added) { this.children.push(...added); },
      replaceChildren() { this.children = []; }
    };
  }
  const nodes = new Map([...html.matchAll(/<[^>]*\bid="([^"]+)"[^>]*>/g)].map(([tag, id]) => {
    const node = element();
    node.disabled = /\sdisabled(?:\s|>)/.test(tag);
    node.checked = /\schecked(?:\s|>)/.test(tag);
    if (tag.includes('aria-disabled="true"')) node.attributes["aria-disabled"] = "true";
    return [`#${id}`, node];
  }));
  const consent = element();
  // What the catalogue step has ticked, standing in for the checked inputs the
  // page would otherwise query out of the application list.
  const ticked = [];
  // Every address the page asked for, in order.
  const fetched = [];
  const context = createContext({
    document: {
      querySelector(selector) {
        if (selector === "#untested-ok") {
          return nodes.get("#pick-note").innerHTML.includes('id="untested-ok"') ? consent : null;
        }
        return nodes.get(selector) || null;
      },
      querySelectorAll() { return ticked; },
      createElement: element
    },
    window: {
      async showDirectoryPicker(options) {
        assert.equal(options.mode, "readwrite");
        if (pickerError) throw pickerError;
        return drive;
      },
      FileSystemFileHandle: { prototype: { createWritable() {} } },
      FileSystemDirectoryHandle: { prototype: { getDirectoryHandle() {} } }
    },
    async fetch(url) {
      fetched.push(url);
      if (url === "devices.json") return devices ? devices() : Response.json(profiles);
      if (url === "manifest.json") return Response.json(release);
      // A download the test holds open, to act on the page while it is in
      // flight.
      if (url === release.archive) {
        if (gate.archive) await gate.archive;
        return new Response(payload);
      }
      if (url === "beta/manifest.json") {
        return beta ? Response.json(betaRelease) : new Response("missing", { status: 404 });
      }
      if (beta && url === betaRelease.archive) return new Response(betaPayload);
      if (url === "apps.json") return Response.json(apps);
      const packaged = url.match(/^apps\/([a-z-]+)\.cobalt-app$/);
      if (packaged && bundles[packaged[1]]) return new Response(bundles[packaged[1]]);
      throw new Error(`Unexpected fetch: ${url}`);
    },
    TextEncoder, TextDecoder, crypto: webcrypto
  });
  runInContext(script, context, { filename: "install.js" });
  return {
    node: selector => nodes.get(selector), consent,
    click: selector => nodes.get(selector).handlers.click(),
    evaluate: expression => runInContext(expression, context),
    // Chooses a channel the way a click on its radio would: the browser
    // unticks the other one before the change event fires.
    choose(channel) {
      nodes.get("#channel-stable").checked = channel === "stable";
      nodes.get("#channel-beta").checked = channel === "beta";
      nodes.get(`#channel-${channel}`).handlers.change();
    },
    tick: id => ticked.push({ value: id }),
    fetched,
    // The installed list's rows, each a name and, where allowed, a Remove.
    rows: () => nodes.get("#installed").children.map(row => ({
      row,
      name: row.children[0]?.innerHTML,
      remove: row.children[1] ?? null
    }))
  };
}

function assertConnected(ui) {
  assert.equal(ui.node("#step-connect").dataset.state, "done");
  assert.equal(ui.node("#step-download").attributes["aria-disabled"], undefined);
  assert.equal(ui.node("#fetch").disabled, false);
}

test("a fresh Clara HD advances from selection through verified download and write", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /Cobalt is not installed yet/);
  assert.match(ui.node("#pick-note").innerHTML, /Kobo Clara HD, firmware 4.38.23697/);
  await assert.rejects(drive.getDirectoryHandle(".adds"), { name: "NotFoundError" });

  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, false);
  assert.match(ui.node("#fetch-note").innerHTML, /0.3.10 verified/);
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  assert.equal(ui.node("#step-finish").attributes["aria-disabled"], undefined);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await (await (await system.getFileHandle("KoboRoot.tgz")).getFile()).text(), "test release archive");
  const adds = await drive.getDirectoryHandle(".adds");
  const nm = await adds.getDirectoryHandle("nm");
  assert.match(await (await (await nm.getFileHandle("cobalt")).getFile()).text(), /menu_item :main :Cobalt/);
});

test("existing version and apps are read, excluding staging directories and files", async () => {
  const ui = page(reader({ ".adds": { cobalt: {
    VERSION: " 0.3.9\n", apps: { rss: {}, "rss.next": {}, "rss.prev": {}, "notes.txt": "" }
  } } }));
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /Cobalt 0.3.9 installed/);
  assert.deepEqual(Array.from(ui.evaluate("installedApps")), ["rss"]);
  await ui.click("#fetch");
  assert.match(ui.node("#fetch-note").innerHTML, /This reader has 0.3.9/);
});

for (const [name, devices] of [
  ["HTTP error", () => new Response("missing", { status: 404 })],
  ["network error", () => { throw new Error("offline"); }],
  ["invalid JSON", () => new Response("invalid JSON")]
]) {
  test(`device profile ${name} does not block drive selection`, async () => {
    const ui = page(reader(), { devices });
    await ui.click("#pick");
    assertConnected(ui);
  });
}

test("an untested model still requires consent before writing", async () => {
  const ui = page(reader({}, "N999000000000"));
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /has not been tested/);
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, true);
  ui.consent.checked = true;
  ui.consent.handlers.change();
  assert.equal(ui.node("#write").disabled, false);
});

test("an ordinary drive is refused", async () => {
  const ui = page(directory("USB"));
  await ui.click("#pick");
  assert.equal(ui.node("#fetch").disabled, true);
  assert.match(ui.node("#pick-note").innerHTML, /it is not a Kobo/);
});

test("picker cancellation leaves download disabled", async () => {
  const ui = page(reader(), { pickerError: new DOMException("cancelled", "AbortError") });
  await ui.click("#pick");
  assert.equal(ui.node("#fetch").disabled, true);
  assert.equal(ui.node("#pick-note").innerHTML, "");
});

test("denied write permission leaves download disabled", async () => {
  const drive = reader();
  drive.queryPermission = async () => "denied";
  drive.requestPermission = async () => "denied";
  const ui = page(drive);
  await ui.click("#pick");
  assert.equal(ui.node("#fetch").disabled, true);
  assert.match(ui.node("#pick-note").innerHTML, /Writing was not allowed/);
});

for (const firmware of ["5.1.184318", "5.0.0", "3.19.5761", "", "unknown", "4.38", "4.38.", "4..23697", ".38.23697"]) {
  test(`firmware ${JSON.stringify(firmware)} is refused before anything is offered`, async () => {
    const drive = reader({}, "N249000000000", firmware);
    const ui = page(drive);
    await ui.click("#pick");
    assert.notEqual(ui.node("#step-connect").dataset.state, "done");
    assert.equal(ui.node("#fetch").disabled, true);
    assert.equal(ui.node("#write").disabled, true);
    assert.match(ui.node("#pick-note").innerHTML, /can only be started on 4\.x firmware/);
    assert.match(ui.node("#pick-note").innerHTML, /Nothing was written/);
    assert.doesNotMatch(ui.node("#pick-note").innerHTML, /untested-ok/);
    assert.equal(ui.evaluate("drive"), null);
    await assert.rejects(drive.getDirectoryHandle(".adds"), { name: "NotFoundError" });
  });
}

test("a refused reader disarms one chosen earlier in the same visit", async () => {
  let drive = reader();
  const ui = page({
    get name() { return drive.name; },
    queryPermission: () => drive.queryPermission(),
    getDirectoryHandle: (...args) => drive.getDirectoryHandle(...args),
    getFileHandle: (...args) => drive.getFileHandle(...args),
    entries: () => drive.entries()
  });
  await ui.click("#pick");
  assertConnected(ui);
  drive = reader({}, "N249000000000", "5.1.184318");
  await ui.click("#pick");
  assert.equal(ui.evaluate("drive"), null);
  assert.equal(ui.node("#fetch").disabled, true);
  assert.equal(ui.node("#step-download").attributes["aria-disabled"], "true");
});

function trialReader(prefix, product) {
  const version = `${prefix}412345678,4.1.15,4.38.23852,4.1.15,4.1.15,00000000-0000-0000-0000-000000000${product}\n`;
  return reader({ ".kobo": { version } });
}

for (const [prefix, product, model] of [
  ["N782", 377, "Kobo Forma"], ["N782", 380, "Kobo Forma 32 GB"],
  ["N236", 379, "Kobo Aura Edition 2 v2"], ["N867", 378, "Kobo Aura H2O Edition 2 v2"]
]) {
  test(`product ${product} explains recovery and needs consent without a catalogue`, async () => {
    const drive = trialReader(prefix, product);
    const ui = page(drive, { devices: () => new Response("offline", { status: 503 }) });
    await ui.click("#pick");
    assertConnected(ui);
    const message = ui.node("#pick-note").innerHTML;
    assert.ok(message.includes(`Experimental support for ${model}.`));
    assert.ok(message.includes(product === 377 ? "buttons on the right" : "calibrate touch"));
    assert.match(message, /power button for at least 10 seconds/);
    assert.doesNotMatch(message, /412345678/);
    await ui.click("#fetch");
    assert.equal(ui.node("#write").disabled, true);
    await ui.click("#write");
    await assert.rejects(drive.getDirectoryHandle(".adds"), { name: "NotFoundError" });
    ui.consent.checked = true;
    ui.consent.handlers.change();
    assert.equal(ui.node("#write").disabled, false);
  });
}

for (const [prefix, product, other] of [["N236", 379, 378], ["N867", 378, 379]]) {
  test(`the ${prefix} trial requires matching serial and product evidence`, async () => {
    for (const drive of [
      reader({}, `${prefix}412345678`, "4.38.23852"),
      trialReader(prefix, other),
      trialReader(prefix, 999),
      trialReader(prefix + "410", product),
      trialReader(prefix + "419", product),
      reader({ ".kobo": { version: `${prefix},4.1.15,4.38.23852,${product}` } })
    ]) {
      const ui = page(drive);
      await ui.click("#pick");
      const note = ui.node("#pick-note").innerHTML;
      assert.match(note, /Could not verify the Aura revision/);
      assert.doesNotMatch(note, /untested-ok|Experimental support/);
      assert.equal(ui.evaluate("drive"), null);
      assert.equal(ui.node("#fetch").disabled, true);
      assert.equal(ui.node("#write").disabled, true);
    }
  });
}

test("a different Aura revision after confirmation cannot receive the archive", async () => {
  const drive = trialReader("N236", 379);
  const ui = page(drive);
  await ui.click("#pick");
  ui.consent.checked = true;
  ui.consent.handlers.change();
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, false);
  const system = await drive.getDirectoryHandle(".kobo");
  const version = await system.getFileHandle("version");
  version.bytes = new TextEncoder().encode("N236410123456,4.1.15,4.38.23852,379");
  await ui.click("#write");
  assert.equal(ui.evaluate("drive"), null);
  assert.equal(system.has("KoboRoot.tgz"), false);
  assert.equal(drive.has(".adds"), false);
});

test("a zero-filled product ID does not identify an Aura revision", async () => {
  const ui = page(trialReader("N867", "000"));
  await ui.click("#pick");
  assert.match(ui.node("#pick-note").innerHTML, /Could not verify the Aura revision/);
});

test("the installer can read a Kobo on Chromium versions without Array.at", async () => {
  const ui = page(trialReader("N782", 377));
  ui.evaluate("Array.prototype.at = undefined");
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /buttons on the right/);
});

test("only a ready catalogue entry for the exact Forma and firmware branch ends the trial", async () => {
  const forma = { code: "N782", model: "Kobo Forma", productId: 377, ready: true, firmware: ["4.38.23828"] };
  for (const [drive, entry, tested] of [
    [trialReader("N782", 377), forma, true],
    [trialReader("N782", 377), { ...forma, ready: false }, false],
    [trialReader("N782", 377), { ...forma, firmware: ["4.39.1"] }, false],
    [trialReader("N782", 380), forma, false],
    [reader({}, "N782412345678"), forma, false],
    [trialReader("N782", 380), { ...forma, productId: undefined }, false],
    [trialReader("N782", 380), { ...forma, productId: 380 }, true]
  ]) {
    const ui = page(drive, { devices: () => Response.json([entry]) });
    await ui.click("#pick");
    const note = ui.node("#pick-note").innerHTML;
    assert.equal(note.includes("have been tested"), tested, note);
    assert.equal(note.includes("Experimental support"), !tested, note);
    assert.equal(note.includes("untested-ok"), !tested, note);
    await ui.click("#fetch");
    assert.equal(ui.node("#write").disabled, !tested);
  }
});

test("all unsupported display products are refused before offering an install", async () => {
  for (const product of [310, 320, 330, 340, 350, 360, 370, 371, 372, 373, 374, 375, 381, 383, 387]) {
    const drive = trialReader("N999", product);
    const ui = page(drive, { devices: () => new Response("offline", { status: 503 }) });
    await ui.click("#pick");
    const message = ui.node("#pick-note").innerHTML;
    assert.match(message, product === 383 || product === 387 ? /Allwinner/ : /older display driver/);
    assert.doesNotMatch(message, /untested-ok/);
    assert.equal(ui.node("#fetch").disabled, true);
    assert.equal(ui.node("#write").disabled, true);
    assert.equal(ui.evaluate("drive"), null);
    assert.equal(drive.has(".adds"), false);
    assert.equal((await drive.getDirectoryHandle(".kobo")).has("KoboRoot.tgz"), false);
  }
});

test("an unlisted product between known older IDs still gets the usual device checks", async () => {
  const ui = page(trialReader("N999", 351));
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /untested-ok/);
});

test("a tested model on an untested firmware branch asks for consent", async () => {
  const ui = page(reader({}, "N249000000000", "4.41.23145"));
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /tested on firmware 4\.38\.x, not on this one/);
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, true);
  ui.consent.checked = true;
  ui.consent.handlers.change();
  assert.equal(ui.node("#write").disabled, false);
});

test("a profile still awaiting review is not called tested", async () => {
  const ui = page(reader({}, "N506000000000"));
  await ui.click("#pick");
  assertConnected(ui);
  assert.match(ui.node("#pick-note").innerHTML, /not been fully tested/);
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, true);
});

test("the untested-model message lists only ready models", async () => {
  const ui = page(reader({}, "N999000000000"));
  await ui.click("#pick");
  assert.match(ui.node("#pick-note").innerHTML, /tested are: Kobo Clara HD\./);
  assert.doesNotMatch(ui.node("#pick-note").innerHTML, /Tolino/);
});

// A drive whose contents can be swapped between picks, so one visit can choose
// two readers in turn the way somebody with two Kobos would.
function swappable(first) {
  const current = { drive: first };
  return {
    current,
    handle: {
      get name() { return current.drive.name; },
      queryPermission: () => current.drive.queryPermission(),
      getDirectoryHandle: (...args) => current.drive.getDirectoryHandle(...args),
      getFileHandle: (...args) => current.drive.getFileHandle(...args),
      entries: () => current.drive.entries()
    }
  };
}

for (const [name, serial, firmware] of [
  ["an untested firmware branch", "N249000000000", "4.41.23145"],
  ["a profile awaiting review", "N506000000000", "4.38.23697"],
  ["an unknown model", "N999000000000", "4.38.23697"]
]) {
  test(`choosing ${name} after a download disarms Write until consent`, async () => {
    const tested = reader();
    const swap = swappable(tested);
    const ui = page(swap.handle);
    await ui.click("#pick");
    await ui.click("#fetch");
    assert.equal(ui.node("#write").disabled, false);

    const untested = reader({}, serial, firmware);
    swap.current.drive = untested;
    await ui.click("#pick");
    assertConnected(ui);
    assert.match(ui.node("#pick-note").innerHTML, /untested-ok/);
    assert.equal(ui.node("#write").disabled, true);

    // Even a click that reached the handler writes nothing without consent.
    await ui.click("#write");
    await assert.rejects(untested.getDirectoryHandle(".adds"), { name: "NotFoundError" });
    const system = await untested.getDirectoryHandle(".kobo");
    await assert.rejects(system.getFileHandle("KoboRoot.tgz"), { name: "NotFoundError" });

    ui.consent.checked = true;
    ui.consent.handlers.change();
    assert.equal(ui.node("#write").disabled, false);
  });
}

test("choosing a tested reader after a download keeps the release ready to write", async () => {
  const swap = swappable(reader({}, "N999000000000"));
  const ui = page(swap.handle);
  await ui.click("#pick");
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, true);
  swap.current.drive = reader();
  await ui.click("#pick");
  assert.doesNotMatch(ui.node("#pick-note").innerHTML, /untested-ok/);
  assert.equal(ui.node("#write").disabled, false);
});

for (const [name, drive] of [
  ["an ordinary drive", directory("USB")],
  ["a reader that refuses writing", Object.assign(reader(), {
    queryPermission: async () => "denied", requestPermission: async () => "denied"
  })]
]) {
  test(`${name} chosen after a download disarms the reader before it`, async () => {
    const swap = swappable(reader());
    const ui = page(swap.handle);
    await ui.click("#pick");
    await ui.click("#fetch");
    swap.current.drive = drive;
    await ui.click("#pick");
    assert.equal(ui.evaluate("drive"), null);
    assert.equal(ui.node("#write").disabled, true);
    assert.equal(ui.node("#fetch").disabled, true);
  });
}

test("installed applications are listed by identity until the catalogue names them, and reserved ones get no Remove", async () => {
  const ui = page(reader({ ".adds": { cobalt: {
    VERSION: "0.3.9\n", apps: { rss: {}, launcher: {}, "rss.prev": {} }
  } } }), { apps: catalogue });
  await ui.click("#pick");
  assert.equal(ui.node("#installed").hidden, false);
  assert.deepEqual(ui.rows().map(({ name, remove }) => [name, remove !== null]),
    [["launcher", false], ["rss", true]]);
  assert.equal(ui.rows()[1].remove.innerHTML, "Remove");

  await ui.click("#fetch");
  await settled();
  assert.deepEqual(ui.rows().map(({ name }) => name), ["launcher", "Feeds"]);
});

test("a reader with nothing installed shows no list", async () => {
  const ui = page(reader());
  await ui.click("#pick");
  assert.equal(ui.node("#installed").hidden, true);
  assert.equal(ui.node("#installed-lede").hidden, true);
});

test("removing an application records the removal before deleting its folder and staged copies, and keeps its data", async () => {
  const drive = reader({ ".adds": { cobalt: {
    VERSION: "0.3.9\n",
    apps: { rss: { "manifest.json": "{}", bin: { "kobo-rss": "x" } }, "rss.prev": { "manifest.json": "{}" }, sudoku: {} },
    data: { rss: { "feeds.opml": "kept" } }
  } } });
  const ui = page(drive);
  await ui.click("#pick");
  const { remove } = ui.rows().find(({ name }) => name === "rss");

  // The first click only arms the button and names what would go.
  await remove.handlers.click();
  assert.equal(remove.innerHTML, "Remove rss");
  const apps = await (await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt")).getDirectoryHandle("apps");
  assert.equal(apps.has("rss"), true);

  await remove.handlers.click();
  assert.equal(apps.has("rss"), false);
  assert.equal(apps.has("rss.prev"), false);
  assert.equal(apps.has("sudoku"), true);
  assert.equal(await textOf(apps, "rss.uninstalled"), "committed\n");
  const data = await (await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt")).getDirectoryHandle("data");
  assert.equal(await textOf(await data.getDirectoryHandle("rss"), "feeds.opml"), "kept");
  assert.deepEqual(Array.from(ui.evaluate("installedApps")), ["sudoku"]);
  assert.match(ui.rows()[0].row.innerHTML, /rss removed\. Its data stays on the reader\./);
});

test("installing an application clears a removal recorded for it", async () => {
  const drive = reader({ ".adds": { cobalt: { VERSION: "0.3.9\n", apps: { "rss.uninstalled": "committed\n" } } } });
  const ui = page(drive, { apps: catalogue, bundles: { rss: feeds } });
  await ui.click("#pick");
  await ui.click("#fetch");
  ui.tick("rss");
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  const apps = await (await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt")).getDirectoryHandle("apps");
  assert.equal(apps.has("rss.uninstalled"), false);
  const rss = await apps.getDirectoryHandle("rss");
  assert.equal(await textOf(rss, "manifest.json"), '{"id":"rss"}');
  assert.equal(await textOf(await rss.getDirectoryHandle("bin"), "kobo-rss"), "binary of rss");
  assert.match(await textOf(rss, "manifest.json.sig"), /^(ab){64}\n$/);
});

test("choosing Beta downloads the Beta release and records the channel with both switches on", async () => {
  const drive = reader();
  const ui = page(drive, { beta: true });
  await ui.click("#pick");
  assert.equal(ui.node("#channel-stable").checked, true);
  ui.choose("beta");
  assert.match(ui.node("#channel-note").innerHTML, /keeps updating from Beta/);
  await ui.click("#fetch");
  assert.match(ui.node("#fetch-note").innerHTML, /Cobalt 0\.3\.12 \(Beta\) verified/);
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  assert.match(ui.node("#write-note").innerHTML, /following Beta/);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test beta release archive");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(await textOf(await cobalt.getDirectoryHandle("state"), "auto-update"), "cobalt=on\napps=on\nchannel=beta\n");
});

test("a reader kept on Stable gets no preferences file, since to the runtime none means Stable", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt", { create: true });
  assert.equal(cobalt.has("state"), false);
});

test("a reader that follows Beta has Beta chosen for it, and keeps its other switches when moved to Stable", async () => {
  const drive = reader({ ".adds": { cobalt: {
    VERSION: "0.3.9\n", state: { "auto-update": "cobalt=on\napps=off\nchannel=beta\n" }
  } } });
  const ui = page(drive, { beta: true });
  await ui.click("#pick");
  assert.equal(ui.node("#channel-beta").checked, true);
  assert.match(ui.node("#pick-note").innerHTML, /installed on the Beta channel/);

  ui.choose("stable");
  assert.match(ui.node("#channel-note").innerHTML, /follows Beta now and will follow Stable/);
  await ui.click("#fetch");
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(await textOf(await cobalt.getDirectoryHandle("state"), "auto-update"), "cobalt=on\napps=off\nchannel=stable\n");
});

test("a reader that follows Beta and stays on it is not rewritten", async () => {
  const drive = reader({ ".adds": { cobalt: {
    VERSION: "0.3.9\n", state: { "auto-update": "cobalt=off\napps=on\nchannel=beta\n" }
  } } });
  const ui = page(drive, { beta: true });
  await ui.click("#pick");
  await ui.click("#fetch");
  await ui.click("#write");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(await textOf(await cobalt.getDirectoryHandle("state"), "auto-update"), "cobalt=off\napps=on\nchannel=beta\n");
});

test("changing the channel after a download puts the download back until it is repeated", async () => {
  const drive = reader();
  const ui = page(drive, { beta: true });
  await ui.click("#pick");
  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, false);

  ui.choose("beta");
  assert.equal(ui.evaluate("archive"), null);
  assert.equal(ui.node("#write").disabled, true);
  assert.equal(ui.node("#fetch").disabled, false);
  assert.equal(ui.node("#step-download").dataset.state, undefined);
  assert.match(ui.node("#fetch-note").innerHTML, /Download Cobalt again for the Beta channel/);

  // A click that reached the handler anyway writes nothing.
  await ui.click("#write");
  const system = await drive.getDirectoryHandle(".kobo");
  await assert.rejects(system.getFileHandle("KoboRoot.tgz"), { name: "NotFoundError" });

  await ui.click("#fetch");
  assert.equal(ui.node("#write").disabled, false);
  await ui.click("#write");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test beta release archive");
});

test("Beta falls back to the Stable release when the site has none, and still records Beta", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  ui.choose("beta");
  await ui.click("#fetch");
  assert.match(ui.node("#fetch-note").innerHTML, /Cobalt 0\.3\.10 verified\. No Beta release is published here yet/);
  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test release archive");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(await textOf(await cobalt.getDirectoryHandle("state"), "auto-update"), "cobalt=on\napps=on\nchannel=beta\n");
});

test("the catalogue is loaded once, so a second download does not list every application twice", async () => {
  const ui = page(reader(), { beta: true, apps: catalogue });
  await ui.click("#pick");
  await ui.click("#fetch");
  await settled();
  assert.equal(ui.node("#applist").children.length, catalogue.length);

  ui.choose("beta");
  await ui.click("#fetch");
  await settled();
  assert.equal(ui.node("#applist").children.length, catalogue.length);
  assert.equal(ui.fetched.filter(url => url === "apps.json").length, 1);
});

test("a download overtaken by a channel change is let go, and Write stays dark until a download for the new channel", async () => {
  let release;
  const held = new Promise(resolve => { release = resolve; });
  const drive = reader();
  const ui = page(drive, { beta: true, gate: { archive: held } });
  await ui.click("#pick");

  const downloading = ui.click("#fetch");
  await settled();
  ui.choose("beta");
  release();
  await downloading;

  assert.equal(ui.evaluate("archive"), null);
  assert.equal(ui.node("#write").disabled, true);
  assert.equal(ui.node("#fetch").disabled, false);
  assert.equal(ui.node("#step-download").dataset.state, undefined);
  assert.match(ui.node("#fetch-note").innerHTML, /changed while Cobalt was downloading\. Download again for the Beta channel/);

  // A click that reached the handler anyway writes nothing.
  await ui.click("#write");
  const system = await drive.getDirectoryHandle(".kobo");
  await assert.rejects(system.getFileHandle("KoboRoot.tgz"), { name: "NotFoundError" });

  await ui.click("#fetch");
  assert.match(ui.node("#fetch-note").innerHTML, /0\.3\.12 \(Beta\) verified/);
  assert.equal(ui.node("#write").disabled, false);
  await ui.click("#write");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test beta release archive");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt");
  assert.equal(await textOf(await cobalt.getDirectoryHandle("state"), "auto-update"), "cobalt=on\napps=on\nchannel=beta\n");
});

test("another install waiting in the update slot is left there and named, not deleted", async () => {
  const drive = reader({ ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n", "KoboRoot.tgz": "another mod's pending update" } });
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  await ui.click("#write");

  assert.match(ui.node("#write-note").innerHTML, /already waiting to be installed/);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "another mod's pending update");
  assert.equal(ui.node("#write").disabled, false);
});

test("a waiting archive that cannot be read is left in place and the write stops", async () => {
  const drive = reader({ ".kobo": { version: "N249000000000,4.1.15,4.38.23697\n", "KoboRoot.tgz": "another mod's pending update" } });
  const system = await drive.getDirectoryHandle(".kobo");
  const waiting = await system.getFileHandle("KoboRoot.tgz");
  waiting.getFile = async () => { throw new DOMException("KoboRoot.tgz", "NotReadableError"); };
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  await ui.click("#write");

  assert.match(ui.node("#write-note").innerHTML, /class="bad"/);
  assert.equal(system.has("KoboRoot.tgz"), true);
  assert.equal(waiting.bytes.length, "another mod's pending update".length);
});

test("a full-length archive that reads back wrong is taken off rather than left for the next start", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  hooks.onWrite = (name, bytes) => {
    if (name !== "KoboRoot.tgz") return undefined;
    hooks.onWrite = null;
    return new Uint8Array(bytes.length).fill(0x2a);
  };
  await ui.click("#write");
  hooks.onWrite = null;

  assert.match(ui.node("#write-note").innerHTML, /not what was downloaded/);
  assert.match(ui.node("#write-note").innerHTML, /taken off the reader again/);
  const system = await drive.getDirectoryHandle(".kobo");
  await assert.rejects(system.getFileHandle("KoboRoot.tgz"), { name: "NotFoundError" });
});

test("an archive that reads back wrong and cannot be taken off is named as still there", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  hooks.onWrite = (name, bytes) => {
    if (name !== "KoboRoot.tgz") return undefined;
    hooks.onWrite = null;
    return new Uint8Array(bytes.length).fill(0x2a);
  };
  hooks.failRemoval = { key: "KoboRoot.tgz", error: new DOMException("denied", "NotAllowedError") };
  try {
    await ui.click("#write");
  } finally {
    hooks.onWrite = null;
    hooks.failRemoval = null;
  }

  const note = ui.node("#write-note").innerHTML;
  assert.match(note, /not what was downloaded/);
  assert.match(note, /could not be taken off the reader/);
  assert.match(note, /Delete \.kobo\/KoboRoot\.tgz/);
  assert.doesNotMatch(note, /taken off the reader again/);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(system.has("KoboRoot.tgz"), true);
});

test("a write that fails after its archive was checked can be tried again without a restart", async () => {
  const drive = reader();
  const ui = page(drive);
  await ui.click("#pick");
  await ui.click("#fetch");
  hooks.onWrite = name => {
    if (name !== "cobalt") return;
    hooks.onWrite = null;
    throw new Error("the drive went away for a moment");
  };
  await ui.click("#write");
  hooks.onWrite = null;
  assert.match(ui.node("#write-note").innerHTML, /went away/);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test release archive");

  await ui.click("#write");
  assert.equal(ui.node("#step-write").dataset.state, "done");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test release archive");
  const nm = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("nm");
  assert.match(await textOf(nm, "cobalt"), /menu_item :main :Cobalt/);
});

test("the write goes dark to channel changes and finishes from what it started with", async () => {
  const drive = reader();
  const ui = page(drive, { beta: true });
  await ui.click("#pick");
  await ui.click("#fetch");

  // A change event that arrives anyway while the release is being written:
  // the radios must be dark, and the write must not notice.
  let radiosDark = null;
  hooks.onWrite = name => {
    if (name !== "KoboRoot.tgz") return;
    radiosDark = ui.node("#channel-stable").disabled && ui.node("#channel-beta").disabled;
    ui.choose("beta");
    hooks.onWrite = null;
  };
  await ui.click("#write");
  hooks.onWrite = null;

  assert.equal(radiosDark, true);
  assert.equal(ui.node("#step-write").dataset.state, "done");
  assert.doesNotMatch(ui.node("#write-note").innerHTML, /following Beta/);
  const system = await drive.getDirectoryHandle(".kobo");
  assert.equal(await textOf(system, "KoboRoot.tgz"), "test release archive");
  const cobalt = await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt", { create: true });
  assert.equal(cobalt.has("state"), false);
  assert.equal(ui.node("#channel-stable").disabled, false);
  assert.equal(ui.node("#channel-beta").disabled, false);
});

test("a removal the system refuses is reported as not done, and the application stays listed", async () => {
  const drive = reader({ ".adds": { cobalt: {
    VERSION: "0.3.9\n", apps: { rss: { "manifest.json": "{}" }, "rss.prev": {} }
  } } });
  const ui = page(drive);
  await ui.click("#pick");
  const { row, remove } = ui.rows()[0];
  hooks.failRemoval = { key: "rss", error: new DOMException("the folder is in use", "NoModificationAllowedError") };
  await remove.handlers.click();
  await remove.handlers.click();
  hooks.failRemoval = null;

  const apps = await (await (await drive.getDirectoryHandle(".adds")).getDirectoryHandle("cobalt")).getDirectoryHandle("apps");
  assert.equal(apps.has("rss"), true);
  assert.equal(apps.has("rss.prev"), true);
  // The record is left for the runtime to settle against the folder it finds.
  assert.equal(await textOf(apps, "rss.uninstalled"), "committed\n");
  assert.deepEqual(Array.from(ui.evaluate("installedApps")), ["rss"]);
  assert.equal(remove.disabled, false);
  assert.equal(remove.innerHTML, "Remove");
  assert.equal(row.children[2].hidden, false);
  assert.match(row.children[2].innerHTML, /rss could not be removed: the folder is in use\./);
  assert.doesNotMatch(row.innerHTML, /removed\. Its data/);

  // Allowed the next time, the same button finishes the job.
  await remove.handlers.click();
  await remove.handlers.click();
  assert.equal(apps.has("rss"), false);
  assert.equal(apps.has("rss.prev"), false);
  assert.match(row.innerHTML, /rss removed\. Its data stays on the reader\./);
});
