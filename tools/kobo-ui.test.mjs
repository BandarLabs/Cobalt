import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import {
  PLACES,
  absence,
  appTargets,
  targetKey,
  afterFailure,
  afterwards,
  age,
  appFacts,
  appStanding,
  browserStep,
  browserState,
  chosenReader,
  elapsed,
  failure,
  fileSize,
  galleryStep,
  installingNeeds,
  keptWaiting,
  skippedSend,
  lastReached,
  localZone,
  zoneLabel,
  linked,
  pictureDue,
  placeFor,
  planStep,
  readerStanding,
  reflow,
  routeFor,
  runningJob,
  sentence,
  storeApps,
  storeShelves,
  tileStanding,
  uploadRefusal,
  waitingFacts,
  waitingFor,
  webAddress,
  whyFailed,
} from "../crates/kobo-cli/src/ui/page/logic.mjs";

const page = join(dirname(fileURLToPath(import.meta.url)), "../crates/kobo-cli/src/ui/page");
const markup = readFileSync(join(page, "index.html"), "utf8");
const script = readFileSync(join(page, "app.js"), "utf8");
const style = readFileSync(join(page, "app.css"), "utf8");

// What `kobo setup` prints when it has finished, as the terminal wraps it.
const SETUP_SAID = `found Kobo Clara BW (N365, profile clara-bw-391, device code 391) at /Volumes/KOBOeReader · firmware 4.45.23697

Ready to install Cobalt:
  Model: Kobo Clara BW (device code 391, profile clara-bw-391)
  Firmware: 4.45.23697
  Mount: /Volumes/KOBOeReader
  Release: Cobalt 0.3.37 (stable)

Set up /Volumes/KOBOeReader:
  · 212 files installed into .adds/cobalt
  · the firmware's SSH server is enabled, and starts at the next
    restart
  · volume ejected

Next, on the reader:

  1. After the host has safely ejected it, disconnect the USB cable.
  2. It restarts by itself: ejecting leaves the archive where the firmware
     looks, so it shows its Updating screen, takes it, and reboots. The SSH
     server starts with that boot.
  3. Join it to Wi-Fi if it is not already.

Cobalt itself is started from the Cobalt entry in the reader's own menu, or
from .adds/cobalt-launch.sh. Starting it stops the reader and takes the
screen; a restart always returns to the stock reader.

Waiting up to 5 minutes for the reader to come back on 192.168.1.0/24. Ctrl-C to stop.
.....
The reader is back on Wi-Fi at 192.168.1.20.
`;

test("what a command printed is put back into sentences and keeps its lists", () => {
  const blocks = reflow(SETUP_SAID);
  assert.deepEqual(blocks.slice(0, 6), [
    { kind: "para", text: "found Kobo Clara BW (N365, profile clara-bw-391, device code 391) at /Volumes/KOBOeReader · firmware 4.45.23697" },
    { kind: "heading", text: "Ready to install Cobalt" },
    { kind: "fact", name: "Model", value: "Kobo Clara BW (device code 391, profile clara-bw-391)" },
    { kind: "fact", name: "Firmware", value: "4.45.23697" },
    { kind: "fact", name: "Mount", value: "/Volumes/KOBOeReader" },
    { kind: "fact", name: "Release", value: "Cobalt 0.3.37 (stable)" },
  ]);
  assert.deepEqual(blocks.slice(6, 10), [
    { kind: "heading", text: "Set up /Volumes/KOBOeReader" },
    { kind: "item", text: "212 files installed into .adds/cobalt" },
    { kind: "item", text: "the firmware's SSH server is enabled, and starts at the next restart" },
    { kind: "item", text: "volume ejected" },
  ]);
  assert.deepEqual(blocks.slice(10, 14), [
    { kind: "heading", text: "Next, on the reader" },
    { kind: "step", number: 1, text: "After the host has safely ejected it, disconnect the USB cable." },
    {
      kind: "step",
      number: 2,
      text: "It restarts by itself: ejecting leaves the archive where the firmware looks, so it shows its Updating screen, takes it, and reboots. The SSH server starts with that boot.",
    },
    { kind: "step", number: 3, text: "Join it to Wi-Fi if it is not already." },
  ]);
  assert.equal(
    blocks[14].text,
    "Cobalt itself is started from the Cobalt entry in the reader's own menu, or from .adds/cobalt-launch.sh. Starting it stops the reader and takes the screen; a restart always returns to the stock reader."
  );
});

test("the terminal's row of waiting dots is left out and the lines around it are kept apart", () => {
  const blocks = reflow(SETUP_SAID);
  assert.ok(!blocks.some(block => /^\.+$/.test(block.text ?? "")));
  assert.deepEqual(blocks.slice(-2), [
    { kind: "para", text: "Waiting up to 5 minutes for the reader to come back on 192.168.1.0/24. Ctrl-C to stop." },
    { kind: "para", text: "The reader is back on Wi-Fi at 192.168.1.20." },
  ]);
  assert.deepEqual(reflow("...\n"), []);
});

test("what setup said is divided where it turns to what the owner does next", () => {
  const { report, next } = afterwards(reflow(SETUP_SAID));
  assert.equal(report.length, 10);
  assert.equal(report[report.length - 1].text, "volume ejected");
  assert.deepEqual(next[0], { kind: "heading", text: "Next, on the reader" });
  assert.equal(next[1].kind, "step");
  assert.equal(next[next.length - 1].text, "The reader is back on Wi-Fi at 192.168.1.20.");
  // Nothing is lost or moved: the two parts are the whole, in order.
  assert.deepEqual([...report, ...next], reflow(SETUP_SAID));
  // A command with no such turn is all one part, shown as it came.
  const sent = reflow("preparing Winter.cbz for Panels\nSent Winter.cbz to Panels.\n");
  assert.deepEqual(afterwards(sent), { report: [], next: sent });
});

