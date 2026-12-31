// Run with Node and Playwright Chromium. Serve the bundled page through
// intercepted requests only. No live reader, network or daemon is needed.
const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { join } = require("node:path");
const { pathToFileURL } = require("node:url");
const assets = join(__dirname, "../crates/kobo-cli/src/ui/page");
const url = "http://127.0.0.1:7800/";
(async () => {
  const { panels } = await import(pathToFileURL(join(assets, "panels.mjs")));
  const browser = await chromium.launch({ executablePath: process.env.KOBO_TEST_CHROMIUM });
  try {
    const page = await browser.newPage({
      viewport: { width: 1160, height: 850 },
      colorScheme: "dark",
      timezoneId: "Asia/Kolkata",
    });
    const errors = [],
      calls = [];
    page.on("pageerror", (e) => {
      console.log("PAGE", e);
      errors.push(String(e));
    });
    page.setDefaultTimeout(10000);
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
    const stats = (q) => ({
      received: 1798700000,
      kept: q.get("reader") === other.name,
      year: 2026,
      days_read: 292,
      days_in_a_row: 6,
      books: 212,
      finished: 12,
      pages: 4310,
      articles_read: 86,
      words: 214903,
    });
    let releaseWifi;
    const pendingWifi = new Promise((resolve) => {
      releaseWifi = resolve;
    });
    const fixture = {
      "/api/goodbye": {},
      "/api/store": {
        apps: {
          frame: {
            title: "Frame",
            shots: [{ name: "frame.png", caption: "A photo", width: 1072, height: 1448 }],
          },
        },
        groups: [],
      },
      "/api/state": status,
      "/api/deck": { pages: [], version: "1", icons: ["default"], presets: ["home"], max_pages: 6 },
      "/api/anki/downloads": { enabled: false, files: [] },
      "/api/accounts": {
        accounts: [
          { id: "readeck", title: "Readeck", service: "Readeck", server: true },
          { id: "readlater", title: "Read Later", service: "Wallabag", server: true, username: true, client: true },
        ],
      },
      "/api/browsers": { browsers: [] },
      "/api/send": {
        readers: [clara, other],
        waiting: [],
        history,
        reached: { reader: clara.name, at: Date.now() / 1000 - 9 * 86400 },
      },
      "/api/readers/find": {
        found: [{ ...clara, via: "tailscale", address: "100.64.0.8", battery: { percent: 35 } }],
      },
      "/api/apps": { apps: items },
      "/api/apps/catalog": { apps: items },
      "/api/reader/read": (q) =>
        ({
          sleep,
          frame: {
            photos: [
              { id: "a", title: "Coast" },
              { id: "b", title: "Harbour" },
            ],
          },
          timezone: { zone: null },
          zones: { zones: [{ id: "Asia/Kolkata", city: "Kolkata", offset_minutes: 330 }] },
          updates: { channel: "stable", apps: true, cobalt: false },
          stats: stats(q),
          notes: {
            can_update_now: true,
            channel: "stable",
            installed: "0.3.91",
            releases: [
              {
                version: "0.3.92",
                published: "Dec 20",
                url: "https://example.org/release",
                notes: "Changes for the new version",
              },
            ],
          },
        })[q.get("what")] || {},
      "/api/reader/change": (_, body) =>
        body.what.startsWith("wallpaper.")
          ? { now: sleep }
          : body.what === "timezone.set"
            ? { now: { zone: { id: body.value } } }
            : {},
      "/api/reader/wifi": () => pendingWifi,
      "/api/panels/file": { upload: 11 },
      "/api/app/file": { job: 16 },
      "/api/reader/check": { job: 1 },
      "/api/job": (q) => ({
        title: "Checking your reader",
        text: q.get("id") === "15"
          ? 'Example.epub is unchanged since it was sent to Books on "Libra Colour", so there is nothing to send.'
          : q.get("id") === "17"
            ? 'Example.epub is already in the Books folder on "Libra Colour", so nothing was sent.'
            : "Success",
        running: q.get("id") === "44",
        ok: true,
        next: 7,
      }),
      "/api/send/address": { job: 14 },
      "/api/send/file": { name: "Example.epub", upload: 7, app: { name: "books", title: "Books" } },
      "/api/send/start": (_, body) => ({ job: body.resend ? 17 : 15 }),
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
    const files = new Map([
      ["/logo.svg", "assets/cobalt-logo.svg"],
      ["/literata.woff", "docs/fonts/Literata-SemiBold.woff"],
      ["/atkinson.woff", "docs/fonts/AtkinsonHyperlegible-Regular.woff"],
      ["/atkinson-bold.woff", "docs/fonts/AtkinsonHyperlegible-Bold.woff"],
      ["/api/reader/picture?name=cobalt.great-wave.jpg", "assets/wallpapers/great-wave.jpg"],
    ]);
    await page.route("**/*", async (route) => {
      const req = route.request(),
        { pathname: path, searchParams: q, origin } = new URL(req.url());
      if (origin !== new URL(url).origin) return route.abort();
      const local = files.get(path + new URL(req.url()).search);
      if (local) return route.fulfill({ path: join(__dirname, "..", local) });
      if (path === "/") return route.fulfill({ path: join(assets, "index.html") });
      if (["/app.js", "/app.css", "/logic.mjs", "/path.mjs", "/panels.mjs", "/recording.mjs"].includes(path))
        return route.fulfill({ path: join(assets, path.slice(1)) });
      if (path === "/api/reader/stats.png") {
        calls.push([path, {}, q.toString()]);
        return route.fulfill({ path: process.env.KOBO_TEST_STATS_PNG || join(__dirname, "../assets/wallpapers/great-wave.jpg") });
      }
      if (!path.startsWith("/api/") || path === "/api/shot" || path === "/api/reader/picture")
        return route.fulfill({ status: 404 });
      const body = path.endsWith("/file") ? {} : (req.postDataJSON() ?? {});
      calls.push([path, body, q.toString()]);
      if (!fixture[path]) errors.push("Unexpected request " + path);
      const data = fixture[path] || {};
      return route.fulfill({ json: typeof data === "function" ? await data(q, body) : data });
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
    await go("send");
    await page.locator("#place-send").getByText("Connected via Tailscale").waitFor();
    assert.doesNotMatch(await page.locator("#place-send").innerText(), /9 days ago/);
    await go("reader");
    assert.equal(calls.filter(([path]) => path === "/api/readers/find").length, 1);
    await click("Check connection");
    await click("Done");
    await go("tools/stats");
    const picture = page.getByRole("img", { name: /292 days read in 2026/ });
    await picture.waitFor();
    await page.waitForFunction(() => document.querySelector(".stats-picture").complete);
    assert(await picture.evaluate((image) => image.naturalWidth > 0));
    const saved = page.waitForEvent("download");
    await page.getByRole("link", { name: "Download PNG" }).click();
    assert.equal((await saved).suggestedFilename(), "My reading.png");
    assert(calls.every(([p, _, q]) => p !== "/api/reader/stats.png" || q.includes("received=1798700000")));
    if (process.env.KOBO_TEST_PICTURES) {
      const { width } = page.viewportSize();
      await page.setViewportSize({ width, height: 1000 });
      await page.screenshot({ path: join(process.env.KOBO_TEST_PICTURES, "browser-dark.png") });
      await page.emulateMedia({ colorScheme: "light" });
      await page.getByRole("combobox").first().selectOption(other.name);
      await page.getByText("Libra Colour is not answering").waitFor();
      await page.waitForFunction(() => document.querySelector(".stats-picture").complete);
      await page.screenshot({ path: join(process.env.KOBO_TEST_PICTURES, "browser-light-kept.png") });
      await page.getByRole("combobox").first().selectOption(clara.name);
      await page.emulateMedia({ colorScheme: "dark" });
      await page.setViewportSize({ width, height: 850 });
    }
    await go("settings/timezone");
    const zone = page.getByLabel("Time zone", { exact: true });
    await zone.waitFor();
    await page.getByRole("link", { name: "Manage", exact: true }).waitFor();
    assert.match(await zone.innerText(), /Kolkata \(UTC\+05:30\)/);
    await click("Use this computer’s time zone");
    await page.waitForFunction(
      () => document.querySelector('select[aria-label="Time zone"]').value === "Asia/Kolkata",
    );
    assert(
      calls.some(
        ([p, b]) => p === "/api/reader/change" && b.what === "timezone.set" && b.value === "Asia/Kolkata",
      ),
    );
    releaseWifi({ supported: true, on: null });
    const wifi = page.getByLabel("Keep Wi-Fi on");
    await wifi.waitFor();
    assert.equal(await wifi.inputValue(), "");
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
    await page.getByText("Weather, Reading Life and agenda", { exact: true }).click();
    await page.getByLabel("Latitude").fill("-33.86");
    await page.getByLabel("Longitude").fill("151.21");
    await page.getByLabel("City", { exact: true }).fill("Sydney");
    const locationSaved = page.waitForResponse("**/api/reader/change");
    await click("Set weather location");
    await locationSaved;
    assert(calls.some(([p, b]) => b.what === "wallpaper.location" && b.value === "-33.86,151.21,Sydney"));
    assert.equal(calls.filter(([p, _, q]) => p === "/api/reader/read" && q.includes("what=sleep")).length, 1);
    await page.getByText("Weather, Reading Life and agenda", { exact: true }).click();
    const agenda = page.locator('#place-settings input[accept=".tsv,.txt"]');
    page.once("dialog", (d) => d.accept());
    const agendaSent = page.waitForResponse("**/api/panels/run");
    await agenda.setInputFiles({
      name: "Events.tsv",
      mimeType: "text/plain",
      buffer: Buffer.from("2026-12-20\t14:00\tRead"),
    });
    await agendaSent;
    assert(
      calls.some(
        ([p, b]) =>
          p === "/api/panels/run" &&
          b.reader === clara.name &&
          b.action === "wallpaper-agenda" &&
          b.files[0] === 11,
      ),
    );
    await page.locator("#place-settings fieldset:enabled").waitFor();
    const pictures = page.locator("#place-settings input[type=file][multiple]");
    page.once("dialog", (d) => d.accept());
    const uploaded = page.waitForResponse("**/api/app/file?*");
    await pictures.setInputFiles(
      ["first.png", "last.png"].map((name) => ({
        name,
        mimeType: "image/png",
        buffer: Buffer.from("image"),
      })),
    );
    await uploaded;
    assert(
      calls.some(
        ([p, _, q]) => p === "/api/app/file" && q.includes("app=wallpaper") && q.includes("batch=1"),
      ),
    );
    await go("settings/updates");
    await page.getByText("Release Notes", { exact: true }).waitFor();
    page.once("dialog", (d) => d.dismiss());
    const channel = page.getByLabel("Update channel");
    await channel.selectOption("beta");
    assert.equal(await channel.inputValue(), "stable");
    assert(!calls.some(([p, b]) => b.what === "updates.channel"));
    await page.getByText("0.3.92 · Dec 20", { exact: true }).click();
    assert.equal(
      await page.getByRole("link", { name: "Release page" }).getAttribute("href"),
      "https://example.org/release",
    );
    page.once("dialog", (d) => d.dismiss());
    await click("Check and Update…");
    assert(!calls.some(([p, v]) => v.what === "updates.now"));
    await go("apps");
    await page.locator(".shelf").first().waitFor();
    // Dragging a catalog entry inside the window is not an article transfer.
    const tiles = page.locator(".tile a");
    await tiles.first().dragTo(tiles.nth(1));
    assert.equal(new URL(page.url()).hash, "#apps");
    assert(!calls.some(([path]) => path === "/api/send/address"));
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
    assert.doesNotMatch(await page.locator("#place-send").innerText(), /Tailscale|9 days ago/);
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
    const send = page.locator("#place-send");
    await send.getByText("Previously sent.", { exact: true }).waitFor();
    assert.equal(await send.getByText("Sent.", { exact: true }).count(), 0);
    await page.selectOption("#send-to", clara.name);
    assert.equal(await send.getByRole("button", { name: "Check and resend…" }).count(), 0);
    await page.selectOption("#send-to", other.name);
    page.once("dialog", (d) => d.dismiss());
    await click("Check and resend…");
    assert.equal(calls.filter(([p]) => p === "/api/send/file").length, 1);
    page.once("dialog", (d) => d.accept());
    await click("Check and resend…");
    await send.getByText("Already on the reader.", { exact: true }).waitFor();
    assert.equal(calls.filter(([p]) => p === "/api/send/file").length, 2);
    assert(calls.some(([p, v]) => p === "/api/send/start" && v.resend && v.reader === other.name && !v.later));
    assert.equal(await send.getByRole("button", { name: "Check and resend…" }).count(), 0);
    await click("Send another file");
    // A web link dropped outside the Send screen still goes to the reader.
    await go("apps");
    const dropped = page.waitForResponse("**/api/send/address");
    await page.locator("#place-apps").evaluate((target) => {
      const dataTransfer = new DataTransfer();
      dataTransfer.setData("text/uri-list", "https://example.org/drop");
      target.dispatchEvent(new DragEvent("drop", { dataTransfer, bubbles: true, cancelable: true }));
    });
    assert.equal((await dropped).request().postDataJSON().url, "https://example.org/drop");
    assert.equal(new URL(page.url()).hash, "#send");
    await page.locator("#place-send .drop button:enabled").waitFor();
    for (const width of [390, 760, 820, 1140]) {
      await page.setViewportSize({ width, height: 820 });
      for (const hash of [
        "reader",
        "apps",
        "apps/frame",
        "send",
        "settings/timezone",
        "settings/sleep",
        "settings/updates",
        "settings/dictionaries",
        "settings/lastbackup",
        "browser",
        "service",
        ...panels.map(({ id }) => "tools/" + id),
      ]) {
        await go(hash);
        if (hash.startsWith("tools/")) {
          const panel = panels.find(({ id }) => hash === "tools/" + id);
          await page.locator("#title-tools").filter({ hasText: panel.title }).waitFor();
        }
        const failure = page.locator("#place-" + hash.split("/")[0] + " .wrong:visible");
        if (await failure.count()) errors.push([hash, width, await failure.allInnerTexts()]);
        const overflow = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth);
        if (overflow > 1) errors.push([hash, width, overflow]);
      }
    }
    await go("tools/accounts");
    const account = page.getByLabel("App account", { exact: true });
    await page.getByLabel("Access token").fill("example");
    await account.selectOption("readlater");
    assert.equal(await page.getByLabel("Password").inputValue(), "");
    await account.selectOption("readeck");
    assert.equal(await page.getByLabel("Access token").inputValue(), "");
    await go("tools/frame");
    await page.getByLabel("Select Coast").check();
    await page.getByLabel("Select Harbour").check();
    await page.getByRole("button", { name: "Remove selected (2)", exact: true }).waitFor();
    await click("Deselect all");
    assert.equal(await page.locator("#place-tools input:checked").count(), 0);
    await go("tools/fieldbook");
    const tasks = page.getByLabel("Action", { exact: true });
    await tasks.selectOption("pack-folder-check");
    await page.getByLabel("Source folder").fill("/Users/Owner/Birds");
    await tasks.selectOption("pack-folder-send");
    assert.equal(await page.getByLabel("Source folder").inputValue(), "/Users/Owner/Birds");
    await page.getByLabel("Replace existing items on the reader").check();
    page.once("dialog", (d) => d.dismiss());
    await click("Send pack with photos");
    assert(!calls.some(([p, b]) => b.action === "pack-folder-send"));
    await go("tools/rss");
    const feed = page.locator("#place-tools input[type=file]");
    await feed.setInputFiles({
      name: "News.opml",
      mimeType: "application/xml",
      buffer: Buffer.from("<opml/>"),
    });
    await tasks.selectOption("feed-send");
    assert.equal(await feed.evaluate((input) => input.files[0].name), "News.opml");
    await go("tools/stash");
    await page.getByLabel("Source folder").fill("/Users/Owner/Clippings");
    await tasks.selectOption("stash-sync");
    assert.equal(await page.getByLabel("Source folder").inputValue(), "/Users/Owner/Clippings");
    await go("tools/files");
    assert((await page.locator("#place-tools").innerText()).includes("Save article as EPUB"));
    await go("service");
    assert.equal(await page.getByRole("button", { name: "Update…", exact: true }).count(), 0);
    await page.getByRole("link", { name: "Installation guide" }).waitFor();
    await click("Show versions");
    await page.locator("#place-service").getByText("Success", { exact: true }).waitFor();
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

    // A fresh user has no saved device. Use the same page for every
    // platform and let the local service describe its installation support.
    const firstRun = async (os, release, reader, extra = {}) => {
      const state = status();
      fixture["/api/state"] = {
        ...state,
        saved: [],
        jobs: [],
        readers: reader ? [reader] : [],
        computer: { ...state.computer, os, release, ejects: os === "macos" },
        ...extra,
      };
      await page.reload();
      await page.locator("#place-reader h2").first().waitFor();
    };
    const fresh = { ...cable, cobalt: null, saved_as: null, repair: [], standing: null };
    const readerPage = page.locator("#place-reader");
    const action = (name) => readerPage.getByRole("button", { name, exact: true });
    const link = (name) => readerPage.getByRole("link", { name, exact: true });
    const noInstall = async () => {
      assert.equal(
        await readerPage
          .getByRole("button", {
            name: /Review installation|Install Cobalt|Link this computer|Install again|Update to/,
          })
          .count(),
        0,
      );
    };
    await page.emulateMedia({ colorScheme: "light" });
    await page.setViewportSize({ width: 390, height: 840 });
    await firstRun("windows", null);
    assert.equal(
      await link("Open browser installer").getAttribute("href"),
      "https://bandarlabs.github.io/Cobalt/install/",
    );
    assert.match(
      await link("Windows setup instructions").getAttribute("href"),
      /WINDOWS.md#link-a-kobo-installed-from-the-browser/,
    );
    assert.doesNotMatch(await readerPage.innerText(), /Waiting for USB/);
    assert.match(await readerPage.innerText(), /Add a reader by address/);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth), 0);
    // Only the local or USB tools should be offered before pairing.
    await go("tools/flashcards");
    await tasks.selectOption("cards-preview");
    const original = page.getByLabel("Collection", { exact: true });
    await original.setInputFiles({ name: "Original.cobfc", mimeType: "application/octet-stream", buffer: Buffer.from("test") });
    await page.getByLabel("Card number (optional)").fill("2");
    await page.getByLabel("Save as").fill("C:\\Users\\Owner\\Card.html");
    await click("Preview cards");
    await page.locator("#place-tools fieldset:enabled").waitFor();
    assert(calls.some(([p, v]) => p === "/api/panels/run" && v.action === "cards-preview" && v.card === 2 && !v.reader));
    await tasks.selectOption("cards-merge");
    assert.equal(await original.evaluate((input) => input.files[0].name), "Original.cobfc");
    await page.getByLabel("Anki deck").setInputFiles({ name: "New.apkg", mimeType: "application/octet-stream", buffer: Buffer.from("test") });
    await page.getByLabel("Save as").fill("C:\\Users\\Owner\\New.cobfc");
    await click("Merge deck into a copy");
    await page.locator("#place-tools fieldset:enabled").waitFor();
    assert(calls.some(([p, v]) => p === "/api/panels/run" && v.action === "cards-merge" && v.files.length === 2));
    assert.equal(await tasks.locator("option[value=cards-send]").count(), 0);
    await tasks.selectOption("cards-stage");
    await page.getByText(/Connect your Kobo by USB and choose Connect/).waitFor();

    // A silent local stream exercises Chromium's actual encoder and decoder.
    // No physical microphone or permissions are used by the test.
    await page.evaluate(() => {
      navigator.mediaDevices.getUserMedia = async () => { throw new Error("denied"); };
    });
    await go("tools/musicstand");
    await click("Record microphone");
    await page.getByText(/Microphone unavailable/).waitFor();
    await page.evaluate(() => {
      navigator.mediaDevices.getUserMedia = async () => {
        window.context = new AudioContext();
        await window.context.resume();
        const node = window.context.createMediaStreamDestination();
        const silent = window.context.createBufferSource();
        silent.buffer = window.context.createBuffer(1, 48000, 48000);
        silent.loop = true;
        silent.connect(node);
        silent.start();
        window.testStream = node.stream;
        return node.stream;
      };
    });
    const trackState = () => page.evaluate(() => window.testStream.getTracks()[0].readyState);
    const fileCount = () => calls.filter(([p]) => p === "/api/panels/file").length;
    const countBefore = fileCount();
    await click("Record microphone");
    await page.getByText(/^Recording · [1-9]\d* s$/).waitFor();
    await click("Stop recording");
    await page.getByText(/Recording ready/).waitFor();
    assert.equal(await trackState(), "ended");
    const header = await page.getByLabel("Recording or MIDI").evaluate(async (input) => {
      const file = input.files[0];
      const bytes = new DataView(await file.arrayBuffer());
      return [file.name, bytes.getUint32(0), bytes.getUint32(8), bytes.getUint16(22, true), bytes.byteLength > 44];
    });
    assert.deepEqual(header, ["Recording.wav", 0x52494646, 0x57415645, 1, true]);
    assert.equal(fileCount(), countBefore);
    await click("Clear recording");
    assert.equal(await page.getByLabel("Recording or MIDI").evaluate(input => input.files.length), 0);
    await page.evaluate(() => window.context.close());
    await click("Record microphone");
    await page.getByRole("button", { name: "Stop recording" }).waitFor();
    await go("reader");
    assert.equal(await trackState(), "ended");
    await page.evaluate(() => window.context.close());

    await firstRun("windows", null, fresh);
    await link("Open browser installer").waitFor();
    await noInstall();
    await firstRun("windows", null, { ...cable, saved_as: null, standing: null });
    await link("Windows setup instructions").waitFor();
    assert.equal(await link("Open browser installer").count(), 0);
    await noInstall();
    await firstRun("linux", null);
    await link("Mac and Linux setup").waitFor();
    await firstRun("linux", "0.3.92", {
      ...fresh,
      firmware: "5.2",
      supported: false,
      refusal: "This firmware cannot start Cobalt.",
    });
    await link("Supported readers").waitFor();
    assert.equal(await link("Open browser installer").count(), 0);
    await noInstall();
    await firstRun("macos", "0.3.92", { ...fresh, writable: false });
    await link("USB help").waitFor();
    await noInstall();
    await firstRun("macos", "0.3.92", null, { blocked: ["/Volumes/KOBOeReader"] });
    assert.match(await readerPage.innerText(), /Removable Volumes/);
    await firstRun("linux", "0.3.92");
    assert.match(await readerPage.innerText(), /USB data cable/);
    fixture["/api/plan"] = { undo: false, lines: ["Copy Cobalt"] };
    await firstRun("linux", "0.3.92", fresh);
    await action("Review installation").click();
    await action("Install Cobalt 0.3.92").waitFor();
    await action("Cancel").click();
    await action("Review installation").waitFor();
    await firstRun("macos", "0.3.92", { ...cable, saved_as: null });
    await action("Link this computer").waitFor();
    assert(!calls.some(([p]) => p === "/api/reader/install" || p === "/api/reader/remove"));
    // A second service can end this window’s session without stopping
    // either service. In particular, closing the old tab must be safe.
    const nextState = async (status, kind) => {
      await page.route("**/api/state", (route) => route.fulfill({ status, json: { kind } }), { times: 1 });
      const reply = page.waitForResponse((r) => r.url().endsWith("/api/state") && r.status() === status);
      await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
      await reply;
    };
    const lost = page.locator("#place-lost");
    await nextState(401, "session");
    await lost.waitFor();
    assert.match(await lost.innerText(), /another window/);
    assert.doesNotMatch(await lost.innerText(), /stopp|shutting down/i);
    assert(await page.locator(".places").isHidden());
    await page.reload();
    await readerPage.getByRole("button", { name: "Link this computer" }).waitFor();
    await nextState(503, "stopping");
    await lost.waitFor();
    assert.match(await lost.innerText(), /shutting down/);
    await page.reload();
    await readerPage.getByRole("button", { name: "Link this computer" }).waitFor();
    await page.route("**/api/state", (route) => route.abort(), { times: 3 });
    await lost.getByRole("button", { name: "Reconnect" }).waitFor();
    assert.match(await lost.innerText(), /Can’t reach/);
    await click("Reconnect");
    await readerPage.getByRole("button", { name: "Link this computer" }).waitFor();
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exitCode = 1;
});
