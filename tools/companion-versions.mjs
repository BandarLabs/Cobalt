import { collectRegistry } from "./app-registry.mjs";
import { fileURLToPath } from "node:url";
import { resolve } from "node:path";

// Commands already shipped before the Store started checking host releases.
// Only the verb matters for commands that take a positional argument first.
const shipped = new Set([
  "setup", "pair", "send", "export", "birds listen", "trust set", "deck init",
  "sidekick init", "sidekick run", "sidekick setup", "fieldbook new", "fieldbook push",
  "fieldbook export", "frame push", "secret set", "musicstand push", "needles push",
  "nonograms push", "panels push", "stream init", "stream terminal", "parser push",
  "sync setup", "sync run", "vault push", "feeds check", "feeds push",
  "connect calibre-web", "connect homepanel", "connect kitchencard", "connect linkwarden",
  "connect post", "connect readeck", "connect readlater", "connect rss-miniflux",
  "connect zotero-reader"
]);

// Add new setup commands with the first platform release that carries them.
const introduced = new Map([
  ["stash push", "0.3.83"],
  ["stash sync", "0.3.83"],
  // Sending to an app through the companion block in its manifest.
  ["send --to", "0.3.102"],
  ["queue folder", "0.3.102"],
  ["mirror show", "0.3.90"],
  ["mirror on", "0.3.90"]
]);

// The apps kobo send has always known. A send to any other app is read from
// that app's manifest, which older commands refuse as an app they do not know.
// Music Stand is not here: scores go by musicstand push, and the songs it is
// sent this way are declared in its manifest like any other app's.
const longStanding = new Set([
  "frame", "feeds", "panels", "parser", "flashcards", "fanshelf", "needles",
  "vault", "books"
]);

// The name a command's first release is recorded under.
function recorded(words) {
  const [, verb, sub] = words;
  if (verb === "send") {
    const at = words.findIndex(word => word === "--to" || word === "--app");
    if (at > 0 && !longStanding.has(words[at + 1])) return "send --to";
  }
  return [verb, sub].filter(Boolean).join(" ");
}

export function requiredHost(apps) {
  let required = null;
  const compare = (a, b) => a.localeCompare(b, "en", { numeric: true });
  for (const app of apps) {
    for (const { command } of app.setup?.steps ?? []) {
      const words = (command ?? "").trim().split(/\s+/);
      const [program, verb] = words;
      if (program !== "kobo") continue;
      const name = recorded(words);
      if (!introduced.has(name) && (shipped.has(verb) || shipped.has(name))) continue;
      const version = introduced.get(name);
      if (!version) throw new Error(app.id + ": record the first release of kobo " + name + " in tools/companion-versions.mjs");
      if (compare(app.minimum_cobalt_version, version) < 0) {
        throw new Error(app.id + ": kobo " + name + " needs Cobalt " + version);
      }
      if (!required || compare(version, required) > 0) required = version;
    }
  }
  return required;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  console.log(requiredHost(collectRegistry().apps) ?? "");
}
