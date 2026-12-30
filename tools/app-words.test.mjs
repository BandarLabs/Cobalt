import test from "node:test";
import assert from "node:assert/strict";
import { appFolders, checkApp, problems } from "./app-words.mjs";

test("every table an app brings is complete and carried by its program", () => {
  assert.deepEqual(appFolders().flatMap(checkApp), []);
});

test("an app may bring some of the languages, or only English", () => {
  assert.deepEqual(problems("en\n"), []);
  assert.deepEqual(problems("en\tde\nOpen {0}\t{0} öffnen\n{#0} rows\t{0} Reihen\n"), []);
});

test("a table that would show the wrong words is refused with the line at fault", () => {
  for (const [table, reason] of [
    ["Open\tÖffnen\n", /must name the languages/],
    ["en\txx\nOpen\tOpen\n", /no language "xx"/],
    ["en\tde\tde\nOpen\ta\tb\n", /named twice/],
    ["en\tde\nOpen\n", /line 2 has 1 columns, not 2/],
    ["en\tde\nOpen\t\n", /line 2 is empty or padded in de/],
    ["en\tde\nOpen\tAuf\nOpen\tÖffnen\n", /line 3 repeats "Open"/],
    ["en\tde\nOpen {0}\tÖffnen\n", /line 2 has other values in de/],
    ["en\tde\nOpen {1}\t{1} öffnen\n", /from \{0\} without a gap/],
    ["en\tde\nOpen {0}{1}\t{0}{1} öffnen\n", /nothing between them/],
    ["en\tde\r\nOpen\tÖffnen\r\n", /line feed alone/],
  ]) assert.match(problems(table).join("\n"), reason, table);
});
