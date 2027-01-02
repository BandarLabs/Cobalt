import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  accountFields,
  availableTasks,
  appTool,
  panels,
  padColumns,
  padAction,
  deckIcons,
  ankiLink,
  ankiSummary,
  isAnki,
  statsSummary,
} from "../crates/kobo-cli/src/ui/page/panels.mjs";

test("every app action has one fixed operation and the Swift panel ids have a browser destination", () => {
  const source = readFileSync(new URL("../crates/kobo-cli/src/ui/api/panels.rs", import.meta.url), "utf8");
  const ids = panels.flatMap((panel) => (panel.tasks || []).map((task) => task.id));
  assert.equal(ids.length, new Set(ids).size);
  for (const id of ids) assert.ok(source.includes('"' + id + '" =>'), id);
  const native = readFileSync(
    new URL("../desktop/macos/Sources/CobaltKit/PanelWire.swift", import.meta.url),
    "utf8",
  )
    .split("public enum PanelApp:")[1]
    .split("public var id:")[0];
  const apps = [...native.matchAll(/case (\w+)(?: = "(\w+)")?/g)].map((match) => match[2] || match[1]);
  assert.ok(apps.length >= 18);
  for (const id of apps) assert.ok(appTool(id, [{ id: "readlater" }]), id);
  assert.equal(appTool("syncthing", []), "sync");
  assert.equal(appTool("readlater", [{ id: "readlater" }]), "accounts");
  assert.equal(appTool("unknown", []), null);
});

test("The reading stats picture is described by its numbers and never by a title", () => {
  const data = { year: 2026, days_read: 1, days_in_a_row: 1, books: 1204, finished: 1, pages: 4310, articles_read: 86, words: 214903 };
  assert.equal(statsSummary(data), "1 day read in 2026. 1 of 1,204 books finished. 4,310 pages. 86 articles read. 214,903 words.");
  assert.match(statsSummary({ ...data, days_in_a_row: 6 }), /6 days in a row/);
  assert.doesNotMatch(statsSummary({ ...data, year: null }), /2026|null/);
});

test("account fields follow the CLI and mask both Wallabag secrets", () => {
  assert.deepEqual(Object.keys(accountFields({})), ["token"]);
  assert.deepEqual(Object.keys(accountFields({ server: true })), ["server", "token"]);
  const login = accountFields({ server: true, username: true, client: true });
  assert.deepEqual(Object.keys(login), ["server", "client", "secret", "username", "token"]);
  assert.equal(login.secret.type, "password");
  assert.equal(login.token.type, "password");
});

test("Deck shares the reader's icon names and adaptive columns", () => {
  const glyphs = readFileSync(new URL("../crates/kobo-ui/src/deck_icons.rs", import.meta.url), "utf8");
  const names = [...glyphs.matchAll(/\("([\w-]+)", Self::/g)].map((match) => match[1]);
  assert.equal(names.length, 32);
  assert.deepEqual(Object.keys(deckIcons).sort(), names.sort());
  assert.deepEqual([1, 4, 5, 9, 10, 15].map(padColumns), [2, 2, 3, 3, 4, 4]);
});

test("Deck recognizes simple launches without changing compound commands", () => {
  for (const run of ["open -a Safari", "gtk-launch Safari || Safari", 'start "" "Safari"'])
    assert.deepEqual(padAction({ run }), { kind: "launch", target: "Safari" });
  assert.deepEqual(padAction({ run: "xdg-open 'https://example.org'" }), {
    kind: "url",
    target: "https://example.org",
  });
  const run = "open -a Safari && echo hello";
  assert.deepEqual(padAction({ run }), { kind: "run", target: run });
});

test("Anki search is scoped to shared decks and import reports use the final summary", () => {
  assert.equal(ankiLink(" "), "https://ankiweb.net/shared/decks");
  assert.equal(ankiLink("  A & B "), "https://ankiweb.net/shared/decks?search=A+%26+B");
  assert.ok(isAnki("Sending collection.APKG") && isAnki("new.colpkg") && !isAnki("deck.apkg.part"));
  assert.deepEqual(ankiSummary("Flashcards: old\nFlashcards: 5 cards\nStudy note: custom schedule\n"), {
    summary: "5 cards",
    study: "custom schedule",
  });
});

test("Stash previews first and confirms before updating either side", () => {
  const stash = panels.find(panel => panel.id === "stash");
  assert.deepEqual(stash.tasks.map(task => task.id), ["stash-preview", "stash-sync", "stash-push"]);
  assert.equal(stash.tasks[0].warning, "");
  for (const task of stash.tasks.slice(1)) assert.match(task.warning, /replace/i);
  const receive = panels.find(panel => panel.id === "receive");
  assert.ok(!receive.tasks[0].fields.source.options.includes("stash"));
});

test("before pairing, offer file preparation and USB tasks without network writes", () => {
  const tools = (id) => panels.find(panel => panel.id === id);
  const available = id => (availableTasks(tools(id), null) ?? []).map(task => task.id);
  assert.ok(available("musicstand").includes("music-score"));
  assert.deepEqual(available("frame"), ["frame-preview"]);
  assert.deepEqual(available("rss"), ["feed-check"]);
  assert.deepEqual(available("receive"), []);
  const flashcards = available("flashcards");
  for (const task of ["cards-preview", "cards-merge", "cards-stage", "cards-reviews"]) {
    assert.ok(flashcards.includes(task));
  }
  assert(!flashcards.includes("cards-send"));
  for (const panel of panels) assert.equal(availableTasks(panel, "Reader"), panel.tasks);
});
