import { fileURLToPath } from "node:url";
import { execFileSync } from "node:child_process";
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { storeApps, storeShelves, interpolate, waitingFacts, lastReached, keptWaiting, tileStanding, uploadRefusal } from "../crates/kobo-cli/src/ui/page/logic.mjs";
import { onTheKobo } from "../crates/kobo-cli/src/ui/page/path.mjs";
import { panels } from "../crates/kobo-cli/src/ui/page/panels.mjs";

const read = path => readFileSync(new URL("../" + path, import.meta.url), "utf8");
const rows = name => read("locales/" + name + ".tsv").trimEnd().split("\n").map(row => row.split("\t"));
const languages = rows("interface").map(row => row[0]);
const catalog = new Map(rows("web").map(row => [row[0], row]));
const words = tag => (key, ...args) => interpolate(catalog.get(key)[languages.indexOf(tag)], ...args);

test("web messages preserve filenames, commands, placeholders and file types", () => {
  const tokens = text => [...text.matchAll(/\{\d+\}|\bkobo (?:ui|update|send)\b|\.(?:apkg|colpkg|zip|tsv|json|html|md|csv|ndjson|cobfc)\b|https?:\/\//g)].map(m => m[0]).sort();
  for (const [source, row] of catalog) {
    assert.equal(row.length, languages.length, source);
    for (const value of row) {
      assert.equal(value, value.trim(), source);
      assert.deepEqual(tokens(value), tokens(source), value);
    }
  }
  assert.equal(interpolate("{1} → {0}", "Save", "report {0} $&.pdf"), "report {0} $&.pdf → Save");
  const name = "$& {1}.pdf";
  assert.equal(uploadRefusal({ name, size: 0 }, 10, words("de")).includes(name), true);
  assert.equal(keptWaiting(name + " is already waiting for your Kobo.", words("de")).includes(name), true);
});

test("web controls and task labels have catalog entries", () => {
  const check = key => assert.ok(catalog.has(key), key);
  for (const file of ["app.js", "panels.mjs", "logic.mjs", "path.mjs", "recording.mjs"]) {
    for (const [, key] of read("crates/kobo-cli/src/ui/page/" + file).matchAll(/\b(?:message|translated|formatMessage)\("([^"]+)"/g)) check(key);
  }
  // The shelves' filters are named in a list, and the store's one-line reason
  // is chosen in another file, so neither is written next to a lookup.
  for (const key of ["All", "On Reader", "Updates"]) check(key);
  for (const [, key] of read("crates/kobo-cli/src/ui/page/logic.mjs").matchAll(/return "([A-Z][^"]* apps\.)"/g)) check(key);
  for (const panel of panels) {
    check(panel.title);
    for (const task of panel.tasks || []) {
      check(task.label);
      if (task.warning) [task.warning].flat().forEach(check);
      for (const field of Object.values(task.fields)) {
        check(field.label);
        if (field.placeholder) check(field.placeholder);
      }
    }
  }
});

test("queue ages, app requirements and Kobo menu instructions use the chosen language", () => {
  const de = words("de");
  const facts = waitingFacts({ kind: "article", site: "Save", since: 0 }, 1, 120000, de, "de");
  assert.equal(facts, "Artikel · Save · vor 2 Minuten");
  assert.match(lastReached({ at: 0 }, 1, 120000, words("pl"), "pl"), /2 minuty temu/);
  assert.equal(tileStanding({ offered: true, minimum: "3.2" }, de), "Benötigt Cobalt 3.2");
  assert.match(onTheKobo("top left", false, de).at(-1), /oben links/);
});

test("store descriptions, setup instructions and release notes follow the selected language", () => {
  execFileSync(process.execPath, [fileURLToPath(new URL("./generate-store-words.mjs", import.meta.url)), "--check"]);
  const sources = new Set(rows("reader-context").filter(([, apps]) => apps.split(",").includes("store")).map(([key]) => key));
  const store = new Map(rows("reader").filter(([key]) => sources.has(key) && !key.includes("{")).map(row => [row[0], row]));
  const entry = {
    title: "Deck", summary: "Summary", description: "Description", release_notes: "Changes",
    setup: [{ text: "Set up", command: "kobo deck init", url: "https://example.com" }],
  };
  const source = { apps: { deck: entry } };
  const app = storeApps(source, null, null, text => "[" + text + "]").get("deck");
  assert.deepEqual([app.title, app.summary, app.description, app.release_notes],
    ["[Deck]", "[Summary]", "[Description]", "[Changes]"]);
  assert.deepEqual(app.setup, [{ ...entry.setup[0], text: "[Set up]" }]);
  assert.equal(entry.setup[0].text, "Set up");
  for (const [key, row] of store) {
    assert.equal(row.length, languages.length, key);
    for (const token of key.match(/brew install poppler|sudo apt install poppler-utils|~\/(?:\.openai|\.elevenlabs|\.exa|\.gemini|\.anthropic)|kobo ui --browser|kobo needles setup|kobo connect|--ca\b|kobo send|kobo clip|https:\/\/cloud\.linkwarden\.app/g) ?? []) {
      for (const cell of row) assert.ok(cell.includes(token), cell);
    }
  }
  assert.ok([...store.keys()].some(key => key.includes("kobo ui --browser")));
});

test("app search and ordering use the selected language", () => {
  const store = {
    apps: { a: { title: "a" }, b: { title: "b" } },
    groups: [{ id: "all", title: "All", apps: ["a", "b"] }],
  };
  const tr = storeShelves(store, null, null, "ışık", "all", key => key === "a" ? "IŞIK" : key, "tr");
  assert.deepEqual(tr.groups[0].apps.map(app => app.id), ["a"]);
  const sv = storeShelves(store, null, null, "", "all", key => key === "a" ? "Ö" : "Z", "sv");
  assert.deepEqual(sv.groups[0].apps.map(app => app.id), ["b", "a"]);
});

test("the store lists every picture caption and group in each interface language", () => {
  const listing = JSON.parse(read("crates/kobo-cli/src/ui/store-listing.json"));
  const captions = new Map(rows("store-captions").map(row => [row[0], row]));
  for (const { title } of listing.groups) assert.ok(catalog.has(title), title);
  for (const { caption } of Object.values(listing.shots).flat()) {
    if (!caption) continue;
    const row = captions.get(caption);
    assert.equal(row?.length, languages.length, caption);
    assert.ok(row.every(text => text && text.trim() === text), caption);
  }
});

test("the magazine's dates and page counts match the words used everywhere else", () => {
  const words = new Map(rows("reader").map(row => [row[0], row]));
  const drawn = read("examples/books/src/page-words.tsv").trimEnd().split("\n").map(row => row.split("\t"));
  for (const row of drawn) {
    assert.equal(row.length, languages.length, row[0]);
    const word = ["Today", "Yesterday", ..."Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ")].find(key => row[0].split(/[ ,]/).includes(key));
    if (word) row.forEach((cell, index) => assert.ok(cell.includes(words.get(word)[index]), cell));
  }
  assert.deepEqual(drawn[0], words.get("{0} of {1}"));
  assert.equal(drawn.length, 28);
});