test("a command named on a line of its own after a colon is kept as a command", () => {
  assert.deepEqual(
    reflow("It could not be saved on this computer. Save it with:\n  kobo pair\nThen try again.\n"),
    [
      { kind: "para", text: "It could not be saved on this computer. Save it with:" },
      { kind: "code", text: "kobo pair" },
      { kind: "para", text: "Then try again." },
    ]
  );
});

test("a failed job is explained in the server's words when it has some, and the command's when it has not", () => {
  const said = "preparing Winter.cbz for Panels\nkobo: \"kobo\" is not answering. Wake it (press power), check Wi-Fi in Cobalt Settings, and run this again.\n";
  const told = "The reader did not answer. Wake it with its power button and check that it is on the same Wi-Fi as this computer.";
  assert.equal(whyFailed({ text: said, reason: told }), told);
  // A server that says nothing, or only spaces, leaves the command's sentence.
  for (const reason of [undefined, null, "", "  "]) {
    assert.equal(whyFailed({ text: "kobo: that page is a list of links, not an article\n", reason }), "That page is a list of links, not an article.");
  }
  assert.equal(whyFailed({ text: "it stopped\n" }), "");
  assert.equal(whyFailed(undefined), "");
});

test("the reason a command failed is its last error line, without the command's name", () => {
  const said = "preparing Winter.cbz for Panels\nkobo: No reader is saved yet.\n  Run kobo setup with the reader plugged in.\n";
  assert.equal(failure(said), "No reader is saved yet. Run kobo setup with the reader plugged in.");
  assert.equal(failure("first\nkobo: one\nmore\nkobo: two\n"), "two");
  assert.equal(failure("Sent Winter.cbz to Panels.\n"), "");
  // Only at the start of a line is it the command speaking.
  assert.equal(failure("  kobo: indented is part of something else\n"), "");
});

test("a line the terminal wrapped is joined and a line the command ended is not", () => {
  // The first break is where the next word would not fit in eighty columns.
  // The second comes after a short line, so nothing forced it.
  // These are setup's own closing lines, as it wraps them.
  const said =
    "exact Cobalt NickelMenu entry. It moves owner folders to\n" +
    ".adds/cobalt.recovery.N first and leaves .adds/cobalt.unusable[.N] quarantines\n" +
    "for inspection, so recoverable data is never silently deleted.\n" +
    "sample: Welcome from Cobalt.txt is in the library\n";
  assert.deepEqual(reflow(said), [
    { kind: "para", text: "exact Cobalt NickelMenu entry. It moves owner folders to .adds/cobalt.recovery.N first and leaves .adds/cobalt.unusable[.N] quarantines for inspection, so recoverable data is never silently deleted." },
    { kind: "para", text: "sample: Welcome from Cobalt.txt is in the library" },
  ]);
  assert.deepEqual(reflow("The reader is back on Wi-Fi at 192.168.1.20.\nSaved as kobo.\r\n\nthree\n"), [
    { kind: "para", text: "The reader is back on Wi-Fi at 192.168.1.20." },
    { kind: "para", text: "Saved as kobo." },
    { kind: "para", text: "three" },
  ]);
  assert.deepEqual(reflow(""), []);
  // A long sentence that happens to end in a colon is not a heading.
  const long = `${"word ".repeat(14)}ends here:`;
  assert.equal(reflow(long)[0].kind, "para");
  // Nor is a "Name: value" line with no heading above it a fact.
  assert.equal(reflow("  Model: Clara\n")[0].kind, "para");
});

test("a sentence that introduces paths is a sentence, and each path keeps its own line", () => {
  assert.deepEqual(
    reflow("Owner data was preserved for manual backup or deletion in:\n  .adds/cobalt.recovery.1\n  .adds/cobalt.recovery.2\n\nA key this tool staged is taken back.\n"),
    [
      { kind: "para", text: "Owner data was preserved for manual backup or deletion in:" },
      { kind: "code", text: ".adds/cobalt.recovery.1" },
      { kind: "code", text: ".adds/cobalt.recovery.2" },
      { kind: "para", text: "A key this tool staged is taken back." },
    ]
  );
});

test("a line of the plan loses its would and nothing else", () => {
  assert.equal(planStep("would install Cobalt into /Volumes/KOBOeReader/.adds/cobalt"), "Install Cobalt into /Volumes/KOBOeReader/.adds/cobalt");
  assert.equal(planStep("nothing outside the book partition"), "Nothing outside the book partition");
  assert.equal(planStep("would eject, then wait; it would not guess"), "Eject, then wait; it would not guess");
  assert.equal(planStep(""), "");
});

test("a web address inside a sentence becomes a link and the sentence keeps its full stop", () => {
  assert.deepEqual(linked("Install it from https://bandarlabs.github.io/Cobalt/ and open this window again."), [
    { text: "Install it from " },
    { href: "https://bandarlabs.github.io/Cobalt/", text: "bandarlabs.github.io/Cobalt" },
    { text: " and open this window again." },
  ]);
  assert.deepEqual(linked("The browser installer does the same job: https://bandarlabs.github.io/Cobalt/install/."), [
    { text: "The browser installer does the same job: " },
    { href: "https://bandarlabs.github.io/Cobalt/install/", text: "bandarlabs.github.io/Cobalt/install" },
    { text: "." },
  ]);
  assert.deepEqual(linked("No address here."), [{ text: "No address here." }]);
  // The scheme named in a sentence is not an address.
  const advice = "Enter a web address that starts with http:// or https://.";
  assert.deepEqual(linked(advice), [{ text: advice }]);
  // Nothing but https is ever made into something to click.
  assert.deepEqual(linked("see http://example.org or javascript:alert(1)"), [{ text: "see http://example.org or javascript:alert(1)" }]);
  assert.deepEqual(linked(""), []);
});

test("a reason written to follow a colon is given a capital and a full stop", () => {
  assert.equal(
    sentence("firmware 5.2 cannot start Cobalt: NickelMenu does not hook it"),
    "Firmware 5.2 cannot start Cobalt: NickelMenu does not hook it."
  );
  assert.equal(sentence("Already a sentence."), "Already a sentence.");
  assert.equal(sentence("  "), "");
  assert.equal(sentence(null), "");
});

