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
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("request", (req) => {
    if (!req.url().startsWith("file:") && req.url() !== "http://localhost/") errors.push(req.url());
  });
  await page.goto(pathToFileURL("target/legacy-vm/Cobalt-Check.html").href);
  assert.equal(await page.evaluate(() => typeof window.showDirectoryPicker), "function");
  const binary = readFileSync("target/legacy-vm/legacy-check");
  assert.equal(await page.evaluate(() => payload), binary.toString("base64"));
  // Chrome exposes the picker on file: but only allows browser-private
  // storage on a web origin. Fulfil that origin entirely inside Playwright.
  await page.route("http://localhost/", (route) =>
    route.fulfill({
      path: "target/legacy-vm/Cobalt-Check.html",
      contentType: "text/html; charset=utf-8",
    }),
  );
  await page.goto("http://localhost/");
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
          document.querySelector("h2").textContent === value,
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
    await pick("Model check complete");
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
    assert.equal(await page.textContent("#result"), report);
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
