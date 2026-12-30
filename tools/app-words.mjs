// The translations an app brings with it, in words.tsv beside its manifest.
//
//   node tools/app-words.mjs --check        checks every table in the repository
//   node tools/app-words.mjs --take <app>   writes one from Cobalt's own tables
//
// The first line names the languages, starting with en. Every other line is
// one message, in each of them. An app may bring only some languages: it is
// shown in English in the rest. A table with nothing but en is a fair start.
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const lines = name => readFileSync(join(root, "locales", name + ".tsv"), "utf8").trimEnd().split("\n");
export const languages = lines("interface").map(row => row.split("\t")[0]);

// The limit the SDK compiles against, in kobo-ui's language/carried.rs.
export const MOST_BYTES = 1024 * 1024;

const slots = text => [...text.matchAll(/\{#?(\d)\}/g)].map(match => match[1]).sort().join();

/// Everything wrong with a table, each as one line somebody can act on.
export function problems(table, known = languages) {
  const found = [];
  if (Buffer.byteLength(table) > MOST_BYTES) found.push("the table is over 1 MiB");
  if (table.includes("\r")) found.push("lines must end in a line feed alone");
  const [head, ...rows] = table.replace(/\n$/, "").split("\n");
  const tags = head.split("\t");
  if (tags[0] !== "en") found.push("the first line must name the languages, starting with en");
  for (const tag of tags) if (!known.includes(tag)) found.push(`Cobalt has no language ${JSON.stringify(tag)}`);
  if (new Set(tags).size !== tags.length) found.push("a language is named twice");
  const seen = new Set();
  rows.forEach((row, index) => {
    const at = `line ${index + 2}`;
    const cells = row.split("\t");
    const [source] = cells;
    if (cells.length !== tags.length) {
      found.push(`${at} has ${cells.length} columns, not ${tags.length}`);
      return;
    }
    if (seen.has(source)) found.push(`${at} repeats ${JSON.stringify(source)}`);
    seen.add(source);
    const wanted = slots(source);
    if (wanted && wanted !== [...wanted.split(",").keys()].join()) {
      found.push(`${at} must number its values from {0} without a gap`);
    }
    if (/\}\{/.test(source)) found.push(`${at} has two values with nothing between them`);
    cells.forEach((cell, column) => {
      if (!cell || cell !== cell.trim()) found.push(`${at} is empty or padded in ${tags[column]}`);
      else if (slots(cell) !== wanted) found.push(`${at} has other values in ${tags[column]}`);
    });
  });
  return found;
}

/// Every app folder with a manifest.
export function appFolders() {
  return ["apps", "examples"].flatMap(group => readdirSync(join(root, group), { withFileTypes: true })
    .filter(entry => entry.isDirectory() && existsSync(join(root, group, entry.name, "cobalt-app.json")))
    .map(entry => join(group, entry.name)));
}

export function checkApp(folder) {
  const path = join(root, folder, "words.tsv");
  if (!existsSync(path)) return [];
  const found = problems(readFileSync(path, "utf8"));
  // A table nobody carries is a table no reader ever sees.
  if (!readFileSync(join(root, folder, "src/main.rs"), "utf8").includes('words!("../words.tsv")')) {
    found.push('main.rs does not carry it: kobo_sdk::language::carry(kobo_sdk::words!("../words.tsv"))');
  }
  return found.map(problem => `${folder}/words.tsv: ${problem}`);
}

// Counters whose value is always a number. Cobalt's own table lists them in
// code; an app says so in the message, with {#0}.
function counted(source) {
  const code = readFileSync(join(root, "crates/kobod/src/language/catalog.rs"), "utf8");
  return code.includes(`| ${JSON.stringify(source)}\n`) || source === "{0} squares" || source === "{0} of {1}"
    ? source.replace(/\{(\d)\}/g, "{#$1}")
    : source;
}

/// The rows of Cobalt's tables that were written for one app.
export function taken(app) {
  const scopes = new Map(lines("reader-context").map(row => row.split("\t")));
  const rows = new Map();
  for (const row of lines("reader")) {
    const [source] = row.split("\t");
    if ((scopes.get(source) ?? "").split(",").includes(app)) rows.set(source, row);
  }
  for (const row of lines("reader-overrides")) {
    const [owner, ...cells] = row.split("\t");
    if (owner === app) rows.set(cells[0], cells.join("\t"));
  }
  return [...rows.values()].map(row => {
    const [source, ...words] = row.split("\t");
    return [counted(source), ...words].join("\t");
  });
}

function take(app) {
  const folder = appFolders().find(folder => folder.endsWith("/" + app));
  if (!folder) throw new Error(`no app is called ${app}`);
  const path = join(root, folder, "words.tsv");
  if (existsSync(path)) throw new Error(`${folder}/words.tsv is already there`);
  const help = join(root, folder, "src/help.tsv");
  // The app's rules may be in both. What Cobalt already shows is kept.
  const rules = existsSync(help) ? readFileSync(help, "utf8").trimEnd().split("\n") : [];
  const rows = new Map([...rules, ...taken(app)].map(row => [row.split("\t")[0], row]));
  const sorted = [...rows.values()].sort();
  writeFileSync(path, [languages.join("\t"), ...sorted].join("\n") + "\n");
  console.log(`${folder}/words.tsv: ${sorted.length} messages`);
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [verb, app] = process.argv.slice(2);
  if (verb === "--take" && app) take(app);
  else if (verb === "--check") {
    const found = appFolders().flatMap(checkApp);
    for (const problem of found) console.error(problem);
    process.exitCode = found.length ? 1 : 0;
  } else {
    console.error("usage: node tools/app-words.mjs --check | --take <app>");
    process.exitCode = 2;
  }
}