const clara = { volume: "/Volumes/KOBOeReader", model: "Kobo Clara BW", supported: true, standing: "absent", cobalt: null };
const libra = { volume: "/Volumes/KOBOeReader 1", model: "Kobo Libra 2", supported: true, standing: "absent", cobalt: null };

test("one reader needs no choosing and two are never chosen between for the owner", () => {
  assert.deepEqual(chosenReader([], null), { kind: "none" });
  assert.deepEqual(chosenReader(undefined, null), { kind: "none" });
  assert.deepEqual(chosenReader([clara], null), { kind: "one", reader: clara });
  assert.deepEqual(chosenReader([clara, libra], null), { kind: "several", readers: [clara, libra] });
  assert.deepEqual(chosenReader([clara, libra], libra.volume), { kind: "one", reader: libra, among: [clara, libra] });
  // The chosen one was unplugged: back to asking, not on to the other.
  assert.deepEqual(chosenReader([clara, libra], "/Volumes/Gone"), { kind: "several", readers: [clara, libra] });
  // A choice made among two is not held against the one that is left.
  assert.deepEqual(chosenReader([clara], libra.volume), { kind: "one", reader: clara });
});

test("no reader showing is told apart: nothing plugged in, Connect not tapped, or kept from us", () => {
  assert.deepEqual(absence({ readers: [], attached: 0, blocked: [] }), { kind: "none" });
  assert.deepEqual(absence({ readers: [], attached: null, blocked: [] }), { kind: "none" });
  assert.deepEqual(absence({ readers: [] }), { kind: "none" });
  assert.deepEqual(absence(null), { kind: "none" });
  assert.deepEqual(absence({ readers: [], attached: 1, blocked: [] }), { kind: "unconnected" });
  assert.deepEqual(absence({ readers: [], attached: 1, blocked: ["/Volumes/KOBOeReader"] }), { kind: "blocked", volume: "/Volumes/KOBOeReader" });
  // A reader that is mounted is a reader, whatever else is on the bus.
  assert.deepEqual(absence({ readers: [clara], attached: 2, blocked: [] }), { kind: "present" });
});

test("after a job fails the owner is told what the reader has, or that it cannot be read", () => {
  const job = { volume: clara.volume, running: false, ok: false };
  assert.match(afterFailure(job, { readers: [] }), /no longer connected/);
  assert.equal(afterFailure(job, { readers: [clara] }), "The reader is still connected and has no Cobalt on it.");
  assert.equal(
    afterFailure(job, { readers: [{ ...clara, cobalt: { cobalt_version: "0.3.30", channel: "stable" } }] }),
    "The reader is still connected and has Cobalt 0.3.30 on it."
  );
  assert.match(afterFailure(job, { readers: [{ ...clara, cobalt_problem: "does not say which release it is" }] }), /damaged/);
  // A job that was not about a reader says nothing about one.
  assert.equal(afterFailure({ volume: null }, { readers: [clara] }), "");
});

test("a wait is counted in seconds and then in minutes", () => {
  assert.equal(elapsed(0), "0 s");
  assert.equal(elapsed(59_900), "59 s");
  assert.equal(elapsed(60_000), "1 min");
  assert.equal(elapsed(200_000), "3 min 20 s");
  assert.equal(elapsed(-5), "0 s");
});

const computer = { release: "0.3.37", release_problem: null };
const without = { release: null, release_problem: "This copy of the kobo command has nothing to put on a reader." };
const withCobalt = (version, standing, more = {}) => ({
  ...clara,
  standing,
  cobalt: { cobalt_version: version, channel: "stable" },
  ...more,
});

test("a reader without Cobalt is offered an install only when there is one to give it", () => {
  assert.deepEqual(readerStanding(clara, computer), { reason: "", primary: "install", repair: false, removable: false });
  assert.deepEqual(readerStanding(clara, without), { reason: without.release_problem, primary: null, repair: false, removable: false });
});

test("a reader Cobalt cannot start on is told why and offered nothing", () => {
  const refused = readerStanding(
    { ...clara, supported: false, refusal: "firmware 5.2.190625 cannot start Cobalt: NickelMenu does not hook the 5.x firmware" },
    computer
  );
  assert.equal(
    refused.reason,
    "Cobalt cannot be installed on this reader. Firmware 5.2.190625 cannot start Cobalt: NickelMenu does not hook the 5.x firmware."
  );
  assert.equal(refused.primary, null);
  assert.equal(refused.repair, false);
  assert.equal(refused.removable, false);
});

test("a reader with Cobalt is offered an update only when this computer's release is newer", () => {
  assert.deepEqual(readerStanding(withCobalt("0.3.30", "behind"), computer), { reason: "", primary: "update", repair: false, removable: true });
  // In order, nothing is said: the table already shows both releases.
  assert.deepEqual(readerStanding(withCobalt("0.3.37", "current"), computer), { reason: "", primary: null, repair: true, removable: true });

  const ahead = readerStanding(withCobalt("0.4.0", "ahead"), computer);
  assert.equal(ahead.primary, null);
  assert.equal(ahead.repair, false);
  assert.match(ahead.reason, /newer than the 0\.3\.37 on this computer/);
  assert.match(ahead.reason, /kobo update/);

  for (const standing of ["behind", "current", "ahead"]) {
    const missing = readerStanding(withCobalt("0.3.30", standing), without);
    assert.equal(missing.primary, null);
    assert.equal(missing.repair, false);
    assert.equal(missing.reason, without.release_problem);
  }
  const unknown = readerStanding(withCobalt("0.3.30", "unknown"), without);
  assert.equal(unknown.primary, null);
  assert.equal(unknown.reason, without.release_problem);
  assert.equal(unknown.removable, true);
});

