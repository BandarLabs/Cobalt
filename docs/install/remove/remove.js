"use strict";

// Removing is the install in reverse: the payload a release wrote, and the menu
// entry named for Cobalt. Everything else on the reader was put there by its
// owner, and none of it is a release's to take away.
const SLOT_FOLDER = ".kobo";
const ADDS_FOLDER = ".adds";
const MENU_SUBFOLDER = "nm";
const MENU_FILE = "cobalt";
const PAYLOAD_ENTRIES = ["bin", "licenses", "start.sh", "README.txt", "LICENSE", "THIRD-PARTY.md", "VERSION"];
const OWNER_ENTRIES = ["secrets", "trust", "state", "data", "apps", "store", "dictionaries", "sync"];
const STALE_FOLDERS = ["cobalt.prev", "cobalt.next", "cobalt.previous"];
// Where a restore keeps what it swapped out until every file reads back. Left
// behind, it may be the only copy of what the reader held before the restore.
const RESTORE_ASIDE = ".restore-old";

const pickButton = document.querySelector("#remove-pick");
const goButton = document.querySelector("#remove-go");
const note = document.querySelector("#remove-note");
const keeping = document.querySelector("#remove-keeping");
const result = document.querySelector("#remove-result");
const stepGo = document.querySelector("#step-go");
const stepDone = document.querySelector("#step-done");
const stepPick = document.querySelector("#step-pick");

let drive = null;

function enable(element, on) {
  element.removeAttribute("aria-disabled");
  if (!on) element.setAttribute("aria-disabled", "true");
}

function escapeText(value) {
  const holder = document.createElement("span");
  holder.textContent = String(value);
  return holder.innerHTML;
}

function refuseUnsupportedBrowser() {
  if (typeof window.showDirectoryPicker === "function") return false;
  document.querySelector("#unsupported-why").textContent =
    "Reading a plugged-in drive is something Chrome, Edge and Opera can do and " +
    "Firefox and Safari cannot. Open this page in one of those, or use one of " +
    "the other ways below. They remove exactly the same things.";
  document.querySelector("#unsupported").hidden = false;
  pickButton.disabled = true;
  document.querySelector("#by-hand").open = true;
  return true;
}

async function installedVersion(adds) {
  try {
    const cobalt = await adds.getDirectoryHandle("cobalt");
    return (await (await (await cobalt.getFileHandle("VERSION")).getFile()).text()).trim() || null;
  } catch {
    return null;
  }
}

// Forgets the reader chosen so far. Every new choice starts here, so a drive
// refused below can never leave Remove armed for the one chosen before it.
function disarm() {
  drive = null;
  goButton.disabled = true;
  enable(stepGo, false);
  keeping.textContent = "";
  delete stepPick.dataset.state;
}

// Removing an entry that is not there is what a second removal looks like and
// is fine. Anything else, a refused permission or a drive that went read-only,
// means the entry is still on the reader and the removal has not happened.
async function removeIfPresent(folder, name, options) {
  try {
    await folder.removeEntry(name, options);
  } catch (error) {
    if (!error || error.name !== "NotFoundError") throw error;
  }
}

async function chooseDrive() {
  disarm();
  let handle;
  try {
    handle = await window.showDirectoryPicker({ id: "kobo", mode: "readwrite" });
  } catch (error) {
    if (error && error.name === "AbortError") return;
    note.innerHTML = `<span class="bad">${escapeText(error.message)}</span>`;
    return;
  }

  try {
    const system = await handle.getDirectoryHandle(SLOT_FOLDER);
    await system.getFileHandle("version");
  } catch {
    note.innerHTML = '<span class="bad">That drive is not a Kobo. Choose the one called KOBOeReader.</span>';
    return;
  }

  if (typeof handle.queryPermission === "function") {
    const already = await handle.queryPermission({ mode: "readwrite" });
    const granted = already === "granted" ||
      (typeof handle.requestPermission === "function" &&
        (await handle.requestPermission({ mode: "readwrite" })) === "granted");
    if (!granted) {
      note.innerHTML = '<span class="bad">Changing the drive was not allowed, so nothing can be removed.</span>';
      return;
    }
  }

  let adds;
  let install;
  try {
    adds = await handle.getDirectoryHandle(ADDS_FOLDER);
    install = await adds.getDirectoryHandle("cobalt");
  } catch {
    note.innerHTML = '<span class="ok">Cobalt is not on this reader, so there is nothing to remove.</span>';
    return;
  }

  // The folder outlives a removal, because the owner's data is in it. So
  // finding the folder does not mean finding Cobalt, and offering to remove it
  // again would be offering to take away something that already went.
  const version = await installedVersion(adds);
  const kept = [];
  for (const entry of OWNER_ENTRIES) {
    try { await install.getDirectoryHandle(entry); kept.push(entry); } catch { /* absent */ }
  }
  if (!version) {
    note.innerHTML = kept.length > 0
      ? '<span class="ok">Cobalt is already off this reader. What is still here is yours: ' +
        `${escapeText(kept.join(", "))}. Installing again picks it up where it is.</span>`
      : '<span class="ok">Cobalt is already off this reader.</span>';
    return;
  }

  drive = handle;
  note.innerHTML = `<span class="ok">Cobalt ${escapeText(version)} is on <strong>${escapeText(handle.name)}</strong>.</span>`;
  // Named before anything is removed, so what survives is something the owner
  // read beforehand rather than something they were told afterwards.
  keeping.textContent = kept.length > 0
    ? `Keeping: ${kept.join(", ")}.`
    : "There is no data on this reader to keep.";
  stepPick.dataset.state = "done";
  enable(stepGo, true);
  goButton.disabled = false;
}

