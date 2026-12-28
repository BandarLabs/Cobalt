// Run with Node and Playwright Chromium. Serve the bundled page through
// intercepted requests only. No live reader, network or daemon is needed.
const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { join } = require("node:path");
const assets = join(__dirname, "../crates/kobo-cli/src/ui/page");
const url = "http://127.0.0.1:7800/";
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.KOBO_TEST_CHROMIUM });
  try {
    const page = await browser.newPage({ viewport: { width: 1160, height: 850 }, colorScheme: "dark" });
    const errors = [],
      calls = [];
    page.on("pageerror", (e) => {
      console.log("PAGE", e);
      errors.push(String(e));
    });
    page.setDefaultTimeout(4500);
    let mounted = false,
      reconnect = false;
    const clara = { name: "Clara BW" },
      other = { name: "Libra Colour" };
    const cable = {
      model: "Clara BW",
      saved_as: "Clara BW",
      volume: "/media/KOBO",
      supported: true,
      firmware: "4.45",
      standing: "current",
      writable: true,
      cobalt: { cobalt_version: "0.3.92", channel: "stable" },
      repair: [{ fixable: true, text: "Missing menu entry" }],
    };
    const status = () => ({
      saved: mounted ? [{ ...clara, volume: cable.volume }, other] : [clara, other],
      readers: mounted ? [cable] : [],
      computer: { os: "linux", release: "0.3.92", kobo: "0.3.92", upload_limit: 12345678 },
      jobs: reconnect
        ? [{ operation: "wait", kind: "send", id: 44, running: true, title: "Checking your reader" }]
        : [],
      attached: 0,
      blocked: [],
      awaiting: false,
    });
    const items = [
      "audiobook",
      "birds",
      "deck",
      "frame",
      "musicstand",
      "panels",
      "vault",
      "sidekick",
      "flashcards",
      "stash",
      "rss",
      "nonograms",
      "parser",
      "syncthing",
      "mirror",
      "paperterm",
    ].map((id, i) => ({ id, version: "1.2.0", update_available: i < 2, runs_on_this_reader: true }));
    const history = ["Walden", "Moby Dick", "Dracula", "Frankenstein", "The Moon"].map((name, i) => ({
      title: name + ".epub",
      kind: "book",
      at: Date.now() / 1000 - 9000,
      outcome: "sent",
    }));
    const sleep = {
      appearance: "auto",
      after_minutes: 15,
      after_choices: [5, 15, 30],
      wallpaper: {
        countries: [
          ["IN", "India"],
          ["US", "United States"],
        ],
        sections: ["top", "sports", "science"],
        mode: "auto",
        logo: "top",
        border: true,
        chosen: "newspaper",
        pictures: [
          { title: "The Cobalt Times", name: "newspaper" },
          { title: "Custom picture", name: "mine.jpg", sent: true },
        ],
      },
    };
    const fixture = {
      "/api/store": { apps: {}, groups: [] },
      "/api/state": status,
      "/api/accounts": { accounts: [] },
      "/api/browsers": { browsers: [] },
      "/api/send": { readers: [clara, other], waiting: [], history },
      "/api/readers/find": {
        found: [{ ...clara, via: "tailscale", address: "100.64.0.8", battery: { percent: 35 } }],
      },
      "/api/apps": { apps: items },
      "/api/apps/catalog": { apps: items },
      "/api/reader/read": (q) =>
        ({
          sleep,
          updates: { channel: "stable", apps: true, cobalt: false },
          notes: {
            can_update_now: true,
            channel: "stable",
            installed: "0.3.91",
            releases: [{ version: "0.3.92", published: "Dec 20", notes: "Changes for the new version" }],
          },
        })[q.get("what")] || {},
      "/api/reader/change": {},
      "/api/reader/check": { job: 1 },
      "/api/job": (q) => ({
        title: "Checking your reader",
        text: "Success",
        running: q.get("id") === "44",
        ok: true,
        next: 7,
      }),
      "/api/send/address": { job: 14 },
      "/api/send/file": { name: "Example.epub", upload: 7, app: { name: "books", title: "Books" } },
      "/api/send/start": { job: 15 },
      "/api/reader/restore": { job: 12 },
      "/api/panels/run": { job: 13 },
      "/api/repair": { found: ["Missing menu entry"], lines: ["Back up data", "Restore menu entry"] },
      "/api/reader/repair": { job: 2 },
      "/api/reader/backup": { job: 3 },
      "/api/dictionaries": {
        dictionaries: [{ name: "English", bytes: 1024 }],
        files: 1,
        most_files: 5,
        bytes: 1024,
      },
    };
    await page.route("**/*", async (route) => {
      const req = route.request(),
        { pathname: path, searchParams: q, origin } = new URL(req.url());
      if (origin !== new URL(url).origin) return route.abort();
      if (path === "/") return route.fulfill({ path: join(assets, "index.html") });
      if (["/app.js", "/app.css", "/logic.mjs", "/path.mjs", "/panels.mjs"].includes(path))
        return route.fulfill({ path: join(assets, path.slice(1)) });
      if (!path.startsWith("/api/") || path === "/api/shot" || path === "/api/reader/picture")
        return route.fulfill({ status: 404 });
      const body = path === "/api/send/file" ? {} : (req.postDataJSON() ?? {});
      calls.push([path, body, q.toString()]);
      if (!fixture[path]) errors.push("Unexpected request " + path);
      const data = fixture[path] || {};
      return route.fulfill({ json: typeof data === "function" ? data(q) : data });
    });
    await page.goto(url);
    const click = async (name) => page.getByRole("button", { name, exact: true }).first().click();
    const go = async (hash) => {
      await page.evaluate((h) => (location.hash = h), hash);
      await page.locator("#place-" + hash.split("/")[0]).waitFor({ state: "visible" });
      await page.evaluate(
        () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(() => resolve()))),
      );
    };
    await page.getByText("100.64.0.8").waitFor();
    await click("Check connection");
    await click("Done");
    await go("settings/sleep");
    await page.locator(".pictures").waitFor();
    const changed = page.waitForResponse("**/api/reader/change");
    await page.getByLabel("Refresh", { exact: true }).selectOption("battery");
    await changed;
    await page.getByLabel("Refresh", { exact: true }).waitFor({ state: "visible" });
    assert(
      calls.some(
        ([p, v]) => p === "/api/reader/change" && v.what === "wallpaper.mode" && v.value === "battery",
      ),
    );
    await page.getByText("The Cobalt Times", { exact: true }).last().click();
    await page.getByLabel("Section 2").selectOption("science");
    await click("Use This Edition");
    await go("settings/updates");
    await page.getByText("Release Notes", { exact: true }).waitFor();
    page.once("dialog", (d) => d.dismiss());
    await click("Check and Update…");
    assert(!calls.some(([p, v]) => v.what === "updates.now"));
    await go("apps");
    await page.locator(".shelf").first().waitFor();
    await click("Updates");
    assert.equal(await page.locator(".tile").count(), 2);
    await page.fill("#find-app", "birds");
    assert.equal(await page.locator(".tile").count(), 1);
    await page.fill("#find-app", "");
    await click("On Reader");
    assert.equal(await page.locator(".tile").count(), items.length);
    await page.getByLabel("Manage apps on").selectOption("wifi:Libra Colour");
    await go("send");
    assert.equal(await page.inputValue("#send-to"), other.name);
    await click("Show All");
    assert.equal(await page.locator("#transfer-list .setting").count(), 5);
    // The active reader from Apps must be used for the whole transfer.
    await page.getByLabel("Article link").fill("https://example.org/article");
    await page.getByText("Article options", { exact: true }).click();
    await page.getByLabel("Article pictures").selectOption("none");
    const queued = page.waitForResponse("**/api/send/address");
    await click("Send Later");
    await queued;
    assert(
      calls.some(
        ([p, v]) => p === "/api/send/address" && v.reader === other.name && v.pictures === "none" && v.later,
      ),
    );
    await page.locator("#place-send .drop button:enabled").waitFor();
    await page.locator("#place-send input[type=file]").setInputFiles({
      name: "Example.epub",
      mimeType: "application/epub+zip",
      buffer: Buffer.from("sample"),
    });
    await page.getByText("Example.epub", { exact: true }).waitFor();
    const book = page.waitForResponse("**/api/send/start");
    await page.getByRole("button", { name: "Send Later", exact: true }).first().click();
    await book;
    assert(
      calls.some(
        ([p, v]) => p === "/api/send/start" && v.reader === other.name && v.to === "books" && v.later,
      ),
    );
    await click("Send another file");
    for (const width of [390, 760, 820, 1140]) {
      await page.setViewportSize({ width, height: 820 });
      for (const hash of ["reader", "apps", "send", "settings/sleep", "settings/updates", "tools/mirror"]) {
        await go(hash);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
        if (overflow > 1) errors.push([hash, width, overflow]);
      }
    }
    await go("tools/files");
    assert((await page.locator("#place-tools").innerText()).includes("Save article as EPUB"));
    await go("service");
    await click("Show versions");
    await page.getByText("Success", { exact: true }).first().waitFor();
    assert(calls.some(([p, v]) => p === "/api/panels/run" && v.action === "version-full"));
    await go("reader");
    await page
      .getByRole("button", { name: /add (a |another )?reader/i })
      .first()
      .click();
    await page
      .getByText(/already set up.*address/i)
      .first()
      .click();
    await page.getByPlaceholder("192.168.1.10").fill("192.168.1.10");
    await page.getByPlaceholder("Reader name", { exact: true }).fill("New Kobo");
    page.once("dialog", (d) => d.dismiss());
    await click("Save Reader…");
    assert(!calls.some(([p]) => p === "/api/readers/pair"));
    mounted = true;
    await go("reader");
    await page.reload();
    await click("Review Repair…");
    await page.getByText("Restore menu entry", { exact: false }).first().waitFor();
    await click("Cancel");
    assert(!calls.some((c) => c[0] === "/api/reader/repair"));
    await page.getByRole("link", { name: "Manage", exact: true }).click();
    await page.getByText("English", { exact: true }).waitFor();
    assert(calls.some(([p, _, q]) => p === "/api/dictionaries" && q.includes("volume=")));
    await go("reader");
    await page.getByRole("link", { name: "Restore…" }).click();
    await click("Preview Restore");
    await page.getByRole("button", { name: "Restore…", exact: true }).waitFor();
    assert(
      calls.some(
        ([p, v]) => p === "/api/reader/restore" && v.action === "preview" && v.volume === cable.volume,
      ),
    );
    page.once("dialog", (d) => d.dismiss());
    await click("Restore…");
    assert(!calls.some(([p, v]) => p === "/api/reader/restore" && v.action === "restore"));
    await go("reader");
    await click("Back Up Now");
    await click("Done");
    assert(calls.some(([p, v]) => p === "/api/reader/backup" && v.volume === cable.volume));
    mounted = false;
    reconnect = true;
    await page.reload();
    await page.locator("#activity .setting").first().waitFor();

    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