test("Cobalt can always be taken off, even from a reader it can no longer be put on", () => {
  const stranded = readerStanding(withCobalt("0.3.30", "behind", { supported: false, refusal: "firmware 5.2 cannot start Cobalt" }), computer);
  assert.equal(stranded.primary, null);
  assert.equal(stranded.removable, true);
  assert.match(stranded.reason, /^Cobalt cannot be installed on this reader\. Firmware 5\.2/);
  const damaged = readerStanding({ ...clara, cobalt_problem: "The Cobalt on the reader does not say which release it is." }, computer);
  assert.equal(damaged.reason, "The Cobalt on the reader does not say which release it is.");
  assert.equal(damaged.primary, "install");
  assert.equal(damaged.removable, true);
});

const app = (id, title, more = {}) => ({
  id,
  title,
  summary: `The ${title} app.`,
  version: "1.0.0",
  installed_version: null,
  update_available: false,
  runs_on_this_reader: true,
  minimum_cobalt_version: "0.3.0",
  bytes: 1_900_412,
  fits: true,
  ...more,
});

const shown = (id, title, more = {}) => ({
  id,
  title,
  summary: `What ${title} is, from the store.`,
  description: `Everything ${title} says about itself.`,
  version: "1.0.0",
  release_notes: `What changed in ${title} 1.0.0.`,
  access: [],
  setup: [],
  shots: [{ name: `${id}.png`, caption: `${title} open`, width: 1072, height: 1448 }],
  ...more,
});

const store = {
  groups: [
    { id: "reading", title: "Reading and listening", apps: ["rss", "almanac"] },
    { id: "games", title: "Games", apps: ["backgammon"] },
  ],
  apps: {
    almanac: shown("almanac", "Almanac"),
    backgammon: shown("backgammon", "Backgammon", { summary: "A board game for two.", shots: [] }),
    rss: shown("rss", "Feeds"),
  },
};

test("with no reader the store is every app in its group, as the command was built with it", () => {
  const shelves = storeShelves(store, null, null, "");
  assert.equal(shelves.onReader, null);
  assert.deepEqual(shelves.updates, []);
  assert.deepEqual(shelves.groups.map(group => [group.title, group.apps.map(entry => entry.id)]), [
    ["Reading and listening", ["almanac", "rss"]],
    ["Games", ["backgammon"]],
  ]);
  assert.equal(shelves.found, 3);
  const almanac = shelves.groups[0].apps[0];
  assert.equal(almanac.description, "Everything Almanac says about itself.");
  assert.equal(almanac.shots[0].name, "almanac.png");
  assert.equal(almanac.on_reader, false);
  assert.equal(almanac.offered, false);
  assert.equal(almanac.bytes, null);
  assert.equal(tileStanding(almanac), "");
  // Nothing at all is still a store with nothing in it, not an error.
  assert.deepEqual(storeShelves(null, null, null, ""), { onReader: null, updates: [], groups: [], found: 0 });
});

test("a reader's apps come first and stay in their groups, with what the catalog says of each", () => {
  const installed = [app("rss", "Feeds", { installed_version: "1.0.0", summary: "The runtime's line." }), app("almanac", "Almanac", { installed_version: "1.0.0" })];
  const catalog = [
    app("almanac", "Almanac", { version: "1.2.0", installed_version: "1.0.0", update_available: true }),
    app("rss", "Feeds", { installed_version: "1.0.0", summary: "Follow feeds." }),
    app("backgammon", "Backgammon"),
    app("tide-table", "Tide Table"),
  ];
  const shelves = storeShelves(store, installed, catalog, "");
  assert.deepEqual(shelves.onReader.map(entry => entry.id), ["almanac", "rss"]);
  assert.deepEqual(shelves.updates, ["almanac"]);
  assert.deepEqual(shelves.groups.map(group => [group.id, group.apps.map(entry => entry.id)]), [
    ["reading", ["almanac", "rss"]],
    ["games", ["backgammon"]],
    // Published after this command was built: no group, no pictures, and
    // still there to install.
    ["other", ["tide-table"]],
  ]);
  assert.equal(shelves.found, 4);

  const [almanac, feeds] = shelves.onReader;
  assert.equal(almanac.version, "1.2.0");
  assert.equal(almanac.installed_version, "1.0.0");
  assert.equal(tileStanding(almanac), "Update to 1.2.0");
  // The note was written for the version the store was built with.
  assert.equal(almanac.release_notes, null);
  assert.equal(feeds.release_notes, "What changed in Feeds 1.0.0.");
  // The catalog's line is the app's own and the newest; the reader's own
  // line for a built-in copy is the last resort.
  assert.equal(feeds.summary, "Follow feeds.");
  assert.equal(tileStanding(feeds), "On this reader");
  const stray = shelves.groups[2].apps[0];
  assert.deepEqual([stray.title, stray.description, stray.shots, stray.access], ["Tide Table", "The Tide Table app.", [], null]);
});

test("with no catalog a reader's apps are listed and nothing is called an update", () => {
  const installed = [app("rss", "Feeds", { installed_version: "1.0.0", update_available: true }), app("sideloaded", "Sideloaded", { installed_version: "0.1.0" })];
  const shelves = storeShelves(store, installed, null, "");
  assert.deepEqual(shelves.onReader.map(entry => entry.id), ["rss", "sideloaded"]);
  assert.deepEqual(shelves.updates, []);
  assert.equal(shelves.onReader[0].update, false);
  // An app the reader has that neither the store nor the catalog knows is
  // on the reader's shelf and in no group.
  assert.ok(!shelves.groups.some(group => group.apps.some(entry => entry.id === "sideloaded")));
  assert.equal(shelves.found, 4);
  // A reader with nothing on it has an empty shelf, which is not the same
  // as no reader.
  assert.deepEqual(storeShelves(store, [], null, "").onReader, []);
});