// Whether a folder is there: "here", "absent", or "unknown". Only a missing
// entry proves absence. A read error or a refusal says nothing about what is
// inside, and the copy being asked about may be the owner's only one.
async function lookFor(folder, name) {
  try {
    return { state: "here", handle: await folder.getDirectoryHandle(name) };
  } catch (error) {
    return { state: error && error.name === "NotFoundError" ? "absent" : "unknown" };
  }
}

// Whether an older copy holds the owner's folders, or what a restore that
// stopped partway set aside, which can be the only copy of what the reader
// had before it.
async function ownerDataIn(adds, folder) {
  const copy = await lookFor(adds, folder);
  if (copy.state !== "here") return copy.state;
  let unknown = false;
  for (const entry of [...OWNER_ENTRIES, RESTORE_ASIDE]) {
    const found = (await lookFor(copy.handle, entry)).state;
    if (found === "here") return "here";
    if (found === "unknown") unknown = true;
  }
  return unknown ? "unknown" : "absent";
}

async function removeCobalt() {
  goButton.disabled = true;
  try {
    const adds = await drive.getDirectoryHandle(ADDS_FOLDER);
    const install = await adds.getDirectoryHandle("cobalt");
    // Entry by entry, never the folder itself: removing .adds/cobalt would take
    // the owner's data with it, which is the one thing this must not do.
    // VERSION goes last of all, below. It is what says Cobalt is here, so a
    // removal that stops part way must leave it, and choosing the reader
    // again offers the rest of the removal rather than calling it done.
    for (const entry of PAYLOAD_ENTRIES.filter(entry => entry !== "VERSION")) {
      await removeIfPresent(install, entry, { recursive: true });
    }
    await removeIfPresent(adds, "cobalt-launch.sh");
    // An update cut short can leave the owner's folders in an older copy. A
    // browser cannot move a folder, so a copy that still holds one stays where
    // it is: a few megabytes left on the reader cost less than the owner's data.
    // A copy that could not be checked stays for the same reason.
    const unchecked = [];
    for (const folder of STALE_FOLDERS) {
      const held = await ownerDataIn(adds, folder);
      if (held === "unknown") unchecked.push(`${ADDS_FOLDER}/${folder}`);
      if (held !== "absent") continue;
      await removeIfPresent(adds, folder, { recursive: true });
    }
    // Ours by name, which is the reason it has one of its own. A menu somebody
    // wrote by hand is .adds/nm/menu and is not read, let alone written, and
    // NickelMenu itself stays because other mods are using it.
    let nm = null;
    try {
      nm = await adds.getDirectoryHandle(MENU_SUBFOLDER);
    } catch (error) {
      // No menu folder means no menu entry. A folder that is there and
      // refused would leave the entry behind, so that is a failure.
      if (!error || error.name !== "NotFoundError") throw error;
    }
    if (nm) await removeIfPresent(nm, MENU_FILE);
    await removeIfPresent(install, "VERSION");

    // Said only once the reader itself no longer shows a version, since the
    // version file is what every later install and the runtime go by.
    if (await installedVersion(adds)) {
      throw new Error("Cobalt is still on the reader: its files could not all be removed. Nothing of yours was touched.");
    }
    result.innerHTML = unchecked.length > 0
      ? `<span class="ok">Cobalt is off the reader. ${escapeText(unchecked.join(" and "))} could ` +
        `not be read to check for your data, so ${unchecked.length > 1 ? "they were" : "it was"} ` +
        "left on the reader.</span>"
      : '<span class="ok">Cobalt is off the reader and your data is still there.</span>';
    stepGo.dataset.state = "done";
    enable(stepDone, true);
  } catch (error) {
    result.innerHTML = `<span class="bad">${escapeText(error.message)}</span>`;
    goButton.disabled = false;
  }
}

if (!refuseUnsupportedBrowser()) {
  pickButton.addEventListener("click", chooseDrive);
  goButton.addEventListener("click", removeCobalt);
}
