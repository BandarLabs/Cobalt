// A read-only mock drive. No native USB permission or real user files.
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { chromium } = require("playwright-core");
const path = "target/legacy-vm/kobo-check/stock.html";
const html = readFileSync(path, "utf8");
assert.doesNotMatch(
  html,
  /requestPermission|readwrite|createWritable|create:\s*true|removeEntry|showSaveFilePicker|\.cobalt-check|<script src/i,
);
const live = process.argv.includes("--live");
const base = live
  ? "https://bandarlabs.github.io/Cobalt/"
  : "http://localhost/";
const cases = [
  ["N365", 391],
  ["N367", 393],
  ["N428", 390],
];
const versions = ["5.18.270971", "6.0.279225", "6.1.286258"];
const record = (prefix = "N365", id = 391, firmware = versions[0]) =>
  prefix +
  "PRIVATE,4.9.77," +
  firmware +
  ",x,y,00000000-0000-0000-0000-000000000" +
  id +
  "\n";

async function test(browser) {
  const page = await browser.newPage({
    viewport: { width: 1120, height: 860 },
  });
  const errors = [];
  page.setDefaultTimeout(5000);
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("request", (req) => {
    const name = req.url().slice(base.length);
    if (
      !req.url().startsWith(base) ||
      req.method() !== "GET" ||
      !/^(kobo-check\/stock.html|site\.css|install\/install\.css|logo\.svg|fonts\/[\w-]+\.woff2?)$/.test(
        name,
      )
    )
      errors.push(req.url());
  });
  if (!live)
    await page.route("**/*", (route) => {
      const name = route.request().url().slice(base.length);
      return route.fulfill({
        path: name === "kobo-check/stock.html" ? path : "docs/" + name,
      });
    });
  const response = await page.goto(base + "kobo-check/stock.html");
  assert.equal(response.status(), 200);
  assert.ok(
    (await response.text()) === html,
    "deployed HTML differs from build",
  );
  assert.match(
    await page.getAttribute('meta[name="robots"]', "content"),
    /noindex/,
  );
  assert.ok(await page.isEnabled("#choose"));
  await page.evaluate(() => document.fonts.ready.then(() => true));
  await page.screenshot({
    path: "target/legacy-vm/stock-start.png",
    fullPage: true,
  });
  const reset = async () => {
    await page.reload();
    await page.evaluate(() => {
      window.bad = [];
      window.calls = [];
      window.showDirectoryPicker = async (options) => {
        calls.push(options.mode);
        if (options.mode !== "read") bad.push("write request");
        if (window.cancel) throw new DOMException("", "AbortError");
        const missing = () => {
          throw new DOMException("", "NotFoundError");
        };
        const folder = (name) => ({
          getDirectoryHandle: async (key, opts) => {
            if (opts) bad.push(opts);
            const path = name + key;
            if ([".kobo", ".adds", ".adds/nm", window.conflict].includes(path))
              return folder(path + "/");
            return missing();
          },
          getFileHandle: async (key, opts) => {
            if (opts) bad.push(opts);
            const path = name + key;
            if (path === ".kobo/version")
              return {
                getFile: async () => new File([window.version], "version"),
              };
            if (path === window.conflict) return {};
            return missing();
          },
          requestPermission: () => bad.push("permission"),
          removeEntry: () => bad.push("delete"),
        });
        return folder("");
      };
      Object.defineProperty(navigator, "clipboard", {
        value: {
          writeText: async (text) => {
            window.copiedValue = text;
          },
        },
      });
    });
  };
  async function pick(text, button = "choose", conflict = "") {
    await page.evaluate(
      ([version, conflict]) =>
        Object.assign(window, { version, conflict }) && true,
      [text, conflict],
    );
    await page.click("#" + button);
    await page.waitForFunction(
      () => !document.querySelector("#choose").disabled,
    );
    assert.deepEqual(await page.evaluate(() => bad), []);
    assert.ok(await page.evaluate(() => calls.every((v) => v === "read")));
    assert.doesNotMatch(await page.innerText("main"), /PRIVATE/);
  }
  for (const [prefix, id] of cases)
    for (const firmware of versions) {
      await reset();
      const text = record(prefix, id, firmware);
      await pick(text);
      assert.equal(await page.locator("fieldset").count(), id === 390 ? 4 : 3);
      assert.match(await page.innerText("#model"), new RegExp(String(id)));
      if (id === 390 && firmware === versions[2]) {
        await page.screenshot({
          path: "target/legacy-vm/stock-checks.png",
          fullPage: true,
        });
        await page.setViewportSize({ width: 375, height: 800 });
      }
      await page.check("[name=touch][value=Yes]");
      await page.check("[name=wake][value=No]");
      await pick(text, "again");
      assert.deepEqual(await page.evaluate(() => calls), ["read", "read"]);
      const result = await page.innerText("#result");
      assert.ok(result.includes(firmware));
      assert.match(
        result,
        /USB recheck=match · Owner: touch=yes, display=skipped, (buttons=skipped, )?wake=no/,
      );
      assert.equal(result.includes("buttons"), id === 390);
      await page.click("#copy");
      assert.equal(await page.evaluate(() => window.copiedValue), result);
      assert.ok(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= innerWidth,
        ),
      );
    }
  console.log(
    "9 model/build pairs, read-only permissions, share text, controls and narrow layout passed",
  );
  await reset();
  for (const text of [
    record("P365"),
    record("N365", 390),
    record("N365", 391, "6.2.99999"),
    record("N250", 370, "4.38.23684"),
    "bad",
    "a".repeat(513),
  ]) {
    await pick(text);
    assert.ok(await page.isHidden("#questions"));
    assert.ok(await page.innerText("#warning"));
  }
  for (const name of [
    ".kobo/Kobo.tgz",
    ".kobo/KoboRoot.tgz",
    ".kobo/update.tar",
    ".kobo/update.tar.tmp",
    ".kobo/manifest.md5sum",
    ".kobo/upgrade",
    ".adds/cobalt-tab",
    ".adds/nm/uninstall",
  ]) {
    await pick(record(), "choose", name);
    assert.match(await page.innerText("#warning"), /Stop here/);
    assert.ok(await page.isHidden("#questions"));
  }
  await reset();
  await page.evaluate(() => (window.cancel = true));
  await pick(record());
  assert.match(await page.innerText("#warning"), /cancelled/);
  await page.evaluate(() => (window.cancel = false));
  await pick(record());
  for (const other of [
    record().replace("PRIVATE", "OTHER"),
    record("N365", 391, versions[1]),
  ]) {
    await pick(other, "again");
    assert.match(await page.innerText("#retry"), /changed/);
    assert.ok(await page.isHidden("#summary"));
  }
  await pick(record(), "again", ".kobo/Kobo.tgz");
  assert.ok(await page.isHidden("#skip"));
  assert.ok(await page.isHidden("#summary"));
  await reset();
  await pick(record());
  await page.click("#skip");
  assert.match(await page.innerText("#result"), /USB recheck=skipped/);
  assert.deepEqual(await page.evaluate(() => calls), ["read"]);
  assert.deepEqual(errors, []);
  console.log(
    "Mismatches, pending updates, cancellation, changed drive, skipped recheck and request checks passed",
  );
}
(async () => {
  const browser = await chromium.launch({
    executablePath: process.env.CHROME,
    headless: true,
  });
  try {
    await test(browser);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e.stack.slice(0, 850));
  process.exitCode = 1;
});