test("an update or an app this reader cannot take says so and is not counted among the updates", () => {
  const installed = [app("almanac", "Almanac", { installed_version: "1.0.0" })];
  const catalog = [
    app("almanac", "Almanac", { version: "2.0.0", update_available: true, runs_on_this_reader: false, minimum_cobalt_version: "0.4.0" }),
    app("rss", "Feeds", { runs_on_this_reader: false, minimum_cobalt_version: "0.5.0" }),
    app("backgammon", "Backgammon", { fits: false, bytes: 9_500_000 }),
  ];
  const reader = { cobalt: { cobalt_version: "0.3.37" }, free_bytes: 400_000 };
  const apps = storeApps(store, installed, catalog);
  assert.deepEqual(storeShelves(store, installed, catalog, "").updates, []);

  assert.equal(tileStanding(apps.get("almanac")), "2.0.0 needs Cobalt 0.4.0");
  assert.deepEqual(appStanding(apps.get("almanac"), reader, true), {
    primary: null,
    removable: true,
    reason: "Version 2.0.0 needs Cobalt 0.4.0 or newer. This reader has 0.3.37.",
  });
  assert.equal(tileStanding(apps.get("rss")), "Needs Cobalt 0.5.0");
  assert.deepEqual(appStanding(apps.get("rss"), reader, true), {
    primary: null,
    removable: false,
    reason: "Needs Cobalt 0.5.0 or newer. This reader has 0.3.37.",
  });
  assert.equal(tileStanding(apps.get("backgammon")), "Needs 9.5 MB free");
  assert.equal(appStanding(apps.get("backgammon"), reader, true).reason, "Needs 9.5 MB. The reader has 400 KB free.");
  assert.equal(appStanding(apps.get("backgammon"), { cobalt: { cobalt_version: "0.3.37" } }, true).reason, "Needs 9.5 MB.");
});

test("an app's page offers the one thing that can be done with it, and nothing without a reader", () => {
  const reader = { cobalt: { cobalt_version: "0.3.37" }, free_bytes: 9_000_000_000 };
  const installed = [app("rss", "Feeds", { installed_version: "1.0.0" }), app("almanac", "Almanac", { installed_version: "1.0.0" })];
  const catalog = [app("rss", "Feeds", { installed_version: "1.0.0" }), app("almanac", "Almanac", { version: "1.2.0", update_available: true }), app("backgammon", "Backgammon")];
  const apps = storeApps(store, installed, catalog);
  assert.deepEqual(appStanding(apps.get("backgammon"), reader, true), { primary: "install", removable: false, reason: "" });
  assert.deepEqual(appStanding(apps.get("almanac"), reader, true), { primary: "update", removable: true, reason: "" });
  assert.deepEqual(appStanding(apps.get("rss"), reader, true), { primary: null, removable: true, reason: "" });

  // No reader: nothing to do, and the one line about that is the store's.
  for (const entry of storeApps(store, null, null).values()) {
    assert.deepEqual(appStanding(entry, null, false), { primary: null, removable: false, reason: "" });
  }
  // A reader whose catalog has not come gives no reason yet; one whose
  // catalog came without the app says so.
  const waiting = storeApps(store, installed, null).get("backgammon");
  assert.equal(appStanding(waiting, reader, false).reason, "");
  assert.equal(appStanding(waiting, reader, true).reason, "The catalog for this reader does not offer this app.");
});

test("the one line about why nothing can be installed says what to do about it", () => {
  const cobalt = { cobalt_version: "0.3.37" };
  assert.equal(installingNeeds({ kind: "none" }, null), "");
  assert.equal(installingNeeds({ kind: "none" }, {}), "Connect a reader to install apps.");
  assert.equal(installingNeeds({ kind: "several", readers: [] }, {}), "Choose one of the connected readers in Reader to install apps.");
  assert.equal(installingNeeds({ kind: "one", reader: { cobalt: null } }, {}), "Install Cobalt on this reader, in Reader, to install apps.");
  assert.equal(installingNeeds({ kind: "one", reader: { cobalt } }, {}), "");
});

test("an app's facts are only the ones that are known", () => {
  const installed = [app("rss", "Feeds", { installed_version: "0.9.0" })];
  const catalog = [app("rss", "Feeds", { version: "1.0.0", installed_version: "0.9.0", update_available: true })];
  assert.deepEqual(appFacts(storeApps(store, null, null).get("rss")), [["Version", "1.0.0"]]);
  assert.deepEqual(appFacts(storeApps(store, installed, catalog).get("rss")), [
    ["Version", "1.0.0"],
    ["On this reader", "0.9.0"],
    ["Size", "1.9 MB"],
    ["Needs", "Cobalt 0.3.0 or newer"],
  ]);
});

test("the search looks through names, ids and descriptions for every word typed", () => {
  const installed = [app("rss", "Feeds", { installed_version: "1.0.0" })];
  const found = query => {
    const shelves = storeShelves(store, installed, null, query);
    return [shelves.onReader.map(entry => entry.id), shelves.groups.flatMap(group => group.apps.map(entry => entry.id)), shelves.found];
  };
  assert.deepEqual(found("ALMANAC"), [[], ["almanac"], 1]);
  assert.deepEqual(found("rss"), [["rss"], ["rss"], 1]);
  assert.deepEqual(found("board two"), [[], ["backgammon"], 1]);
  assert.deepEqual(found("says about itself feeds"), [["rss"], ["rss"], 1]);
  assert.deepEqual(found("board feeds"), [[], [], 0]);
  assert.deepEqual(found("zzz"), [[], [], 0]);
  // A group with nothing left in it is not shown as an empty heading.
  assert.deepEqual(storeShelves(store, installed, null, "board").groups.map(group => group.id), ["games"]);
});

test("a picture is asked for once, and again after a failure only when the server has stopped resting", () => {
  assert.equal(pictureDue(undefined, 0), true);
  assert.equal(pictureDue({ state: "asked", at: 0 }, 99_000), false);
  assert.equal(pictureDue({ state: "here", at: 0 }, 99_000), false);
  assert.equal(pictureDue({ state: "failed", at: 1_000 }, 30_999), false);
  assert.equal(pictureDue({ state: "failed", at: 1_000 }, 31_000), true);
});

test("stepping through an app's pictures stops at the first and the last", () => {
  assert.equal(galleryStep(0, 1, 4), 1);
  assert.equal(galleryStep(3, 1, 4), 3);
  assert.equal(galleryStep(0, -1, 4), 0);
  assert.equal(galleryStep(2, 0, 4), 2);
  assert.equal(galleryStep(7, 0, 4), 3);
  assert.equal(galleryStep(0, 1, 0), 0);
});

