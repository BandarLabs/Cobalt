import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { browserStep } from "../crates/kobo-cli/src/ui/page/logic.mjs";
import { deckIcons } from "../crates/kobo-cli/src/ui/page/panels.mjs";

const read = path => readFileSync(new URL("../" + path, import.meta.url), "utf8");
const catalog = new Map(read("locales/web.tsv").trimEnd().split("\n").map(line => {
  const [key, ...translations] = line.split("\t");
  return [key, translations];
}));

function labels(key) {
  const translations = catalog.get(key);
  assert.ok(translations?.every(Boolean), key);
  return translations;
}

test("dynamic store headings, Deck icons and transfer labels are in the web catalog", () => {
  const listing = JSON.parse(read("crates/kobo-cli/src/ui/store-listing.json"));
  for (const group of listing.groups) labels(group.title);
  for (const icon of Object.keys(deckIcons)) {
    labels(icon.replaceAll("-", " ").replace(/\b\w/g, c => c.toUpperCase()));
  }
  for (const key of ["Media", "Focus", "sent", "failed", "stable", "beta", "Installing an app",
    "Installing apps", "Sending {0}", "Connecting {0}"]) labels(key);
});

test("browser setup localizes the instructions and keeps the address, keys and path", () => {
  const folder = "/Users/Save/.config/Send {0}";
  for (const page of ["chrome://extensions", "edge://extensions", "brave://extensions"]) {
    for (const shortcut of ["Ctrl+L", "Cmd+Shift+G"]) {
      const step = browserStep(
        "Browser: open " + page + ", turn on Developer mode, choose Load unpacked and pick\n  " +
        folder + "\n  The folder is hidden. In the picker, press " + shortcut + " and paste its path.",
        "Browser",
      );
      assert.deepEqual(step.paths, [folder]);
      for (const text of labels(step.instruction)) assert.ok(text.includes(page), text);
      for (const text of labels(step.notes[0])) assert.ok(text.includes(shortcut), text);
    }
  }
});
