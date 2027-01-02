import { readFileSync, readdirSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { validatedSetup } from "./app-page-setup.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const MAX_VERSION_BYTES = 64;
const MAX_U64 = (1n << 64n) - 1n;
const APP_FIELDS = new Set([
  "id",
  "display_name",
  "short_label",
  "summary",
  "page_description",
  "version",
  "release_notes",
  "minimum_cobalt_version",
  "glyph",
  "capabilities",
  "opens_links",
  "setup",
  "companion"
]);
// The first Cobalt whose kobo command reads a companion block. An app that
// takes files from a computer is not offered before the command that sends
// them exists, because its own screen tells the owner to run it.
const COMPANION_SINCE = "0.3.101";
// The most an app's folder on the reader may hold, in kilobytes.
const MAX_RECEIVED_KB = 256 * 1024;
const MAX_RECEIVED_TYPES = 32;

function object(value, label) {
  if (!value || typeof value !== "object" || Array.isArray(value)) {
    throw new Error(`${label} must be an object`);
  }
  return value;
}

function versionParts(value, label) {
  if (
    typeof value !== "string" ||
    value.length > MAX_VERSION_BYTES ||
    !/^\d+\.\d+\.\d+$/.test(value)
  ) {
    throw new Error(`${label} must be a numeric MAJOR.MINOR.PATCH version`);
  }
  return value.split(".").map(part => {
    const number = BigInt(part);
    if (number > MAX_U64) {
      throw new Error(`${label} components must fit in an unsigned 64-bit integer`);
    }
    return number;
  });
}

function laterVersion(left, right) {
  const a = versionParts(left, "derived minimum");
  const b = versionParts(right, "capability minimum");
  for (let index = 0; index < a.length; index += 1) {
    if (a[index] !== b[index]) return a[index] > b[index] ? left : right;
  }
  return left;
}

export function currentProtocolVersion(source = readFileSync(
  join(root, "crates/kobo-protocol/src/lib.rs"),
  "utf8"
)) {
  const match = /pub const VERSION: u8 = (\d+);/.exec(source);
  if (!match) throw new Error("could not read kobo-protocol VERSION");
  return Number(match[1]);
}

export function compatibilityPolicy(path = join(root, "tools/protocol-minimums.json")) {
  const policy = object(JSON.parse(readFileSync(path, "utf8")), "compatibility policy");
  if (policy.format_version !== 1) {
    throw new Error("compatibility policy format_version must be 1");
  }
  object(policy.protocols, "compatibility protocol map");
  object(policy.capabilities, "compatibility capability map");
  return policy;
}

export function deriveMinimumCobalt(
  capabilities,
  protocol = currentProtocolVersion(),
  policy = compatibilityPolicy()
) {
  if (!Array.isArray(capabilities) || capabilities.some(value => typeof value !== "string")) {
    throw new Error("capabilities must be an array of strings");
  }
  let minimum = policy.protocols[String(protocol)];
  if (!minimum) {
    throw new Error(
      `protocol ${protocol} has no Cobalt minimum; add it to tools/protocol-minimums.json`
    );
  }
  for (const capability of capabilities) {
    const capabilityMinimum = policy.capabilities[capability];
    if (capabilityMinimum !== undefined) {
      minimum = laterVersion(minimum, capabilityMinimum);
    }
  }
  return minimum;
}

function exactFields(value, allowed, label) {
  for (const field of Object.keys(value)) {
    if (!allowed.includes(field)) throw new Error(`${label} has an unknown field '${field}'`);
  }
  for (const field of allowed) {
    if (value[field] === undefined) throw new Error(`${label} is missing '${field}'`);
  }
}

/// Checks what an app says it takes from `kobo send FILE --to APP`.
///
/// The block is for the kobo command, which is built with every manifest in
/// it. It is checked here and left out of what this file returns, so it never
/// reaches a signed package or a published catalog: a reader in use refuses a
/// catalog with a field it does not know.
export function validatedCompanion(app) {
  if (app.companion === undefined) return null;
  const label = `${app.id} companion`;
  exactFields(object(app.companion, label), ["receives"], label);
  const { receives } = app.companion;
  if (!Array.isArray(receives) || receives.length < 1 || receives.length > 8) {
    throw new Error(`${label} receives must list 1 to 8 kinds of file; leave the block out if there are none`);
  }
  const claimed = new Set();
  for (const [index, entry] of receives.entries()) {
    const at = `${label} receives[${index}]`;
    exactFields(object(entry, at), ["types", "one", "many", "max_kb", "keep"], at);
    if (
      !Array.isArray(entry.types) ||
      entry.types.length < 1 ||
      entry.types.length > MAX_RECEIVED_TYPES
    ) {
      throw new Error(`${at} types must list 1 to ${MAX_RECEIVED_TYPES} file extensions`);
    }
    for (const type of entry.types) {
      if (typeof type !== "string" || !/^[a-z0-9]{1,16}$/.test(type)) {
        throw new Error(
          `${at} type '${type}' must be a file extension of 1 to 16 lowercase letters and digits, without its dot`
        );
      }
      if (claimed.has(type)) throw new Error(`${at} type '${type}' is listed twice`);
      claimed.add(type);
    }
    for (const field of ["one", "many"]) {
      const words = entry[field];
      if (typeof words !== "string" || !/^[A-Za-z0-9][A-Za-z0-9 ,'()-]{0,47}$/.test(words)) {
        throw new Error(`${at} ${field} must be 1 to 48 plain characters, such as "game file"`);
      }
    }
    if (!Number.isInteger(entry.max_kb) || entry.max_kb < 1 || entry.max_kb > MAX_RECEIVED_KB) {
      throw new Error(`${at} max_kb must be a whole number from 1 to ${MAX_RECEIVED_KB}`);
    }
    if (entry.keep !== "many" && entry.keep !== "one") {
      throw new Error(`${at} keep must be "many" or "one"`);
    }
  }
  return app.companion;
}

// The web addresses an app opens when somebody taps a link to one. The runtime
// carries these in its own build, and crates/kobo-catalog reads and tests the
// patterns themselves, so this only catches a declaration that is the wrong
// shape before anything is built. It is left out of the registry on purpose:
// readers already out there refuse a whole catalog over a field they do not
// know.
function validatedLinks(app) {
  if (app.opens_links === undefined) return;
  const { since, links, ...rest } = object(app.opens_links, `${app.id} opens_links`);
  if (Object.keys(rest).length > 0) {
    throw new Error(`${app.id} opens_links has an unknown field '${Object.keys(rest)[0]}'`);
  }
  versionParts(since, `${app.id} opens_links since`);
  if (laterVersion(since, app.version) !== app.version) {
    throw new Error(`${app.id} opens_links since ${since} is later than version ${app.version}`);
  }
  if (!app.capabilities.includes("network")) {
    throw new Error(`${app.id} opens_links needs the network capability`);
  }
  const words = value =>
    Array.isArray(value) && value.length > 0 && value.every(entry => typeof entry === "string");
  if (
    !Array.isArray(links) ||
    links.length === 0 ||
    !links.every(
      link =>
        link &&
        words(link.hosts) &&
        words(link.paths) &&
        Object.keys(link).every(field => field === "hosts" || field === "paths")
    )
  ) {
    throw new Error(`${app.id} opens_links needs links, each with hosts and paths`);
  }
}

export function normalizeContribution(value, directoryName) {
  const app = object(value, `app manifest ${directoryName}`);
  for (const field of Object.keys(app)) {
    if (!APP_FIELDS.has(field)) {
      throw new Error(
        `unknown field '${field}' in ${directoryName}/cobalt-app.json; package is derived`
      );
    }
  }
  const required = [
    "id",
    "display_name",
    "short_label",
    "summary",
    "version",
    "glyph",
    "capabilities"
  ];
  for (const field of required) {
    if (app[field] === undefined) {
      throw new Error(`${directoryName}/cobalt-app.json is missing '${field}'`);
    }
  }
  if (app.id !== directoryName) {
    throw new Error(
      `${directoryName}/cobalt-app.json id '${app.id}' must match its directory name`
    );
  }
  if (!/^[a-z0-9][a-z0-9-]*$/.test(app.id)) {
    throw new Error(`${app.id}: id must contain only lowercase letters, digits, and hyphens`);
  }
  versionParts(app.version, `${app.id} version`);
  if (
    app.release_notes !== undefined &&
    (typeof app.release_notes !== "string" ||
      app.release_notes.trim().length < 12 ||
      app.release_notes.length > 240)
  ) {
    throw new Error(`${app.id} release_notes must be 12 to 240 meaningful characters`);
  }
  validatedSetup(app);
  validatedLinks(app);
  const companion = validatedCompanion(app);
  const capabilityMinimum = deriveMinimumCobalt(app.capabilities);
  const derivedMinimum = companion
    ? laterVersion(capabilityMinimum, COMPANION_SINCE)
    : capabilityMinimum;
  const minimum_cobalt_version =
    app.minimum_cobalt_version === undefined
      ? derivedMinimum
      : laterVersion(derivedMinimum, app.minimum_cobalt_version);
  return {
    package: `kobo-${app.id}`,
    id: app.id,
    display_name: app.display_name,
    short_label: app.short_label,
    summary: app.summary,
    ...(app.page_description === undefined
      ? {}
      : { page_description: app.page_description }),
    version: app.version,
    ...(app.release_notes === undefined ? {} : { release_notes: app.release_notes }),
    minimum_cobalt_version,
    glyph: app.glyph,
    capabilities: app.capabilities,
    ...(app.setup === undefined ? {} : { setup: app.setup })
    // The companion block is left out on purpose; see validatedCompanion.
  };
}

export function collectRegistry({
  basePath = join(root, "apps/catalog.json"),
  sourcePaths = [join(root, "apps"), join(root, "examples")]
} = {}) {
  const base = object(JSON.parse(readFileSync(basePath, "utf8")), "base app registry");
  if (base.format_version !== 1 || !Array.isArray(base.apps)) {
    throw new Error("base app registry must contain format_version 1 and an apps array");
  }
  const apps = [...base.apps];
  for (const sourcePath of sourcePaths) {
    for (const entry of readdirSync(sourcePath, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      const manifestPath = join(sourcePath, entry.name, "cobalt-app.json");
      let source;
      try {
        source = readFileSync(manifestPath, "utf8");
      } catch (error) {
        if (error.code === "ENOENT") continue;
        throw error;
      }
      const contribution = normalizeContribution(JSON.parse(source), entry.name);
      const existing = apps.find(
        app => app.id === contribution.id || app.package === contribution.package
      );
      if (existing) {
        if (JSON.stringify(existing) !== JSON.stringify(contribution)) {
          throw new Error(`duplicate app id '${contribution.id}'`);
        }
        continue;
      }
      apps.push(contribution);
    }
  }
  const ids = new Set();
  const packages = new Set();
  for (const app of apps) {
    if (ids.has(app.id)) throw new Error(`duplicate app id '${app.id}'`);
    if (packages.has(app.package)) throw new Error(`duplicate app package '${app.package}'`);
    ids.add(app.id);
    packages.add(app.package);
  }
  apps.sort((left, right) => left.id.localeCompare(right.id));
  return { format_version: 1, apps };
}