test("an address under Apps names one app by its id and nothing that is not an id", () => {
  assert.deepEqual(routeFor("#apps"), { place: "apps", app: null });
  assert.deepEqual(routeFor("#apps/rss-miniflux"), { place: "apps", app: "rss-miniflux" });
  assert.deepEqual(routeFor("#apps/"), { place: "apps", app: null });
  assert.deepEqual(routeFor("#apps/../state"), { place: "apps", app: null });
  assert.deepEqual(routeFor("#apps/Feeds"), { place: "apps", app: null });
  assert.deepEqual(routeFor("#apps/<img>"), { place: "apps", app: null });
  assert.deepEqual(routeFor("#send/rss"), { place: "send", app: null });
  assert.deepEqual(routeFor("#nowhere/rss"), { place: "reader", app: null });
});

test("the page draws its pictures from its own server and at widths that keep them sharp", () => {
  // Every picture's address is built in one place, from a listed name.
  assert.ok(script.includes("const shotAddress = name => `/api/shot?name=${encodeURIComponent(name)}`;"));
  assert.equal([...script.matchAll(/\.src = /g)].length, 1);
  assert.ok(script.includes("picture.src = shotAddress(name);"));
  // The shelf uses compact previews, leaving the large pictures for details.
  assert.match(style, /\.shelf \{[^}]*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\)/);
  assert.match(style, /@media \(max-width: 1000px\) \{\s*\.shelf \{ grid-template-columns: minmax\(0, 1fr\)/);
  assert.match(style, /\.gallery figure \{[^}]*flex: 0 0 536px/);
  assert.match(style, /\.shot \{[^}]*aspect-ratio: 1072 \/ 1448/);
  // Nothing moves on its own in the store.
  assert.ok(!/setInterval\([^)]*(gallery|closer|shot)/i.test(script));
});

test("a browser's one step is split into what to do, what to pick and what to know", () => {
  assert.deepEqual(
    browserStep("Chrome: open chrome://extensions, turn on Developer mode, choose Load unpacked and pick\n  /Users/me/.config/kobo/clip/extension", "Chrome"),
    {
      instruction: "Open chrome://extensions, turn on Developer mode, choose Load unpacked and pick:",
      paths: ["/Users/me/.config/kobo/clip/extension"],
      notes: [],
    }
  );
  const firefox = browserStep(
    "Firefox: open about:debugging#/runtime/this-firefox, choose Load Temporary Add-on and pick\n  /home/me/.config/kobo/clip/extension/manifest.json\n  Firefox forgets it when it restarts, so load it again after a restart.",
    "Firefox"
  );
  assert.deepEqual(firefox.paths, ["/home/me/.config/kobo/clip/extension/manifest.json"]);
  assert.deepEqual(firefox.notes, ["Firefox forgets it when it restarts, so load it again after a restart."]);
  const safari = browserStep(
    "Safari: right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.\n  A full Safari extension needs a signed Mac app, which this is not.",
    "Safari"
  );
  assert.equal(safari.instruction, "Right-click a link and choose Services, then Send to Kobo. For the page you are on, select its address and do the same.");
  assert.deepEqual(safari.paths, []);
  assert.deepEqual(safari.notes, ["A full Safari extension needs a signed Mac app, which this is not."]);
  assert.deepEqual(browserStep("Edge: open edge://extensions and pick\n  C:\\Users\\me\\.config\\kobo\\clip\\extension", "Edge").paths, [
    "C:\\Users\\me\\.config\\kobo\\clip\\extension",
  ]);
  assert.deepEqual(browserStep("", "Chrome"), { instruction: "", paths: [], notes: [] });
});

test("a browser is set up once the extension has reached kobo, and a step short before", () => {
  const step = browserStep("Chrome: open chrome://extensions and pick\n  /Users/me/.config/kobo/clip/extension", "Chrome");
  assert.equal(browserState({ set_up: false }, step), "Not set up");
  assert.equal(browserState({ set_up: true }, step), "One step left");
  assert.equal(browserState({ set_up: true, contacted: false }, step), "One step left");
  assert.equal(browserState({ set_up: true, contacted: true }, step), "Set up");
  // Safari's step is how to use it, with nothing left to do.
  assert.equal(browserState({ set_up: true }, browserStep("Safari: right-click a link.", "Safari")), "Set up");
});

test("a size reads the way a person says it", () => {
  assert.equal(fileSize(0), "0 bytes");
  assert.equal(fileSize(999), "999 bytes");
  assert.equal(fileSize(1500), "1.5 KB");
  assert.equal(fileSize(48_300_000), "48.3 MB");
  assert.equal(fileSize(536_870_912), "537 MB");
  assert.equal(fileSize(3_200_000_000), "3.2 GB");
  assert.equal(fileSize(-1), "");
  assert.equal(fileSize("many"), "");
});

test("a file that cannot be sent is refused before any of it is, with the reason", () => {
  const limit = 536_870_912;
  assert.equal(uploadRefusal({ name: "Winter.cbz", size: 48_300_000 }, limit), "");
  assert.equal(uploadRefusal({ name: "Winter.cbz", size: limit }, limit), "");
  assert.equal(uploadRefusal(null, limit), "Choose a file to send.");
  assert.equal(uploadRefusal({ name: "empty.md", size: 0 }, limit), "empty.md is empty, so there is nothing to send.");
  assert.equal(
    uploadRefusal({ name: "Everything.cbz", size: limit + 1 }, limit),
    "Everything.cbz is 537 MB. The most this window sends is 537 MB; use kobo send in a terminal for larger files."
  );
});

test("only something that starts as a web address is sent as one", () => {
  assert.deepEqual(webAddress("  https://example.org/a?b=c  "), { address: "https://example.org/a?b=c", problem: "" });
  assert.deepEqual(webAddress("HTTP://example.org"), { address: "HTTP://example.org", problem: "" });
  assert.deepEqual(webAddress(""), { address: "", problem: "" });
  for (const typed of ["example.org", "file:///etc/passwd", "--out=x", "https://a b", "javascript:alert(1)", "https://"]) {
    const { address, problem } = webAddress(typed);
    assert.equal(address, "", typed);
    assert.match(problem, /starts with http:\/\/ or https:\/\//, typed);
  }
});

test("how long a thing has waited is said in the roughest words that are still true, as the kobo command says it", () => {
  const now = 1_000_000_000;
  const ago = seconds => age(1_000_000 - seconds, now);
  assert.equal(ago(20), "just now");
  assert.equal(ago(120), "2 minutes ago");
  assert.equal(ago(59 * 60), "59 minutes ago");
  assert.equal(ago(3600), "1 hour ago");
  assert.equal(ago(3 * 3600), "3 hours ago");
  assert.equal(ago(23 * 3600), "23 hours ago");
  assert.equal(ago(26 * 3600), "1 day ago");
  assert.equal(ago(3 * 86400), "3 days ago");
  // A clock that was set back, and a server that gave no time at all.
  assert.equal(age(1_000_050, now), "just now");
  assert.equal(age(undefined, now), "");
});

test("Send now skips forgotten readers and still offers unaddressed items", () => {
  assert.equal(waitingFor({ reader: null, reader_missing: true }, "study"), false);
  assert.equal(waitingFor({ reader: null }, "study"), true);
  assert.equal(waitingFor({ reader: "study" }, "study"), true);
  assert.equal(waitingFor({ reader: "kobo" }, "study"), false);
});

test("under a waiting thing are the facts that tell it from the next one, and only the ones that are known", () => {
  const now = 1_000_000_000;
  const article = { id: "a", title: "Tides", kind: "article", bytes: 412000, site: "example.org", since: 989200 };
  assert.equal(waitingFacts(article, 1, now), "Article · example.org · 3 hours ago");
  const book = { id: "b", title: "Middlemarch", file: "Middlemarch.epub", kind: "book", bytes: 1240000, reader: "study", since: 913600 };
  assert.equal(waitingFacts(book, 1, now), "EPUB · 1.2 MB · 1 day ago");
  // The reader is named only where there is more than one to tell apart.
  assert.equal(waitingFacts(book, 2, now), "EPUB · 1.2 MB · for “study” · 1 day ago");
  assert.equal(waitingFacts({ id: "c", title: "Notes", file: "Notes.md", kind: "book", bytes: 900 }, 1, now), "Document · 900 bytes");
  // A list from before things had kinds or sizes still reads, and so does
  // a kind this page has not heard of.
  assert.equal(waitingFacts({ title: "Tides", site: "example.org" }, 1, now), "Article · example.org");
  assert.equal(waitingFacts({ id: "d", title: "A recording", kind: "audiobook" }, 1, now), "Article");
});

test("when the reader was last reached names the reader only when there is more than one", () => {
  const now = 1_000_000_000;
  assert.equal(lastReached({ reader: "libra", at: 982000 }, 1, now), "Last queued delivery 5 hours ago");
  assert.equal(lastReached({ reader: "libra", at: 982000 }, 2, now), "Last queued delivery to “libra” 5 hours ago");
});

test("a send that ended with the thing kept says what waits and why, without the terminal's advice", () => {
  const goes = "It goes over when the reader is next on Wi-Fi, if background sending is on or Cobalt is open, and at once with kobo queue send.";
  const away = "Your Kobo did not answer. It may be asleep or away from Wi-Fi.";
  assert.equal(
    keptWaiting(`preparing Middlemarch.epub for Books\nWaiting for your Kobo: Middlemarch.epub (1.2 MB). ${away} ${goes}\n`),
    "The reader did not answer, so Middlemarch.epub (1.2 MB) is waiting for it.");
  assert.equal(
    keptWaiting(`Waiting for your Kobo: Mr. Fox and the U.S. Mail. ${away} ${goes}\n`),
    "The reader did not answer, so Mr. Fox and the U.S. Mail is waiting for it.");
  assert.equal(keptWaiting(`Waiting for your Kobo: Tides.epub (1 KB). ${goes}\n`), "Tides.epub (1 KB) is waiting for the reader.");
  assert.equal(
    keptWaiting(`Waiting for your Kobo: Tides. No reader is saved on this computer yet. Run kobo setup with the reader plugged in. ${goes}\n`),
    "No reader is saved on this computer yet, so Tides is waiting for one.");
  assert.equal(keptWaiting(`Tides.epub is already waiting for your Kobo. ${goes}\n`), "Tides.epub was already waiting for the reader.");
  // Anything that went is not a thing that waits.
  assert.equal(keptWaiting('Sent Tides.epub to Books on "kobo".\n'), null);
  assert.equal(keptWaiting("Landed on your Kobo: Tides (2 pictures, 412 KB).\n"), null);
  assert.equal(keptWaiting(""), null);
});

test("the send place can remove a waiting thing and turn background sending on, as kobo queue can", () => {
  assert.match(script, /"\/api\/send\/forget", \{ id: item\.id \}/);
  assert.match(script, /"\/api\/send\/background", \{ on \}/);
  assert.match(script, /startSend\("queue", "\/api\/send\/queue"/);
});

test("a reloaded page picks up the job still running in a place and nothing that has finished", () => {
  const jobs = [
    { id: 1, kind: "reader", title: "Installing Cobalt", running: false, ok: true },
    { id: 2, kind: "send", title: "Sending Winter.cbz", running: true, ok: null },
    { id: 3, kind: "reader", title: "Installing apps", running: true, ok: null },
  ];
  assert.equal(runningJob(jobs, "reader").id, 3);
  assert.equal(runningJob(jobs, "send").id, 2);
  assert.equal(runningJob(jobs.slice(0, 1), "reader"), null);
  assert.equal(runningJob(undefined, "reader"), null);
});

test("the page includes settings, tools and service controls, opens on Reader, and an unknown address is Reader too", () => {
  assert.deepEqual(PLACES, ["reader", "apps", "send", "settings", "tools", "browser", "service"]);
  assert.equal(placeFor(""), "reader");
  assert.equal(placeFor("#apps"), "apps");
  assert.equal(placeFor("#send"), "send");
  assert.equal(placeFor("#settings"), "settings");
  assert.equal(placeFor("#unknown"), "reader");
  assert.equal(placeFor(undefined), "reader");
  for (const place of PLACES) {
    assert.ok(markup.includes(`href="#${place}"`), `the page links to ${place}`);
    assert.ok(markup.includes(`id="place-${place}"`), `the page has a section for ${place}`);
  }
});

test("the page never writes text it was given into the document as markup", () => {
  // Everything shown comes from the reader, the catalog or a command's
  // output. All of it goes in as text nodes.
  for (const sink of ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "new Function"]) {
    assert.ok(!script.includes(sink), `app.js uses ${sink}`);
  }
});

test("every request the page makes is to its own server and carries the session token when it changes something", () => {
  // The three ways the page asks for anything, and what each is given: a
  // path under /api/ written where it is used, or one passed down from a
  // caller that wrote it the same way.
  const named = [...script.matchAll(/\b(?:ask|change|upload|startSend|startReader)\(\s*(?:"[a-z]+",\s*)?["'`]([^"'`]+)/g)].map(found => found[1]);
  assert.ok(named.length >= 12, `found ${named.length} requests`);
  for (const target of named) assert.ok(target.startsWith("/api/"), target);
  // Nothing else in the script reaches the network: every fetch and every
  // opened request is one of those three, or the goodbye.
  const reached = [...script.matchAll(/\bfetch\(\s*([^,)]+)/g)].map(found => found[1]);
  assert.deepEqual(reached.sort(), ['"/api/goodbye"', "path"]);
  // And every one of them gives up after a stated time instead of waiting.
  assert.match(script, /fetch\(path, \{ \.\.\.options, signal: AbortSignal\.timeout\(patience\) \}\)/);
  assert.deepEqual([...script.matchAll(/\.open\(([^)]*)\)/g)].map(found => found[1]), ['"POST", path']);
  for (const other of ["WebSocket", "EventSource", "sendBeacon", "importScripts", "import("]) {
    assert.ok(!script.includes(other), `app.js uses ${other}`);
  }
  // Both ways of changing something send the token, and so does the goodbye.
  assert.equal(script.match(/"X-Kobo-Token"/g).length, 3);
  assert.match(markup, /<meta name="kobo-token" content="\{\{request-token\}\}">/);
});

test("the page is styled for paper and for night, and for a narrow window", () => {
  assert.match(style, /prefers-color-scheme:\s*dark/);
  assert.match(style, /prefers-reduced-motion:\s*reduce/);
  assert.match(style, /:focus-visible/);
  const fonts = [...style.matchAll(/url\("([^"]+)"\)/g)].map(match => match[1]);
  assert.deepEqual(fonts.sort(), ["/atkinson-bold.woff", "/atkinson.woff", "/literata.woff"]);
  assert.equal(style.split("url(").length - 1, fonts.length);
  for (const banned of ["linear-gradient", "radial-gradient", "backdrop-filter", "box-shadow", "@import"]) {
    assert.ok(!style.includes(banned), `app.css uses ${banned}`);
  }
  assert.match(style, /-apple-system/);
  assert.match(style, /serif/);
});

test("app scopes intersect search and keep incompatible updates off the update list", () => {
  const installed = [{id: "one"}, {id: "two"}, {id: "three"}];
  const catalog = [
    {id: "one", update_available: true},
    {id: "two", update_available: true, runs_on_this_reader: false},
    {id: "three"}, {id: "four"},
  ];
  const shelved = (scope, query = "") => storeShelves(null, installed, catalog, query, scope);
  assert.equal(shelved("all").found, 4);
  assert.equal(shelved("installed").found, 3);
  assert.deepEqual(shelved("installed").groups, []);
  assert.deepEqual(shelved("updates").onReader.map(app => app.id), ["one"]);
  assert.equal(shelved("updates", "three").found, 0);
  assert.equal(storeShelves(null, null, null, "", "updates").onReader, null);
});

test("each app destination is selectable once, including USB and network readers with matching labels", () => {
  const readers = [{volume: "D:\\", cobalt: {}, saved_as: "Clara"}, {volume: "E:\\", cobalt: null}];
  const saved = [{name:"Clara", volume:"D:\\"}, {name:"Libra"}, {name:"New", volume:"E:\\"}];
  assert.deepEqual(appTargets({ readers, saved }).map(targetKey), ["usb:D:\\", "wifi:Libra"]);
  assert.deepEqual(appTargets(null), []);
  assert.equal(targetKey(null), "");
});

test("city matching respects aliases, fractional offsets and unavailable time zones", () => {
  const zone = { id: "Asia/Kolkata", city: "Kolkata", offset_minutes: 330 };
  assert.equal(localZone([zone], "Asia/Calcutta"), zone);
  assert.equal(localZone([zone], "Europe/London"), undefined);
  assert.equal(zoneLabel(zone), "Kolkata (UTC+05:30)");
  assert.equal(zoneLabel({ city: "St. John’s", offset_minutes: -210 }), "St. John’s (UTC−03:30)");
  assert.equal(zoneLabel({ id: "UTC", offset_minutes: null }), "UTC");
});

test("a local receipt is different from a copy verified on the reader", () => {
  assert.equal(skippedSend('preparing Book 1.epub for Books\nBook 1.epub is unchanged since it was sent to Books on "Clara BW", so there is nothing to send.\n'), "receipt");
  assert.equal(skippedSend('Book 1.epub is already in the Books folder on "Clara BW" as Book.epub, so nothing was sent.'), "present");
  assert.equal(skippedSend("Song.mp3 is already in the Audiobooks folder on the simulator, so nothing was sent."), "present");
  assert.equal(skippedSend('Sent Book.epub to Books on "Clara BW".'), null);
  assert.equal(skippedSend("There is nothing to send."), null);
});
