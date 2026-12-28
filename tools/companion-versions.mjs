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
const introduced = new Map([["stash push", "0.3.83"], ["stash sync", "0.3.83"], ["mirror show", "0.3.90"], ["mirror on", "0.3.90"]]);

export function requiredHost(apps) {
  let required = null;
  const compare = (a, b) => a.localeCompare(b, "en", { numeric: true });
  for (const app of apps) {
    for (const { command } of app.setup?.steps ?? []) {
      const [program, verb, sub] = (command ?? "").trim().split(/\s+/);
      if (program !== "kobo" || shipped.has(verb)) continue;
      const name = [verb, sub].filter(Boolean).join(" ");
      if (shipped.has(name)) continue;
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
