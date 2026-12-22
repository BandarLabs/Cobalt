import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { interpolate, waitingFacts, lastReached, keptWaiting, tileStanding, uploadRefusal } from "../crates/kobo-cli/src/ui/page/logic.mjs";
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
  for (const file of ["app.js", "panels.mjs", "logic.mjs", "path.mjs"]) {
    for (const [, key] of read("crates/kobo-cli/src/ui/page/" + file).matchAll(/\b(?:message|translated|formatMessage)\("([^"]+)"/g)) check(key);
  }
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
