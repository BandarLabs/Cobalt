// Run against the finished file in a new browser profile. The picker returns
// browser-private temporary storage. No access to a physical reader.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { pathToFileURL } = require("node:url");
const { chromium } = require("playwright-core");

async function test(browser) {
  const page = await browser.newPage();
  page.setDefaultTimeout(4000);
  const errors = [];
  const hosted = process.argv.includes("--site");
  page.on("pageerror", (error) => errors.push(error.message));
  const allowed = new Set([
    "/",
    "/kobo-check/",
    "/site.css",
    "/install/install.css",
    "/logo.svg",
    "/fonts/Literata-Regular.woff",
    "/fonts/Literata-SemiBold.woff",
    "/fonts/AtkinsonHyperlegible-Regular.woff",
    "/fonts/AtkinsonHyperlegible-Bold.woff",
    "/fonts/Literata-Italic.woff",
  ]);
  page.on("request", (req) => {
    const url = new URL(req.url());
    if (
      url.protocol !== "file:" &&
      (url.origin !== "http://localhost" ||
        !allowed.has(url.pathname) ||
        url.search ||
        req.method() !== "GET")
    )
      errors.push(req.url());
  });
  if (!hosted) {
    await page.goto(pathToFileURL("target/legacy-vm/Cobalt-Check.html").href);
    assert.equal(await page.evaluate(() => typeof window.showDirectoryPicker), "function");
  }
  const filename = hosted
    ? "target/legacy-vm/kobo-check/index.html"
    : "target/legacy-vm/Cobalt-Check.html";
  // Use an intercepted origin for Chromium's private filesystem. No server required.
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    if (url.origin !== "http://localhost" || !allowed.has(url.pathname)) return route.abort();
    return route.fulfill({ path: url.pathname.endsWith("/") ? filename : "docs" + url.pathname });
  });
  await page.goto(hosted ? "http://localhost/kobo-check/" : "http://localhost/");
  const binary = readFileSync("target/legacy-vm/legacy-check");
  assert.equal(await page.evaluate(() => payload), binary.toString("base64"));
  if (hosted) {
    assert.match(await page.getAttribute('meta[name="robots"]', "content"), /noindex/);
    assert.equal(await page.locator(".steps > li").count(), 3);
    assert.equal(await page.isEnabled("#choose"), true);
    await page.evaluate(() => document.fonts.ready.then(() => true));
    await page.screenshot({ path: "target/legacy-vm/site-check.png", fullPage: true });
    await page.setViewportSize({ width: 375, height: 750 });
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await page.setViewportSize({ width: 1280, height: 850 });
  }
  await page.evaluate(async () => {
    const storage = await navigator.storage.getDirectory();
    window.permissions = [];
    window.showDirectoryPicker = async (options) => {
      permissions.push(options.mode);
      if (window.cancelled) throw new DOMException("", "AbortError");
      return window.drive;
    };
    window.file = async (dir, name, text) => {
      const handle = await dir.getFileHandle(name, { create: true });
      const stream = await handle.createWritable();
      await stream.write(text);
      await stream.close();
    };
    window.setup = async ({ prefix, id, stock, firmware }) => {
      window.drive = await storage.getDirectoryHandle(crypto.randomUUID(), { create: true });
      window.system = await drive.getDirectoryHandle(".kobo", { create: true });
      await file(
        system,
        "version",
        prefix + "PRIVATE,kernel," + firmware + ",x,y,00000000-0000-0000-0000-000000000" + id + "\n",
      );
      if (!stock) {
        window.adds = await drive.getDirectoryHandle(".adds", { create: true });
        window.nm = await adds.getDirectoryHandle("nm", { create: true });
        await file(nm, "doc", "# NickelMenu (libnm.so)\n");
        await file(nm, "config", "keep");
      }
      drive.requestPermission = async ({ mode }) => {
        permissions.push(mode);
        return window.deny ? "denied" : "granted";
      };
      permissions.length = 0;
    };
  });
  async function setup(prefix = "N250", id = 370, stock = false, firmware = "4.38.23684") {
    await page.evaluate((options) => window.setup(options), { prefix, id, stock, firmware });
  }
  async function click(button, title) {
    await page.click("#" + button);
    await page
      .waitForFunction(
        (value) =>
          !document.querySelector("#choose").disabled &&
          document.querySelector("#content h2").textContent === value,
        title,
      )
      .catch(async (error) => {
        console.error("Expected", title, "got", await page.locator("main").innerText());
        throw error;
      });
    assert.doesNotMatch(await page.locator("main").innerText(), /PRIVATE/);
  }
  const pick = (title) => click("choose", title);
  const ready = () => pick("Try the on-reader check?");
  const stage = async (title = "Ready to test") => {
    assert.equal(await page.isDisabled("#action"), true);
    await page.check("#consent");
    await click("action", title);
  };
  const clean = async () => {
    await click("action", "Check removed");
    assert.equal(await page.evaluate(async () => await read(await find(nm, "config"), 100)), "keep");
    assert.equal(await page.evaluate(async () => Boolean(await find(nm, kit))), false);
  };
  const noKit = async () =>
    assert.equal(
      await page.evaluate(async () => Boolean((await find(adds, kit, true)) || (await find(nm, kit)))),
      false,
    );
  const models = [
    [360, "N514"],
    [370, "N250"],
    [371, "N437"],
    [372, "N587"],
    [373, "N709"],
    [374, "N867"],
    [375, "N236"],
    [381, "N709"],
  ];
  for (const [id, prefix] of models) {
    await setup(prefix, id, true);
    await pick("Try the on-reader check?");
    assert.deepEqual(await page.evaluate(() => permissions), ["read"]);
    assert.equal(await page.evaluate(async () => await find(drive, ".adds", true)), null);
    await setup(prefix, id);
    await ready();
    await stage();
    const report = "CC1 " + id + (id === 375 ? " LAUNCH" : " PASS");
    await page.evaluate(async (text) => {
      const dir = await find(adds, kit, true);
      if (!(await matches(await find(dir, "probe")))) throw Error("payload");
      if (
        (await read(await find(nm, kit), 256)) !==
        "menu_item :main :Cobalt Check :cmd_output :9000:/mnt/onboard/.adds/cobalt-check-1/probe\n"
      )
        throw Error("menu");
      await file(dir, "result.txt", text + "\n");
    }, report);
    await pick("Your test result");
    await clean();
    assert.equal(await page.textContent("#result"), report + " · firmware 4.38.23684 · existing menu");
    assert.deepEqual(await page.evaluate(() => permissions), ["read", "readwrite", "read", "readwrite"]);
    await noKit();
  }
  console.log("8 read-only model checks and 8 consent, write, report and removal flows passed");
  for (const [prefix, id] of [
    ["N867", 378],
    ["N236", 379],
    ["N250", 371],
    ["N709", 370],
    ["N000", 370],
  ]) {
    await setup(prefix, id);
    await pick("This reader is outside the pilot");
    await noKit();
  }
  await setup();
  await page.evaluate(() => system.removeEntry("version"));
  await pick("Choose the top level of the drive");
  await setup("N250", 370, false, "5.0.1");
  await pick("Pause here");
  await setup();
  await page.evaluate(() => file(system, "KoboRoot.tgz", "pending"));
  await pick("Pause here");
  await setup();
  await page.evaluate(() => file(nm, "uninstall", "pending"));
  await pick("Pause here");
  await setup();
  await page.evaluate(() => file(nm, kit, "keep"));
  await pick("Please contact the pilot organizer");
  assert.equal(await page.evaluate(async () => read(await find(nm, kit), 10)), "keep");
  await setup();
  await page.evaluate(() => {
    window.cancelled = true;
  });
  await pick("Check paused");
  await page.evaluate(() => {
    window.cancelled = false;
    window.deny = true;
  });
  await ready();
  await stage("Check paused");
  await noKit();
  await page.evaluate(() => {
    window.deny = false;
  });
  await ready();
  await page.evaluate(() => file(system, "KoboRoot.tgz", "pending"));
  await stage("Check paused");
  await noKit();
  await setup();
  await ready();
  await page.evaluate(() => {
    const original = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = function (...args) {
      if (this.name === kit) {
        FileSystemFileHandle.prototype.createWritable = original;
        throw new DOMException("", "QuotaExceededError");
      }
      return original.apply(this, args);
    };
  });
  await stage("Check paused");
  await noKit();
  await ready();
  await stage();
  await pick("No result yet");
  await clean();
  await noKit();
  await ready();
  await stage();
  for (const bad of ["CC1 371 PASS\n", "CC1 370 PASS\nPRIVATE\n", "CC1 370 UNKNOWN\n"]) {
    await page.evaluate(async (value) => file(await find(adds, kit, true), "result.txt", value), bad);
    await pick("Please contact the pilot organizer");
  }
  await page.evaluate(async () => {
    const dir = await find(adds, kit, true);
    await file(dir, "result.txt", "CC1 370 PASS\n");
    await file(dir, "other", "keep");
  });
  await pick("Your test result");
  await clean();
  assert.equal(
    await page.evaluate(async () => read(await find(await find(adds, kit, true), "other"), 8)),
    "keep",
  );
  await setup();
  await ready();
  await stage();
  await page.evaluate(async () => file(await find(adds, kit, true), "probe", "changed"));
  await pick("Please contact the pilot organizer");
  assert.equal(
    await page.evaluate(async () => read(await find(await find(adds, kit, true), "probe"), 16)),
    "changed",
  );
  // The upstream artifact is a local test fixture. No plugin code executes.
  const archivePath = "target/legacy-vm/verify-menu/KoboRoot.tgz";
  const archive = readFileSync(archivePath);
  const { createHash } = require("node:crypto");
  const { execFileSync } = require("node:child_process");
  const sha = createHash("sha256").update(archive).digest("hex");
  const installer = readFileSync("crates/kobo-cli/src/menu.rs", "utf8");
  assert.ok(installer.includes(sha));
  assert.equal(await page.evaluate(() => helperHash), sha);
  const entries = execFileSync("tar", ["tzf", archivePath], { encoding: "utf8" })
    .trim()
    .split("\n")
    .sort();
  assert.deepEqual(entries, ["./mnt/onboard/.adds/nm/doc", "./usr/local/Kobo/imageformats/libnm.so"]);
  const doc = execFileSync("tar", ["xOf", archivePath, entries[0]], { encoding: "utf8" });
  async function offer(prefix = "N250", id = 370, existing = false, firmware = "4.38.23684") {
    await setup(prefix, id, true, firmware);
    if (existing)
      await page.evaluate(async () => {
        const extra = await drive.getDirectoryHandle(".adds", { create: true });
        await file(extra, "unrelated", "keep");
      });
    await pick("Try the on-reader check?");
    assert.equal(await page.locator('input[type="file"]').count(), 0);
    assert.equal(await page.isDisabled("#action"), true);
  }
  assert.equal(await page.evaluate(() => helperPayload), archive.toString("base64"));
  assert.match(await page.textContent(hosted ? ".aside" : "footer"), /Copyright .* Patrick Gaskin/);
  async function stockStart() {
    await stage("Let the Kobo restart");
    assert.ok(
      await page.evaluate(async () => {
        window.adds = await find(drive, ".adds", true);
        window.nm = await find(adds, "nm", true);
        const dir = await find(adds, kit, true);
        return (
          (await verified(await find(system, slotName), 66939, helperHash)) &&
          (await matches(await find(dir, "probe"))) &&
          (await read(await find(nm, kit), 256)) === menu
        );
      }),
    );
  }
  const simulateInstall = async (id = 370, report = true) =>
    page.evaluate(
      async ({ doc, id, report }) => {
        await system.removeEntry(slotName);
        await file(nm, "doc", doc);
        if (report) await file(await find(adds, kit, true), "result.txt", "CC1 " + id + " PASS\n");
      },
      { doc, id, report },
    );
  async function restart() {
    await click("action", "Restart to remove NickelMenu");
    assert.ok(
      await page.evaluate(async () => {
        const dir = await find(adds, kit, true);
        return (
          (await find(nm, "uninstall")).kind === "file" &&
          !(await find(nm, kit)) &&
          !(await find(dir, "probe"))
        );
      }),
    );
    await pick("Restart to remove NickelMenu");
    assert.equal(await page.locator("#action").count(), 0);
    await page.evaluate(() => nm.removeEntry("uninstall"));
    await pick("Finish cleanup");
    await stage("USB cleanup complete");
  }
  async function restored(existing = false) {
    const files = await page.evaluate(async () => {
      async function walk(dir, prefix = "") {
        const names = [];
        for await (const [name, entry] of dir.entries()) {
          names.push(prefix + name);
          if (entry.kind === "directory") names.push(...(await walk(entry, prefix + name + "/")));
        }
        return names.sort();
      }
      return walk(drive);
    });
    if (existing)
      assert.equal(await page.evaluate(async () => read(await find(adds, "unrelated"), 16)), "keep");
    assert.deepEqual(
      files,
      existing ? [".adds", ".adds/unrelated", ".kobo", ".kobo/version"] : [".kobo", ".kobo/version"],
    );
  }
  for (const [id, prefix] of models) {
    const existing = id % 2 === 1;
    await offer(prefix, id, existing);
    if (hosted && id === 370) {
      await page.screenshot({ path: "target/legacy-vm/site-offer.png", fullPage: true });
    }
    await stockStart();
    await simulateInstall(id);
    await pick("Your test result");
    await restart();
    await restored(existing);
    assert.equal(await page.textContent("#result"), "CC1 " + id + " PASS · firmware 4.38.23684 · stock");
  }
  console.log("8 stock workflows restored the original simulated USB trees");
  await offer();
  await stockStart();
  await simulateInstall();
  await pick("Your test result");
  await page.evaluate(() => {
    const original = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = function (...args) {
      if (this.name === waiting) {
        FileSystemFileHandle.prototype.createWritable = original;
        throw new DOMException("", "QuotaExceededError");
      }
      return original.apply(this, args);
    };
  });
  await click("action", "Check paused");
  assert.equal(await page.evaluate(async () => await find(nm, "uninstall")), null);
  await pick("Your test result");
  await restart();
  await restored();
  await offer();
  await stockStart();
  await simulateInstall();
  await pick("Your test result");
  await click("action", "Restart to remove NickelMenu");
  await page.evaluate(async () => {
    await nm.removeEntry("uninstall");
    await nm.removeEntry("doc");
  });
  await pick("Finish cleanup");
  await page.evaluate(async () => file(nm, "uninstall", ""));
  await stage("Check paused");
  await pick("Restart to remove NickelMenu");
  await page.evaluate(() => nm.removeEntry("uninstall"));
  await pick("Finish cleanup");
  await stage("USB cleanup complete");
  await restored();
  await offer();
  await page.evaluate(() => system.getDirectoryHandle("upgrade", { create: true }).then(() => {}));
  await stage("Check paused");
  await pick("Pause here");
  await offer();
  assert.equal(
    await page.evaluate(async () => {
      const bytes = Uint8Array.from(atob(helperPayload), (c) => c.charCodeAt(0));
      bytes[0] ^= 1;
      try {
        await stageStock(drive, await inspect(drive), bytes);
        return false;
      } catch {
        return true;
      }
    }),
    true,
  );
  await restored();
  await offer();
  await page.evaluate(() => {
    const original = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = function (...args) {
      if (this.name === slotName) {
        FileSystemFileHandle.prototype.createWritable = original;
        throw new DOMException("", "QuotaExceededError");
      }
      return original.apply(this, args);
    };
  });
  await stage("Check paused");
  await restored();
  await offer();
  await stockStart();
  await pick("The update is still pending");
  await click("action", "Temporary install cancelled");
  await restored();
  await offer();
  await stockStart();
  await simulateInstall(370, false);
  await pick("No result yet");
  await restart();
  await restored();
  await offer();
  await stockStart();
  await page.evaluate(() => file(system, slotName, "someone else's pending update"));
  await pick("Please contact the pilot organizer");
  assert.equal(
    await page.evaluate(async () => read(await find(system, slotName), 128)),
    "someone else's pending update",
  );
  await offer();
  await stockStart();
  await simulateInstall();
  await pick("Your test result");
  await page.evaluate(() => file(nm, "config", "shared"));
  await click("action", "Check paused");
  await pick("Please contact the pilot organizer");
  assert.ok(
    await page.evaluate(
      async () =>
        !(await find(nm, "uninstall")) && (await read(await find(nm, "config"), 128)) === "shared",
    ),
  );
  await page.evaluate(async () => {
    await nm.removeEntry("config");
    await file(nm, "doc", "different");
  });
  await pick("Please contact the pilot organizer");
  const builds = [
    "4.6.1",
    "4.20.14622",
    "4.23.15505",
    "4.31.19086",
    "4.37.21586",
    "4.38.23684",
    "4.44.23552",
    "4.45.23697",
  ];
  for (const [i, [id, prefix]] of models.entries()) {
    await offer(prefix, id, false, builds[i]);
    await stockStart();
    await simulateInstall(id);
    await page.evaluate(async () => {
      const dir = await find(adds, kit, true);
      await file(dir, waiting, removal);
      await file(nm, "uninstall", "");
      await nm.removeEntry("uninstall");
    });
    await click("action", "USB cleanup complete");
    assert.equal(
      await page.textContent("#result"),
      "CC1 " + id + " PASS · firmware " + builds[i] + " · stock",
    );
    await restored();
  }
  console.log("8 firmware fixtures completed the single-reconnection path");
  for (const bad of ["3.19.1", "4.5.999", "4.6.", "4.6.0", "4.06.45", "5.1.22", "bad"]) {
    await setup("N250", 370, true, bad);
    await pick("Pause here");
    await restored();
  }
  await setup("N250", 370, true);
  await page.evaluate(async () => {
    const adds = await drive.getDirectoryHandle(".adds", { create: true });
    await adds.getDirectoryHandle("nm", { create: true });
  });
  await pick("Model check complete");
  assert.equal(await page.locator("#action").count(), 0);
  console.log(
    "Stock cancellation, failed writes, absent results, digest checks and ownership conflicts passed",
  );

  if (process.argv.includes("--tab")) {
    const packageFile = "target/legacy-vm/Cobalt-diagnostic.cobalt-check";
    const diagnostic = readFileSync(packageFile);
    const tabCases = [
      ["N365", 391],
      ["N367", 393],
      ["N428", 390],
    ];
    const versions = ["5.18.270971", "6.0.279225", "6.1.286258"];
    const defaultTarget = ["N365", 391, true, versions[0]];
    const hold = "Contact the pilot organizer";
    const offered = "Model and firmware match";
    const staged = "Let the reader restart";
    async function tabOffer(...args) {
      await setup(...(args.length ? args : defaultTarget));
      await pick(offered);
      assert.deepEqual(await page.evaluate(() => permissions), ["read"]);
      await page.click("#attended summary");
      assert.ok(await page.isDisabled("#action"));
    }
    async function tabConsent() {
      await page.setInputFiles("#tabFile", packageFile);
      await page.waitForFunction(
        () => document.getElementById("verified").innerText === "Diagnostic verified.",
      );
      await page.check("#consent");
      assert.ok(await page.isDisabled("#action"));
      await page.fill("#confirm", await page.textContent("#phrase"));
    }
    async function tabSetup() {
      await tabOffer();
      await tabConsent();
      await click("action", staged);
    }
    async function tabReport(prefix = "N365", id = 391, firmware = versions[0], bad = false) {
      const report = JSON.stringify({
        origin: "cobalt-device-probe",
        schema: "cobalt.hardware-observation",
        version: 1,
        observed: {
          identity: {
            serial_prefix: prefix,
            firmware_version: firmware,
            device_code: id,
            kernel_release: "4.9.77",
          },
          touch: { path: "PRIVATE" },
          framebuffer: {},
        },
        tab_checks: {
          session_bus: true,
          dbus_send: true,
          bootcount: true,
          sickel: true,
          event_fifo: !bad,
          reboot: true,
          supplicant: true,
        },
      });
      await page.evaluate(async (text) => {
        window.testDir = await find(await find(drive, ".adds", true), "cobalt-tab", true);
        if (
          (await find(testDir, "space-check")) ||
          (await find(system, "KoboRoot.tgz")) ||
          (await read(await find(testDir, "mode"), 16)) !== "probe\n"
        )
          throw Error();
        await system.removeEntry("Kobo.tgz");
        await file(testDir, "report.json", text);
        window.showSaveFilePicker = async () => {
          const storage = await navigator.storage.getDirectory();
          window.savedFile = await storage.getFileHandle(crypto.randomUUID(), { create: true });
          return savedFile;
        };
      }, report);
      return report;
    }
    for (const [prefix, id] of tabCases)
      for (const fw of versions) {
        await tabOffer(prefix, id, true, fw);
        await tabConsent();
        if (hosted && id === 391 && fw === versions[0])
          await page.screenshot({ path: "target/legacy-vm/tab-offer.png", fullPage: true });
        await click("action", staged);
        const incomplete = id === 390;
        const report = await tabReport(prefix, id, fw, incomplete);
        await pick("Diagnostic recorded");
        assert.equal((await page.textContent("#result")).includes("event_fifo"), incomplete);
        await page.check("#consent");
        assert.ok(await page.isDisabled("#action"));
        await page.click("#backup");
        await page.waitForFunction(() => !document.querySelector("#action").disabled);
        assert.equal(await page.evaluate(async () => read(savedFile, 4096)), report);
        await click("action", "USB cleanup complete");
        await restored();
        assert.deepEqual(await page.evaluate(() => permissions), [
          "read",
          "readwrite",
          "read",
          "readwrite",
        ]);
      }
    console.log(
      "Qt 6: 9 exact matches, staged updates, simulated reports, verified backups and cleanup passed",
    );
    for (const [prefix, id, fw] of [
      ["P365", 391, versions[0]],
      ["N365", 390, versions[0]],
      ["N428", 390, "6.1.286259"],
      ["N365", 391, "6.2.99999"],
    ]) {
      await setup(prefix, id, true, fw);
      await pick("This build is outside the pilot");
      await restored();
    }
    for (const name of [
      "Kobo.tgz",
      "KoboRoot.tgz",
      "update.tar",
      "update.tar.tmp",
      "manifest.md5sum",
      "upgrade",
      "cobalt-tab",
    ]) {
      await setup(...defaultTarget);
      await page.evaluate(async (n) => {
        if (n === "upgrade") await system.getDirectoryHandle(n, { create: true });
        else if (n === "cobalt-tab")
          await (
            await drive.getDirectoryHandle(".adds", { create: true })
          ).getDirectoryHandle(n, { create: true });
        else await file(system, n, "occupied");
      }, name);
      await pick(hold);
      assert.deepEqual(await page.evaluate(() => permissions), ["read"]);
    }
    await tabOffer();
    const corrupt = Buffer.from(diagnostic);
    corrupt[20] ^= 1;
    await page.setInputFiles("#tabFile", {
      name: "bad.cobalt-check",
      mimeType: "application/octet-stream",
      buffer: corrupt,
    });
    await page.waitForFunction(() =>
      document.getElementById("verified").textContent.startsWith("File not recognized"),
    );
    assert.ok(await page.isDisabled("#action"));
    await tabConsent();
    await page.evaluate(() => file(system, "Kobo.tgz", "occupied"));
    await click("action", "Check paused");
    assert.equal(await page.evaluate(async () => read(await find(system, "Kobo.tgz"), 32)), "occupied");
    for (const failure of ["space-check", "kobo-doctor", "Kobo.tgz"]) {
      await tabOffer();
      await tabConsent();
      await page.evaluate((name) => {
        const old = FileSystemFileHandle.prototype.createWritable;
        FileSystemFileHandle.prototype.createWritable = function (...args) {
          if (this.name === name) {
            FileSystemFileHandle.prototype.createWritable = old;
            throw new DOMException("", "QuotaExceededError");
          }
          return old.apply(this, args);
        };
      }, failure);
      await click("action", "Check paused");
      await restored();
    }
    await tabOffer();
    await tabConsent();
    await page.evaluate(async () => {
      const f = await find(system, "version");
      await file(system, "version", (await read(f, 512)).replace("PRIVATE", "REPLACED"));
    });
    await click("action", "Check paused");
    await restored();
    await tabOffer();
    await page.evaluate(async () => {
      const extra = await drive.getDirectoryHandle(".adds", { create: true });
      await file(extra, "note", "keep");
    });
    await tabConsent();
    await click("action", staged);
    await pick("The diagnostic update is pending");
    await click("action", "Diagnostic install cancelled");
    assert.equal(
      await page.evaluate(async () => read(await find(await find(drive, ".adds", true), "note"), 16)),
      "keep",
    );
    await tabSetup();
    await page.evaluate(() => file(system, "Kobo.tgz", "another update"));
    await pick(hold);
    assert.equal(
      await page.evaluate(async () => read(await find(system, "Kobo.tgz"), 64)),
      "another update",
    );
    await tabSetup();
    await tabReport();
    await pick("Diagnostic recorded");
    await page.click("#backup");
    await page.waitForFunction(() => document.getElementById("saved").textContent.includes("verified"));
    await page.evaluate(async () => {
      const w = await savedFile.createWritable();
      await w.write("changed");
      await w.close();
    });
    await stage("Check paused");
    assert.ok(await page.evaluate(async () => !!(await find(testDir, "report.json"))));
    await tabSetup();
    await pick("The diagnostic update is pending");
    await click("action", "Diagnostic install cancelled");
    await restored();
    await tabSetup();
    await page.evaluate(() => system.removeEntry("Kobo.tgz"));
    await pick("No diagnostic report");
    await stage("USB cleanup complete");
    await restored();
    await tabSetup();
    await tabReport("N367", 393);
    await pick(hold);
    await tabSetup();
    await tabReport();
    await pick("Diagnostic recorded");
    await page.evaluate(() => {
      window.showSaveFilePicker = () => find(testDir, "report.json");
    });
    await page.click("#backup");
    await page.waitForFunction(() =>
      document.getElementById("saved").textContent.includes("still on the Kobo"),
    );
    assert.ok(await page.isDisabled("#action"));
    await page.evaluate(() => file(testDir, "foreign", "keep"));
    await pick(hold);
    await tabSetup();
    await tabReport();
    await pick("Diagnostic recorded");
    await page.click("#backup");
    await page.waitForFunction(() => document.getElementById("saved").textContent.includes("verified"));
    await page.evaluate(() => file(testDir, "report.json", "changed"));
    await stage("Check paused");
    assert.equal(
      await page.evaluate(async () => read(await find(testDir, "report.json"), 64)),
      "changed",
    );
    console.log(
      "Qt 6: mismatches, conflicts, bad package, rollback, cancellation, missing and changed reports passed",
    );
  }
  assert.deepEqual(errors, []);
  console.log("Refusals, consent, rollback, cleanup and report privacy passed");
}
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME, headless: true });
  try {
    console.log("Chromium", browser.version());
    await test(browser);
  } finally {
    await browser.close();
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
