// The page: it draws what the server says and asks the server to do things.
//
// There is no framework and no build step. Each place is drawn again from
// the page's own small record of what it knows whenever that record changes,
// and everything that decides anything is in logic.mjs, where it is tested.
// Text from the reader, the catalog and the commands is only ever added as
// text, never as markup.

import {
  PLACES,
  absence,
  age,
  appTargets,
  targetKey,
  afterFailure,
  afterwards,
  appFacts,
  appStanding,
  browserStep,
  browserState,
  chosenReader,
  elapsed,
  fileSize as renderSize,
  interpolate,
  galleryStep,
  installingNeeds,
  keptWaiting,
  skippedSend,
  lastReached,
  localZone,
  zoneLabel,
  linked,
  pictureDue,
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
} from "/logic.mjs";
import {
  CONNECT_PATIENCE,
  NEXT_THINGS,
  UNPLUG_PATIENCE,
  arrivalScene,
  connecting,
  copying,
  installSteps,
  looking,
  needsLinking,
  notFoundCauses,
  onTheKobo,
  plainPlan,
  stillLooking,
  withoutReader,
} from "/path.mjs";

import { panels, availableTasks, appTool, accountsPanel, selectionUpload, renderTasks, deckPanel, isAnki, ankiLink, ankiSummary } from "/panels.mjs";

const token = document.querySelector('meta[name="kobo-token"]').content;

const view = {
  place: routeFor(location.hash).place,
  app: routeFor(location.hash).app,
  store: null,
  lost: false,
  misses: 0,
  state: null,
  stateText: "",
  volume: null,
  reader: { plan: null, job: null, error: "", notice: "", adding: false, renaming: null, forgetting: null, corner: null, sought: false, unconnectedSince: null, unplugSince: null },
  apps: { scope: "all", target: null, key: "", installed: null, catalog: null, problem: "", loading: false, query: "", job: null, removing: null, said: "", changed: false },
  browser: { list: null, problem: "", busy: "", said: {} },
  send: {
    info: null, reader: "", job: null, jobFor: "", file: { stage: "idle" }, address: { problem: "", said: "" }, queue: { said: "" },
    removing: false, queueProblem: "", settingBackground: false, backgroundProblem: "",
  },
};

// Talking to the server.

class Refused extends Error {
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

// Nothing waits for ever. A question is answered in well under a second
// when the server is there at all, so one that has had no answer in the
// time allowed is treated as unanswered and said to be.
async function answered(path, options, patience) {
  let response;
  try {
    response = await fetch(path, { ...options, signal: AbortSignal.timeout(patience) });
  } catch (error) {
    const waited = error?.name === "TimeoutError";
    throw new Refused(
      waited
        ? formatMessage("No answer after {0}. Check that kobo ui is running and try again.", elapsed(patience))
        : translated("This window could not reach the kobo ui command behind it."),
      0
    );
  }
  const body = await response.json().catch(() => null);
  checkConnection(response.status, body);
  if (!response.ok) {
    const refused = new Refused(body?.error || formatMessage("The request was refused ({0}).", response.status), response.status);
    refused.kind = body?.kind ?? "failed";
    throw refused;
  }
  return body ?? {};
}

const ask = (path, patience = 20_000) => answered(path, { cache: "no-store" }, patience);

// Changes are given longer than questions: fetching the catalog is a
// download, and setting up a browser runs a command.
const change = (path, body = {}, patience = 90_000) =>
  answered(
    path,
    {
      method: "POST",
      headers: { "Content-Type": "application/json", "X-Kobo-Token": token },
      body: JSON.stringify(body),
    },
    patience
  );

// A file goes up through the older request object because it is the one
// that says how much has gone.
function upload(path, file, progressed) {
  return new Promise((resolve, reject) => {
    const request = new XMLHttpRequest();
    request.open("POST", path);
    request.setRequestHeader("X-Kobo-Token", token);
    request.setRequestHeader("Content-Type", "application/octet-stream");
    request.upload.onprogress = event => progressed(event.loaded, event.total);
    request.onerror = () => reject(new Refused(translated("The file could not be handed over. Check that it is still where it was and try again."), 0));
    request.onload = () => {
      let body = null;
      try { body = JSON.parse(request.responseText); } catch { body = null; }
      checkConnection(request.status, body);
      if (request.status === 200) resolve(body ?? {});
      else reject(new Refused(body?.error || formatMessage("The file was refused ({0}).", request.status), request.status));
    };
    request.send(file);
  });
}

// Building the document.

function h(tag, props, ...children) {
  const element = document.createElement(tag);
  for (const [name, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue;
    if (name === "class") element.className = value;
    else if (name.startsWith("on")) element.addEventListener(name.slice(2), value);
    else if (name in element) element[name] = value;
    else element.setAttribute(name, value === true ? "" : value);
  }
  element.append(...children.flat(Infinity).filter(child => child != null && child !== false));
  return element;
}

const button = (label, onclick, more = {}) => h("button", { type: "button", class: "button", onclick, ...more }, label);
const primary = (label, onclick, more = {}) => button(label, onclick, { class: "button primary", ...more });
const plain = (label, onclick) => h("button", { type: "button", class: "plain", onclick }, label);

// Controls that are made once and kept follow a change of language too. A
// place that draws itself again needs none of this.
const captions = [];
function caption(source) {
  const node = document.createTextNode(translated(source));
  captions.push(() => { node.textContent = translated(source); });
  return node;
}
function captioned(element, name, source) {
  const write = () => element.setAttribute(name, translated(source));
  captions.push(write);
  write();
  return element;
}

// The UI runs on a fresh random port. Keep this computer's web language
// with companion preferences, independent of the paired Kobo's language.
let language = "en";
const localeData = await ask("/api/language");
const languages = localeData.languages;
// Portuguese outside Brazil reads as it does in Portugal.
const nearestLanguage = tag => tag.startsWith("pt-") ? "pt-PT" : tag === "pt" ? "pt-BR" : tag.split("-")[0];
const preferredLanguage = navigator.languages.flatMap(tag => [tag, nearestLanguage(tag)])
  .find(tag => languages.some(entry => entry.tag === tag)) ?? "en";
language = localeData.selected ?? preferredLanguage;
const messageTable = data => new Map(data.trimEnd().split("\n").map(line => {
  const row = line.split("\t");
  return [row[0], row];
}));
const messages = messageTable(localeData.catalog);
const storeMessages = messageTable(localeData.storeCatalog);
const storeCaptions = messageTable(localeData.storeCaptions);
function storeCaption(source) {
  const index = languages.findIndex(entry => entry.tag === language);
  return storeCaptions.get(source)?.[index] ?? source;
}
function storeText(source) {
  const index = languages.findIndex(entry => entry.tag === language);
  return storeMessages.get(source)?.[index] ?? translated(source);
}
function translated(source, tag = language) {
  if (tag === "en") return source;
  const index = languages.findIndex(entry => entry.tag === tag);
  return messages.get(source)?.[index] ?? source;
}

// Use a callback so braces and replacement characters in filenames stay literal.
function formatMessage(key, ...values) {
  return interpolate(translated(key), ...values);
}
// Keep API values intact. Only known status codes have display labels.
function transferOutcome(outcome) {
  return outcome === "sent" || outcome === "failed" ? translated(outcome) : outcome ?? "";
}

function channelLabel(channel) {
  return channel === "stable" || channel === "beta" ? translated(channel) : channel ?? "";
}

// A job starts before the first report arrives. Its filename is data, even
// when it looks like a translation key or contains a placeholder.
function jobLabel(job) {
  if (job.fileName) return formatMessage("Sending {0}", job.fileName);
  if (!job.title) return translated("Working");
  if (job.title.startsWith("Connecting ")) return formatMessage("Connecting {0}", job.title.slice("Connecting ".length));
  return translated(job.title);
}

const fileSize = bytes => renderSize(bytes, formatMessage);

function languageDialog(first) {
  let draft = language;
  const heading = h("h2", { id: "language-title" });
  const dialog = h("dialog", { class: "language-dialog", "aria-labelledby": heading.id });
  const choices = h("div", { class: "language-choices" });
  const cancel = plain("", () => dialog.close());
  const apply = primary("", async () => {
    apply.disabled = true;
    try {
      await change("/api/language/set", { tag: draft });
      language = draft;
      applyLanguage();
      dialog.close();
      // These are otherwise drawn again only when the reader's state changes,
      // so the page in front would keep the words of the language left behind.
      if (view.state) {
        drawReader();
        drawSend();
        drawApps();
      }
      show(view);
    } catch {
      apply.textContent = translated("Try again", draft);
    } finally {
      apply.disabled = false;
    }
  });
  const preview = tag => {
    draft = tag;
    dialog.lang = tag;
    heading.textContent = translated(first ? "Choose a language" : "Language", tag);
    apply.textContent = translated(first ? "Continue" : "Save", tag);
    cancel.textContent = translated("Cancel", tag);
    for (const item of choices.children) item.setAttribute("aria-pressed", String(item.lang === draft));
  };
  for (const {tag, name} of languages) {
    choices.append(button(name, () => preview(tag), { lang: tag }));
  }
  preview(draft);
  dialog.append(heading, choices, h("div", {class: "language-actions"}, first ? null : cancel, apply));
  dialog.addEventListener("close", () => dialog.remove(), {once:true});
  document.body.append(dialog);
  if (first) dialog.addEventListener("cancel", event => event.preventDefault());
  dialog.showModal();
  choices.querySelector('[aria-pressed="true"]').focus();
}

const languageControl = button("", () => languageDialog(false), { class: "button language-choice" });
document.querySelector("#place-settings h1").after(languageControl);
function applyLanguage() {
  document.documentElement.lang = language;
  document.querySelector(".places").setAttribute("aria-label", translated("Places"));
  document.querySelector(".skip").textContent = translated("Skip to content");
  const [before, after] = translated("To open a fresh window, run {0} in a terminal on this computer.").split("{0}");
  document.querySelector("#lost-reason + p").replaceChildren(before, h("code", null, "kobo daemon open"), after);
  const fonts = document.querySelector("#colophon a");
  if (fonts) fonts.textContent = translated("Fonts");
  languageControl.textContent = translated("Language") + " · " + languages.find(item => item.tag === language).name;
  for (const item of document.querySelectorAll(".places a, .nav-heading, main h1")) {
    // The first place also carries the reader's own name, in an element.
    const node = (item.querySelector("span") ?? item);
    const text = [...node.childNodes].find(child => child.nodeType === Node.TEXT_NODE && child.textContent.trim());
    if (!text) continue;
    item.dataset.original ??= text.textContent;
    text.textContent = translated(item.dataset.original);
  }
  for (const write of captions) write();
}
applyLanguage();

// A sentence with any web address in it made a link that opens outside.
const prose = text =>
  linked(translated(text)).map(part => (part.href ? h("a", { href: part.href, target: "_blank", rel: "noopener noreferrer" }, part.text) : part.text));

// A path, allowed to wrap after each of its slashes and nowhere stranger.
const pathText = path => path.split("/").flatMap((piece, index) => (index === 0 ? [piece] : ["/", h("wbr"), piece]));

const note = (text, wrong = false) => (text ? h("div", { class: wrong ? "note wrong" : "note" }, h("p", null, prose(text))) : null);

// What a command said, as headings, paragraphs and lists. Takes the text,
// or blocks already taken from it.
function said(text) {
  const out = h("div", { class: "said" });
  let list = null;
  const into = (tag, className) => {
    if (!list || list.dataset.kind !== tag) {
      list = h(tag, { class: className });
      list.dataset.kind = tag;
      out.append(list);
    }
    return list;
  };
  for (const block of typeof text === "string" ? reflow(text) : text) {
    if (block.kind === "step") { into("ol").append(h("li", { value: block.number }, prose(block.text))); continue; }
    if (block.kind === "item") { into("ul").append(h("li", null, prose(block.text))); continue; }
    if (block.kind === "fact") { into("dl", "facts").append(h("dt", null, block.name), h("dd", null, block.value)); continue; }
    list = null;
    if (block.kind === "heading") out.append(h("h3", null, block.text));
    else if (block.kind === "code") out.append(h("pre", null, block.text));
    else out.append(h("p", { class: block.kind === "error" ? "error" : null }, prose(block.text)));
  }
  return out;
}

// Jobs.

// A tool form can disappear while a command is running. Keep following
// that job across navigation and show its result without repeating the write.
const activity = new Map();
function watchActivity(job, origin = null) {
  activity.set(job.id, { job, origin });
  drawActivity();
}

function drawActivity() {
  const area = document.getElementById("activity");
  for (const [id, entry] of activity) {
    const { job, origin } = entry;
    if (origin?.isConnected && !origin.closest("[hidden]")) {
      if (!job.running) activity.delete(id);
      entry.line?.remove();
      continue;
    }
    const key = JSON.stringify([job.running, job.stopped, job.title, job.cancel, job.ok]);
    if (key === entry.key && entry.line?.isConnected) continue;
    entry.key = key;
    entry.line?.remove();
    const summary = job.title ? jobLabel(job) : translated("Working…");
    const dismiss = () => { activity.delete(id); entry.line.remove(); };
    entry.line = group(row(summary,
      job.running ? translated("In progress") : job.stopped ? translated("Stopped") : job.ok ? translated("Finished") : translated("Couldn’t finish"),
      stopJobButton(job), !job.running && button(translated("Dismiss"), dismiss)),
      !job.running && job.text && h("details", { class: "setting" }, h("summary", null, translated("Details")), said(job.text)));
    area.append(entry.line);
  }
}

// Follows a job to its end, drawing again each time it has said more.
function follow(id, draw, finished) {
  const job = { id, title: "", text: "", next: 0, running: true, ok: null, volume: null, started: Date.now() };
  const look = async () => {
    try {
      const report = await ask(`/api/job?id=${id}&from=${job.next}`);
      Object.assign(job, { title: report.title, cancel: report.cancel, stopped: report.stopped, text: job.text + report.text, next: report.next, running: report.running, ok: report.ok, reason: report.reason ?? null, volume: report.volume ?? job.volume, setup: report.setup ?? job.setup });
    } catch (error) {
      if (error.status === 404) Object.assign(job, { running: false, ok: false, text: `${job.text}\nkobo: this job is no longer remembered\n` });
    }
    draw();
    if (activity.has(id)) drawActivity();
    if (job.running && !view.lost) setTimeout(look, 700);
    else if (!job.running) finished?.(job);
  };
  look();
  return job;
}

// The server identifies which work it can safely interrupt. No process id
// or command originates here.
function stopJobButton(job) {
  if (!job.running || !job.cancel || job.stopped) return null;
  let problem;
  const stop = button(job.cancel, async () => {
    problem?.remove();
    stop.disabled = true;
    stop.textContent = translated("Stopping…");
    try {
      await change("/api/job/stop", { id: job.id });
    } catch (error) {
      stop.disabled = false;
      stop.textContent = translated("Try stopping again");
      problem = note(error.message, true);
      if (problem) stop.after(problem);
    }
  });
  return stop;
}

// A job as a place shows it: going, done, or failed with its reason.
//
// What it said is led by the steps for the owner once it has got to them,
// with the report of what it did folded away above, so that somebody
// waiting to be told what to do with the reader is told first.
function jobView(job, { done, waiting, extra, after, back, again }) {
  if (!job.running && !job.ok) {
    return [
      h("h2", null, formatMessage("{0} did not finish.", jobLabel(job))),
      note(whyFailed(job) || translated("The command stopped without saying why."), true),
      after && h("p", { class: "reading" }, translated(after)),
      h("details", { class: "whole" }, h("summary", null, translated("Details")), said(job.text)),
      h("div", { class: "actions" }, again && primary(translated("Try again"), again), button(translated("Back"), back)),
    ];
  }
  const { report, next } = afterwards(reflow(job.text));
  return [
    h("h2", null, job.running ? jobLabel(job) : done),
    job.running && h("div", { class: "working", role: "progressbar", "aria-label": jobLabel(job) }),
    job.running && h("p", { class: "quiet" }, report.length === 0 ? `${waiting} ` : "", formatMessage("{0} so far.", elapsed(Date.now() - job.started))),
    !job.running && extra,
    said(next),
    report.length > 0 && h("details", { class: "whole" }, h("summary", null, translated("What was done to the reader")), said(report)),
    !job.running && h("div", { class: "actions" }, primary(translated("Done"), back)),
  ];
}

// Reader and service controls. Keep the selected reader explicit on every
// write, even if a different reader comes online during the operation.
const desk = { name: null, found: null, looking: false, section: "sleep", tool: "deck", tasks: {}, accounts: [] };
const selected = () => view.state?.saved.find(r => r.name === desk.name)?.name ?? view.state?.saved[0]?.name;
const appTarget = reader => reader.wifi ? { reader: reader.wifi } : { volume: reader.volume };
const link = (text, place, kind = "button") => h("a", { class: kind, href: `#${place}` }, text);
const row = (title, detail, ...controls) => h("div", { class: "setting" },
  h("div", null, h("strong", null, title), detail && h("div", { class: "quiet" }, detail)), ...controls);
const group = (...children) => h("div", { class: "group" }, children);
const select = (label, value, options, choose) => h("select", {
  class: "field", "aria-label": label, onchange: e => choose?.(e.target.value),
}, options.map(([key, title]) => h("option", { value: key, selected: String(key) === String(value) }, title)));
function setSelected(name) {
  if (!view.state?.saved.some(saved => saved.name === name)) return;
  desk.name = view.send.reader = name;
  const match = appTargets(view.state).find(target => (target.wifi ?? target.saved_as) === name);
  view.apps.target = targetKey(match);
  drawReader();
  drawApps();
  drawSend();
  openPanel();
}

const readerPicker = name => view.state.saved.length > 1
  ? select(translated("Reader"), name, view.state.saved.map(r => [r.name, r.name]), setSelected)
  : h("span", { class: "quiet" }, name);

const routeName = reader => ({ wifi: translated("Wi-Fi"), tailscale: "Tailscale", cable: "USB", usb: "USB" })[reader?.via];
// The queue timestamp describes a past delivery, not the live connection.
// Update just the status while a transfer form is open.
const sendConnection = h("p", { class: "quiet", role: "status" });
function updateSendConnection() {
  const name = selected();
  const found = desk.found?.find(r => r.name === name);
  const route = routeName(found);
  const reached = view.send.info?.reached;
  const summary = route && found.address ? formatMessage("Connected via {0}", route)
    : desk.looking ? translated("Looking for readers…")
    : name && reached?.reader === name ? lastReached(reached, 1, Date.now(), formatMessage, language)
    : "";
  sendConnection.hidden = !name || !summary;
  if (sendConnection.textContent !== summary) sendConnection.textContent = summary;
}

function updateReaderLabel() {
  updateSendConnection();
  const found = desk.found?.find(r => r.name === selected());
  const usb = view.state && chosenReader(view.state.readers, view.volume);
  document.getElementById("device-label").textContent = usb?.kind === "one" && view.place === "reader"
    ? [usb.reader.saved_as || usb.reader.model, "USB"].join(" · ")
    : [selected(), routeName(found)].filter(Boolean).join(" · ");
}

async function locate() {
  if (desk.looking) return;
  desk.looking = true;
  desk.discoveryKey = JSON.stringify(view.state.saved);
  desk.discoveryStarted = Date.now();
  updateSendConnection();
  drawReader();
  try {
    const reply = await change("/api/readers/find", {}, 90_000);
    desk.found = reply.found;
    desk.problem = "";
  } catch (error) {
    desk.problem = error.message;
    desk.found = [];
  } finally {
    desk.looking = false;
    updateReaderLabel();
    if (!view.reader.renaming && !view.reader.forgetting) drawReader();
  }
}

// A paper landscape behind the reader. Only the wallpaper is a bitmap.
function shape(tag, attrs, ...children) {
  const node = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [key,value] of Object.entries(attrs)) node.setAttribute(key,value);
  node.append(...children);
  return node;
}

function landscape() {
  const sky = shape("svg",{viewBox:"0 0 920 286",class:"sky","aria-hidden":"true",preserveAspectRatio:"xMaxYMid slice"});
  const layer = (fill,d) => sky.append(shape("path",{fill,d}));
  sky.append(shape("circle",{cx:802,cy:84,r:49,fill:"#ffdf99"}));
  for (const [x,y,r] of [[517,36,4],[734,42,2],[570,92,2],[877,25,3],[391,61,2],[466,142,3],[542,174,2],[608,48,2],[890,81,2]]) {
    sky.append(shape("path",{fill:"#e1efff",d:"M"+x+" "+(y-r)+"v"+(r*2)+"m"+(-r)+" "+(-r)+"h"+r*2,stroke:"#e1efff","stroke-width":1.6}));
  }
  layer("#426cca","M285 286Q450 182 515 187L578 159 629 171 693 142 748 152 806 110 847 132 920 90V286Z");
  layer("#628de4","M342 286Q497 188 614 202Q698 191 775 165Q874 121 920 131V286Z");
  layer("#244caa","M278 286Q427 211 533 219Q646 223 732 188Q797 169 920 219V286Z");
  layer("#133980","M404 286Q575 230 682 240Q776 242 920 169V286Z");
  for (let i=0;i<22;i++) {
    const y = 230+i*4;
    sky.append(shape("path",{fill:"none",stroke:"#9dc2ff","stroke-opacity":".32","stroke-width":1,
      d:"M335 "+(y+45)+" Q473 "+(y-25)+" 624 "+(y+4)+"T963 "+(y-65)}));
  }
  for (const [x,y,size] of [[430,247,32],[456,232,51],[476,250,36],[500,232,68],[531,240,45],[823,237,64],[843,241,85],[873,222,112],[905,220,72],[799,253,40]]) {
    sky.append(shape("path",{transform:"translate("+x+","+y+") scale("+size/100+")",fill:"#102f70",
      d:"M0 -60L-13 -27H-8L-21 -3H-14L-29 24H-4V50H4V24H29L14 -3H21L8 -27H13Z"}));
  }
  layer("#102f70","M334 286Q492 233 571 255Q776 304 920 213V286Z");
  return sky;
}

function cover() {
  return [landscape(), devicePreview()];
}

function devicePreview() {
  return h("div", { class: "device", "aria-hidden": "true" },
    h("img", { alt: "", src: "/api/reader/picture?name=cobalt.great-wave.jpg" }),h("span",null,"kobo"));
}

const symbols = {
  apps:"M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  sleep:"M20 14A9 9 0 0 1 10 3a9 9 0 1 0 10 11zM17 3v6m-3-3h6",
  updates:"M12 16V3m-5 5 5-5 5 5M4 14v6h16v-6",
  deck:"M2 5h20v14H2zM7 10h.1m4.8 0h.1m4.9 0h.1M7 14h.1m4.8 0h.1m4.9 0h.1",
  accounts:"M16 8a4 4 0 1 1-8 0 4 4 0 1 1 8 0zM4 21v-2a8 5 0 0 1 16 0v2",
  lastbackup:"M3 11a9 9 0 1 1 2 7M3 5v6h6m3-4v5l3 2",
  send:"M21 3 3 10l8 3 3 8zM11 13 21 3",
  scan:"M20 10a8 8 0 0 0-14-4L3 9m0-5v5h5m-4 5a8 8 0 0 0 14 4l3-3m0 5v-5h-5",
  next:"m9 6 6 6-6 6",
  reader:"M5 3h14v18H5zM10 18h4",
  access:"M15 10a5 5 0 1 0-4-4L2 15v6h6v-4h4v-4zM17 6h.1",
  timezone:"M12 2a10 10 0 1 0 .01 0M2 12h20M12 2c-6 5-6 15 0 20 6-5 6-15 0-20",
  receive:"M12 2v13m-5-5 5 5 5-5M7 6H3v15h18V6h-4",
  birds:"M3 3q6 1 10 6 5-7 9-1l-3 1q0 9-9 9l-4 4-2-3 3-4Q3 11 3 3Z",
  rss:"M3 4q16 0 17 17M3 10q10 0 11 11M5 17a2 2 0 1 1-.1 0",
  fieldbook:"M5 5h4l1 12a4 4 0 1 1-8 0Zm10 0h4l3 12a4 4 0 1 1-8 0ZM10 12h4",
  flashcards:"M5 17H2V4h16v3M6 8h16v13H6z",
  frame:"M2 4h20v16H2zM2 17l6-6 5 5 3-3 6 6M16 8h.1",
  musicstand:"M11 17V5l10-2v12M11 8l10-2M11 17a3 3 0 1 1-3-3h3M21 15a3 3 0 1 1-3-3h3",
  needles:"M8 8 21 19M8 16 21 5M5 3a3 3 0 1 0 .1 0M5 15a3 3 0 1 0 .1 0",
  panels:"M2 4h20v16H2zM8 4v16M16 4v16",
  parser:"M20 21H6a2 2 0 0 1 0-4h14V3H6a2 2 0 0 0-2 2v14M8 3v14",
  stash:"M5 3h14v18l-7-5-7 5Z",
  vault:"M5 2h9l5 5v15H5zM14 2v6h5M8 12h8M8 16h8",
  mirror:"M6 16H2V3h16v4M6 7h16v14H6zM9 10h.1M12 10h.1",
  paperterm:"M2 4h20v16H2zM6 9l3 3-3 3m6 0h5",
  tools:"M4 7h16M4 17h16M8 4v6m8 4v6",
};
function symbol(id) {
  const alias = { sync: "scan", sidekick: "accounts", nonograms: "apps" };
  return shape("svg",{viewBox:"0 0 24 24",class:"symbol","aria-hidden":"true",fill:"none",stroke:"currentColor",
    "stroke-width":1.85,"stroke-linecap":"round","stroke-linejoin":"round"},shape("path",{d:symbols[alias[id] || id] || symbols.tools}));
}

function dashboard() {
  const name = selected();
  const reader = desk.found?.find(r => r.name === name);
  const battery = reader?.battery?.percent;
  const route = routeName(reader);
  const connected = route && reader.address;
  const settings = [
    ["sleep", translated("Display & Sleep"), translated("Appearance, wallpaper and sleep timer")],
    ["timezone", translated("General"), translated("Wi-Fi, time zone and dictionaries")],
    ["updates", translated("Updates"), translated("Channels, automatic updates and release notes")],
    ["lastbackup", translated("Backups"), translated("Back up, restore or repair your Kobo")],
  ];
  return h("div", { class: "dashboard" },
    h("div", { class: "overview" }, devicePreview(),
      h("div", { class: "device-info" },
        h("h2", null, view.state.saved.length > 1 ? readerPicker(name) : name),
        h("div", { class: "connection" },
          h("span", { role: "status" }, connected ? formatMessage("Connected via {0}", route) :
            desk.looking ? translated("Looking for readers…") : translated("Waiting for reader")),
          Number.isFinite(battery) && h("span", { class: "charge" },
            h("meter", { min: 0, max: 100, value: battery, "aria-label": translated("Battery") }),
            formatMessage(reader.battery.charging ? "{0}% · Charging" : "{0}%", battery))),
        !connected && !desk.looking && h("p", { class: "quiet" }, translated("Wake your Kobo and connect to Wi-Fi.")),
        h("div", { class: "actions" }, link([symbol("send"), translated("Send to Kobo")], "send", "button primary"),
          link(translated("Browse Apps"), "apps")))),
    note(desk.problem, true),
    h("h3", null, translated("Reader Settings")),
    group(settings.map(([key, title, detail]) =>
      h("a", { href: "#settings/" + key, class: "setting preference" }, symbol(key),
        h("div", null, h("strong", null, title), h("div", { class: "quiet" }, detail)), symbol("next")))),
    h("h3", null, translated("Connection")),
    group(connected && row(formatMessage("{0} address", route), null, reader.address),
      row(name, null, button(translated("Check connection"), () => checkReader(name)),
        button([symbol("scan"), translated("Find Readers")], locate, { disabled: desk.looking }))));
}

async function checkReader(reader) {
  const local = view.reader;
  local.error = "";
  try {
    const { job } = await change("/api/reader/check", { reader });
    local.job = follow(job, drawReader, locate);
    local.job.check = reader;
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
}

const sections = [["sleep", translated("Display & sleep")], ["timezone", translated("General")], ["dictionaries", translated("Dictionaries")], ["updates", translated("Updates")], ["lastbackup", translated("Backups")]];
const tools = panels.map(item => [item.id,item.title]);
async function loadAccounts() {
  const answer = await ask("/api/accounts");
  desk.accounts = answer.accounts;
  drawApps();
  return desk.accounts;
}

function drawSidebar() {
  const target = appsReader();
  const installed = target && (target.wifi || target.saved_as) === selected() && view.apps.installed;
  const active = view.place === "tools" && !view.lost ? desk.tool : null;
  const key = JSON.stringify([language, active, installed && installed.map(app => app.id)]);
  if (key === desk.sidebar) return;
  desk.sidebar = key;
  const links = document.getElementById("tool-links");
  const connections = ["mirror", "sidekick", "deck", "paperterm", "sync"];
  const render = ({ id, title }) => h("a", {
    href: "#tools/" + id, "aria-current": id === active ? "page" : null,
  }, symbol(id), translated(title));
  // Keep every tool accessible in the picker, even with no catalog or an older Kobo.
  const visible = panels.filter(tool => tool.id === active || !installed ||
    ["accounts", "access", "receive", "files"].includes(tool.id) ||
    installed.some(app => app.id === (tool.app || tool.id)));
  const content = visible.filter(tool => !connections.includes(tool.id))
    .sort((a, b) => translated(a.title).localeCompare(translated(b.title), language));
  const devices = connections.map(id => visible.find(tool => tool.id === id)).filter(Boolean);
  links.replaceChildren(h("div", { class: "nav-heading" }, translated("Reader Tools")), ...content.map(render));
  if (devices.length) links.append(h("div", { class: "nav-heading" }, translated("Connections")), ...devices.map(render));
}

function toolLink(id, reader, label) {
  const tool = appTool(id,desk.accounts);
  if (!tool) return null;
  return h("a", { class:"button", href:"#tools/" + tool, onclick:() => {
    const name = reader?.wifi || reader?.saved_as;
    if (name) setSelected(name);
    desk.tool = tool;
    if (tool === "accounts") desk.account = id;
  } }, label || (tool === "accounts" ? translated("Connect account") : translated("Open settings")));
}

function closeRecording() {
  desk.closeRecording?.();
  desk.closeRecording = null;
}
function openPanel() {
  closeRecording();
  desk.closeAnki?.();
  desk.closeAnki = null;
  const place = view.place;
  if (!["settings", "tools", "service"].includes(place)) return;
  const root = slots[place];
  const reader = selected();
  const service = place === "service";
  const usb = desk.volume && view.state.readers.find(item => item.volume === desk.volume && item.cobalt);
  const mounted = place === "settings" && ["dictionaries", "lastbackup"].includes(desk.section) && usb;
  if (place === "settings" && desk.volume && !usb) {
    root.replaceChildren(note(translated("That USB reader is no longer connected."), true), link(translated("Back to Reader"), "reader"));
    return;
  }
  const dictTarget = mounted ? { volume: mounted.volume } : { reader };
  if (!reader && !mounted && place === "settings") {
    root.replaceChildren(h("p", null, translated("Set up a Kobo to use these controls.")), link(translated("Set up a reader"), "reader"));
    return;
  }
  const setting = place === "settings";
  const what = setting ? desk.section : desk.tool;
  const spec = place === "tools" && panels.find(item => item.id === what);
  if (spec) document.getElementById("title-tools").textContent = translated(spec.title);
  const content = h("div");
  const message = h("div", { role: "status", class: "feedback" });
  const form = h("fieldset", { class: "controls" },
    !service && h("div", { class: "picker" }, mounted ? h("strong", null, mounted.model + " · USB") : reader ? readerPicker(reader) : link(translated("Set up a reader"), "reader"),
      select(setting ? translated("Reader settings") : translated("Reader tools"), what, setting ? sections : tools, value => {
        if (setting) desk.volume = null;
        location.hash = place + "/" + value;
      })), content);
  const tabs = spec && h("div",{class:"tool-tabs"},[
    ["deck",translated("Deck")],["accounts",translated("Accounts")],["access",translated("Keys")],["sidekick",translated("Sidekick")],
  ].map(([id,title])=>button([symbol(id),title],() => {location.hash="tools/"+id;},{"aria-pressed":String(id===what)})));
  if (tabs) form.prepend(tabs);
  root.replaceChildren(message, form);
  const feedback = (text, failed = false) => {
    message.replaceChildren(...(text ? [note(text, failed)] : []));
  };
  async function run(work, keep = false, success, onDone) {
    if (form.disabled) return;
    desk.closeRecording?.();
    form.disabled = true;
    feedback(translated("Working…"));
    try {
      const result = await work();
      if (result?.job) {
        const done = await new Promise(resolve => {
          const status = h("span", null, translated("Working…"));
          const line = h("div", { class: "row" }, status);
          message.replaceChildren(line);
          let stop;
          const job = follow(result.job, () => {
            const detail = job.cancel && job.text.trim().split("\n").at(-1);
            const text = detail || (job.title ? jobLabel(job) : translated("Working…"));
            if (status.textContent !== text) status.textContent = text;
            if (!stop && job.cancel) {
              stop = stopJobButton(job);
              if (stop) line.append(stop);
            }
          }, resolve);
          watchActivity(job, message);
        });
        if (done.stopped) {
          feedback(what === "mirror" ? translated("Download stopped. Choose Download again to resume.") : translated("Stopped waiting for the test answer."));
          return;
        }
        if (!done.ok) throw new Error(whyFailed(done) || done.text || translated("The command failed."));
        onDone?.(done);
        const summary = success || (what === "mirror" ? done.text.replace(/^Downloading .*%\s*$/gm, "").trim() : done.text.trim()) || translated("Finished.");
        if (keep) feedback(summary);
        else await load(summary);
      } else if (result?.kept) feedback(result.said);
      else await load(result?.said || translated("Saved."), false, result?.now);
    } catch (error) {
      feedback(error.message, true);
      if (!spec) await load(message.textContent, true);
    } finally {
      form.disabled = false;
    }
  }
  const read = key => ask(`/api/reader/read?what=${key}&reader=${encodeURIComponent(reader || "")}`, 90_000);
  const save = (key, value) => run(() => change("/api/reader/change", { what: key, reader, value: String(value) }));
  const helper = (action, extra = {}) => run(() => change("/api/helper", { what, action, reader, ...extra }));
  const pick = (label, key, value, options, detail) =>
    row(label, detail, select(label, value, options, next => save(key, next)));
  const toggle = (label, key, checked, detail) => pick(label, key, checked ? "on" : "off", [["on", translated("On")], ["off", translated("Off")]], detail);
  // A plan uses the same target, files and options as the push. Keep the
  // form intact so a preview never costs the owner the selection it describes.
  function libraryForm(label, warning, fields, start) {
    const replace = h("input", { type: "checkbox" });
    const preview = h("pre", { class: "reference", tabIndex: 0, hidden: true, "aria-label": translated("Planned changes") });
    const send = primary(label, () => {
      if (replace.checked && !confirm(formatMessage("{0} on {1}? Files on this computer stay unchanged.", warning, reader))) return;
      run(() => start(false, replace.checked));
    });
    const reset = () => {
      if (!preview.hidden) feedback("");
      preview.hidden = true;
      preview.textContent = "";
      send.disabled = replace.checked;
    };
    const plan = () => {
      reset();
      run(() => start(true, replace.checked), true, translated("Review the changes below before sending."), done => {
        preview.textContent = done.text.trim() || translated("No changes reported.");
        preview.hidden = false;
        send.disabled = false;
      });
    };
    return h("div", { class: "workbench", oninput: reset, onchange: reset },
      fields, h("label", { class: "tick" }, replace, warning),
      h("p", { class: "quiet" }, translated("To replace items, preview the changes first.")),
      preview, h("div", { class: "actions" }, button(translated("Preview changes"), plan), send));
  }

  const chooseFile = (app, title, accept) => {
    if (app === "wallpaper") {
      const field = h("input", { type: "file", accept, multiple: true, hidden: true, onchange: () => {
        const files = [...field.files];
        field.value = "";
        if (!files.length) return;
        if (!confirm(files.length === 1
          ? formatMessage("Add 1 wallpaper to {0}? Pictures with the same name will be replaced.", reader)
          : formatMessage("Add {0} wallpapers to {1}? Pictures with the same name will be replaced.", files.length, reader))) return;
        run(() => {
          const { query, body } = selectionUpload(files, { app, reader, message: formatMessage });
          const limit = view.state.computer.upload_limit;
          if (body.size > limit) throw new Error(formatMessage("Choose up to {0} per transfer.", fileSize(limit)));
          return upload(`/api/app/file?${query}`, body, sent => feedback(formatMessage("Uploading {0} of {1}", fileSize(sent), fileSize(body.size))));
        });
      } });
      return h("div", { class: "actions" }, field, primary(title, () => field.click()));
    }
    const frame = app === "frame";
    const fit = select(translated("Photo fit"), "crop", [["crop", translated("Fill screen")], ["pad", translated("Fit to screen")]]);
    const name = h("input", { class: "field", placeholder: frame ? translated("Photos") : translated("Sheet music"), maxLength: 60 });
    let files = [];
    const picked = h("p", { class: "quiet", role: "status" }, translated("No files selected."));
    const clear = button(translated("Clear selection"), () => {
      files = [];
      picked.textContent = translated("No files selected.");
      clear.hidden = true;
      name.value = "";
      name.dispatchEvent(new Event("input", { bubbles: true }));
    }, { hidden: true });
    const choose = directory => {
      const field = h("input", { type: "file", accept, multiple: true, hidden: true,
        webkitdirectory: directory, onchange: () => {
          const pattern = frame ? /\.(png|jpe?g|gif|webp)$/i : /\.(png|jpe?g|pdf)$/i;
          const all = [...field.files];
          field.value = "";
          files = all.filter(file => pattern.test(file.name));
          clear.hidden = !files.length;
          const skipped = all.length - files.length;
          const first = files[0];
          const folder = first?.webkitRelativePath?.split("/")[0];
          if (folder) name.value = folder.slice(0, 60);
          const count = files.length === 1 ? translated("1 file selected") : formatMessage("{0} files selected", files.length);
          picked.textContent = count + (skipped ? " · " + formatMessage("{0} unsupported files skipped", skipped) : "");
        } });
      if (directory && !("webkitdirectory" in document.createElement("input"))) return null;
      return [field, button(directory ? translated("Choose folder…") : title, () => field.click())];
    };
    const fields = [
      h("div", { class: "actions" }, choose(false), choose(true), clear), picked,
      !frame && h("p", { class: "quiet" }, translated("Each PDF is a separate score. Page images make one score in filename order.")),
      h("div", { class: "panel-fields" },
        h("label", { class: "panel-field" }, frame ? translated("Album") : translated("Title for page images"), name),
        frame && h("label", { class: "panel-field" }, translated("Photo fit"), fit)),
    ];
    return libraryForm(frame ? translated("Send photos") : translated("Send scores"),
      frame ? translated("Replace all photos in Frame") : translated("Replace all scores in Music Stand"), fields, (plan, replace) => {
        const { query, body } = selectionUpload(files, { app, reader, plan, replace, title: name.value, fit: fit.value, message: formatMessage });
        const limit = view.state.computer.upload_limit;
        if (body.size > limit) throw new Error(formatMessage("Choose up to {0} per transfer.", fileSize(limit)));
        return upload(`/api/app/file?${query}`, body, sent => feedback(formatMessage("Uploading {0} of {1}", fileSize(sent), fileSize(body.size))));
      });
  };

  function vaultForm() {
    const folder = h("input", { class: "field", placeholder: translated("Folder path inside your home folder") });
    const exclude = h("input", { class: "field", placeholder: translated("Private, Templates") });
    const found = h("div");
    const find = () => run(async () => {
      const { vaults } = await read("vaults");
      found.replaceChildren(...vaults.map(vault => button(vault.name, () => {
        folder.value = vault.path;
        folder.dispatchEvent(new Event("input", { bubbles: true }));
        folder.focus();
      }, { title: vault.path })));
      return { kept: true, said: vaults.length ? translated("Choose a vault or enter a different folder.") : translated("No vaults found. Enter a folder of Markdown notes.") };
    });
    const fields = [
      h("label", { class: "panel-field" }, translated("Markdown folder"), folder),
      h("div", { class: "actions" }, button(translated("Find Obsidian vaults"), find), found),
      h("label", { class: "panel-field" }, translated("Leave out matching paths (comma separated)"), exclude),
    ];
    return libraryForm(translated("Send notes"), translated("Remove previously sent notes missing from this folder"), fields, (plan, replace) =>
      change("/api/app/push", { reader, app: "vault", folder: folder.value.trim(), plan, replace,
        exclude: exclude.value.split(",").map(value => value.trim()).filter(Boolean) }));
  }

  function newspaper(paper) {
    const [country, sections, order] = (paper.edition || "IN:top").split(":");
    const regions = language === "en" ? null : new Intl.DisplayNames(language, { type: "region" });
    const edition = select(translated("English edition"), country, paper.countries.map(([code, name]) => [code, regions?.of(code) ?? name]));
    // The reader and the feed know a section by its lowercase English name.
    const sectionName = section => language === "en" ? section
      : translated(section === "top" ? "Top stories" : section[0].toUpperCase() + section.slice(1));
    const topics = () => choices.map(field => field.value).filter(Boolean);
    const choices = [1, 2, 3].map((position, index) =>
      select(formatMessage("Section {0}", position), sections?.split(",")[index] || "",
        [["", translated("None")], ...paper.sections.map(section => [section, sectionName(section)])]));
    const coverage = h("input", { type: "checkbox", checked: order !== "feed" });
    const problem = h("div", { role: "alert" });
    return h("details", { class: "whole" }, h("summary", null, translated("The Cobalt Times")),
      h("p", null, translated("Choose one to three sections in reading order. Google News receives your country and sections. For personal, non-commercial use only.")),
      group(row(translated("English edition"), null, edition), row(translated("Sections"), null, choices),
        row(translated("Story order"), null, h("label", null, coverage, " ", translated("Prefer stories listed by more publishers")))),
      problem, button(translated("Use This Edition"), () => {
        const selected = topics();
        if (!selected.length || new Set(selected).size !== selected.length) {
          problem.textContent = translated("Choose at least one section and use each section only once.");
          return;
        }
        save("wallpaper.edition", edition.value + ":" + selected.join(",") + (coverage.checked ? "" : ":feed"));
      }));
  }

  // The session check can take much longer than the zone lookup. Keep
  // each control usable even when its neighbour is still waiting or failed.
  function generalSettings() {
    function settingRow(title, loadValue, render) {
      const holder = row(title);
      const update = data => holder.replaceChildren(...render(data).childNodes);
      async function refreshRow() {
        holder.replaceChildren(...row(title, translated("Checking…")).childNodes);
        try {
          update(await loadValue());
        } catch (error) {
          holder.replaceChildren(...row(title, error.message, button(translated("Retry"), refreshRow)).childNodes);
        }
      }
      refreshRow();
      return holder;
    }
    let zones;
    const zoneRow = settingRow(translated("Time zone"), async () => {
      const [status, list] = await Promise.all([read("timezone"), read("zones")]);
      zones = list.zones;
      return status;
    }, status => {
      const here = localZone(zones);
      const choose = next => run(async () => {
        const result = await change("/api/reader/change", { what: next ? "timezone.set" : "timezone.clear", reader, value: next });
        if (!result.now) return result;
        zoneRow.replaceChildren(...zoneControls(result.now).childNodes);
        return { kept: true, said: result.said || translated("Saved.") };
      });
      function zoneControls(current) {
        const chosen = current.zone?.id || "";
        return row(translated("Time zone"), null, select(translated("Time zone"), chosen,
          [["", translated("Not set")], ...zones.map(z => [z.id, zoneLabel(z)])], choose),
          here && here.id !== chosen && button(translated("Use this computer’s time zone"), () => choose(here.id)));
      }
      return zoneControls(status);
    });
    function wifiControls(data) {
      if (!data.supported) return row(translated("Keep Wi-Fi on"), translated("This reader does not support changing this setting."));
      const choices = [["true", translated("On")], ["false", translated("Off")]];
      if (data.on == null) choices.unshift(["", translated("Unknown")]);
      return row(translated("Keep Wi-Fi on"), data.pending_restart && translated("Restart your reader to finish."),
        select(translated("Keep Wi-Fi on"), String(data.on ?? ""), choices, value => {
          if (!value) return;
          run(async () => {
            const next = await change("/api/reader/wifi/set", { reader, on: value === "true" });
            wifiRow.replaceChildren(...wifiControls(next).childNodes);
            return { kept: true, said: translated("Saved.") };
          });
        }));
    }
    const wifiRow = settingRow(translated("Keep Wi-Fi on"), () =>
      ask(`/api/reader/wifi?reader=${encodeURIComponent(reader)}`, 90_000), wifiControls);
    return group(row(translated("Dictionaries"), translated("Install or remove dictionaries"), link(translated("Manage"), "settings/dictionaries")), zoneRow, wifiRow);
  }

  function sceneSettings() {
    const field = (label, attrs = {}) => h("input", { class: "field", required: true, "aria-label": label, placeholder: label, ...attrs });
    const lat = field(translated("Latitude"), { type: "number", min: -90, max: 90, step: "any" });
    const lon = field(translated("Longitude"), { type: "number", min: -180, max: 180, step: "any" });
    const city = field(translated("City"));
    const line = field(translated("Favourite line"), { maxLength: 120 });
    const clear = (key, label) => button(translated("Clear"), () => {
      if (confirm(formatMessage("Clear {0} on {1}?", label, reader))) save("wallpaper." + key, "clear");
    }, { "aria-label": formatMessage("Clear {0}", label) });
    const agenda = h("input", { type: "file", accept: ".tsv,.txt", hidden: true, onchange: () => {
      const file = agenda.files[0];
      agenda.value = "";
      if (!file) return;
      if (file.size > 65536 || !file.size) return feedback(translated("Choose a nonempty agenda up to 64 KiB."), true);
      if (!confirm(formatMessage("Replace the agenda on {0} with {1}?", reader, file.name))) return;
      run(async () => {
        const result = await upload("/api/panels/file?name=" + encodeURIComponent(file.name), file, () => feedback(translated("Uploading agenda…")));
        return change("/api/panels/run", { action: "wallpaper-agenda", reader, files: [result.upload] });
      });
    } });
    return h("details", { class: "whole" }, h("summary", null, translated("Weather, Reading Life and agenda")),
      h("p", { class: "quiet" }, translated("Weather sends these coordinates to Open-Meteo when the scene refreshes.")),
      h("div", { class: "panel-fields" }, lat, lon, city),
      h("div", { class: "actions" }, button(translated("Set weather location"), () => {
        if (![lat, lon, city].every(input => input.reportValidity())) return;
        save("wallpaper.location", [lat.value, lon.value, city.value.trim()].join(","));
      }), clear("location", translated("weather location"))),
      h("h3", null, translated("Reading Life")),
      h("div", { class: "actions" }, line, button(translated("Set favourite line"), () => {
        if (!line.reportValidity()) return;
        if (line.value.trim() === "clear") return feedback(translated("The word “clear” is reserved. Use Clear to remove the current line."), true);
        save("wallpaper.highlight", line.value.trim());
      }), clear("highlight", translated("favourite line"))),
      h("h3", null, translated("Agenda")),
      h("p", { class: "quiet" }, translated("Use a tab-separated text file with one event per line. Enter the local date (YYYY-MM-DD), time (HH:MM) and title.")),
      h("div", { class: "actions" }, agenda, button(translated("Choose agenda…"), () => agenda.click()), clear("agenda", translated("agenda"))));
  }

  // The pictures that come with Cobalt have names of ours. One the owner
  // sent keeps the name they gave it.
  const pictureTitle = p => p.name.startsWith("cobalt.") && p.title ? translated(p.title) : p.title || p.name;

  function display(data) {
    const paper = data.wallpaper;
    const pictures = paper.pictures;
    const current = pictures.find(p => p.name === paper.chosen);
    const collections = [false, true].map(dynamic => {
      const group = pictures.filter(p => Boolean(p.dynamic) === dynamic);
      return group.length > 0 && h("optgroup", { label: dynamic ? translated("Dynamic scenes") : translated("Static pictures") },
        group.map(p => h("option", { value: p.name, selected: p.name === paper.chosen }, pictureTitle(p))));
    });
    const wallpaper = h("select", { class: "field", "aria-label": translated("Wallpaper"),
      onchange: () => save("wallpaper.choose", wallpaper.value) }, collections);
    return [
      group(pick(translated("Appearance"), "sleep.appearance", data.appearance, [["light", translated("Light")], ["dark", translated("Dark")], ["auto", translated("Automatic")]]),
        pick(translated("Sleep after"), "sleep.after", data.after_minutes, data.after_choices.map(n => [n, formatMessage("{0} minutes", n)])),
        toggle(translated("Stay in Cobalt when asleep"), "sleep.stay", data.stay)),
      h("h3", null, translated("Sleep wallpaper")),
      group(row(translated("Wallpaper"), current?.hint && translated(current.hint), wallpaper),
        paper.mode && pick(translated("Refresh"), "wallpaper.mode", paper.mode, [["auto", translated("Desk mode on power")], ["battery", translated("Always save battery")]]),
        pick(translated("Scaling"), "wallpaper.border", paper.border ? "on" : "off", [["off", translated("Fill screen")], ["on", translated("Fit to screen")]]),
        pick(translated("Logo position"), "wallpaper.logo", paper.logo, [["top", translated("Top")], ["bottom", translated("Bottom")]])),
      paper.countries?.length > 0 && paper.sections?.length > 0 && newspaper(paper),
      h("div", { class: "pictures" }, pictures.filter(p => p.name.startsWith("cobalt.") || p.sent).map(p =>
        h("button", { type: "button", "aria-pressed": String(p.chosen), onclick: () => save("wallpaper.choose", p.name) },
          h("img", { src: "/api/reader/picture?" + new URLSearchParams({ name: p.name, reader }), loading: "lazy", alt: "" }), pictureTitle(p)))),
      group(pictures.filter(p => p.sent).map(p => row(pictureTitle(p), null,
        h("a", { class: "button", href: "/api/reader/picture?" + new URLSearchParams({ name: p.name, reader }), download: p.name }, translated("Save Copy")),
        button(translated("Remove…"), () => {
          if (confirm(formatMessage("Remove {0} from {1}?", pictureTitle(p), reader))) save("wallpaper.rm", p.name);
        })))),
      chooseFile("wallpaper", translated("Add wallpapers…"), "image/jpeg,image/png"),
      sceneSettings(),
    ];
  }

  function backupPanel(data) {
    const target = mounted ? { volume: mounted.volume } : { reader };
    const name = mounted ? mounted.model + " · " + mounted.volume : reader;
    const folder = h("input", { class: "field", placeholder: translated("Latest backup"), "aria-label": translated("Backup folder") });
    const plan = h("div", { class: "reference" });
    const restore = button(translated("Restore…"), () => {
      if (!confirm(formatMessage("Restore this backup to {0}? This replaces app data, accounts and settings. The current data will be backed up first.", name))) return;
      restore.hidden = true;
      run(() => change("/api/reader/restore", {
        ...target, folder: folder.value.trim(), action: "restore", confirmed: true,
      }));
    }, { hidden: true });
    const invalidate = () => { restore.hidden = true; plan.replaceChildren(); };
    folder.addEventListener("input", invalidate);
    const preview = button(translated("Preview Restore"), () => {
      invalidate();
      run(() => change("/api/reader/restore", { ...target, action: "preview", folder: folder.value.trim() }),
        true, translated("Review the planned changes before restoring."), done => {
          plan.textContent = done.text;
          restore.hidden = false;
        });
    });
    return [
      h("p", { class: "quiet" }, translated("The Books and Articles folders on your Kobo drive are outside this backup. Copy them separately.")),
      group(row(translated("Last backup"), data.taken ? new Date(data.taken).toLocaleString(language) : translated("No backup yet"),
        data.bytes ? fileSize(data.bytes) : null)),
      h("div", { class: "actions" },
        primary(translated("Back up now"), () => mounted
          ? run(() => change("/api/reader/backup", target))
          : helper("backup", { what: "reader" })),
        !mounted && button(translated("Repair reader"), () => {
          if (confirm(formatMessage("Back up and repair {0}?", reader))) helper("repair", { what: "reader" });
        })),
      h("h3", null, translated("Restore a backup")),
      h("p", { class: "quiet" }, translated("Close Cobalt on the Kobo. Leave the folder blank for the newest backup, or enter a backup folder inside your home folder.")),
      h("div", { class: "row" }, folder, preview), plan, restore,
    ];
  }

  function panel(data) {
    if (what === "sleep") return display(data);
    if (what === "dictionaries") {
      const file = h("input", { type: "file", accept: ".tsv,.zip", hidden: true, onchange: () => {
        const source = file.files[0];
        if (!source) return;
        run(async () => {
          const got = await upload(`/api/dictionaries/file?name=${encodeURIComponent(source.name)}`, source,
            sent => feedback(formatMessage("Uploading {0}", fileSize(sent))));
          return change("/api/dictionaries/install", { ...dictTarget, upload: got.upload });
        });
      } });
      return [h("p", { class: "quiet" }, formatMessage("{0} of {1} files · {2} used", data.files, data.most_files, fileSize(data.bytes))),
        group(data.dictionaries.map(item => row(item.name, fileSize(item.bytes), button(translated("Remove"), () => {
          if (confirm(formatMessage("Remove {0} from {1}?", item.name, mounted?.model ?? reader))) run(() => change("/api/dictionaries/remove", { ...dictTarget, name: item.name }, 250_000));
        })))),
        h("div", { class: "actions" }, file, primary(translated("Add dictionary"), () => file.click()), translated("Choose a .tsv or StarDict .zip file."))];
    }
    if (what === "updates") {
      // Fetching release notes is read-only. The separate action below
      // asks the Kobo to install a new release when it is idle.
      const notes = h("div", { class: "release-notes", role: "status" });
      const refreshNotes = async () => {
        notes.replaceChildren(translated("Checking for releases…"));
        try {
          const result = await read("notes");
          if (result.channel !== data.channel) throw new Error(translated("The update channel changed. Reopen Updates."));
          notes.replaceChildren(
            h("p", { class: "quiet" }, [result.installed, channelLabel(result.channel)].filter(Boolean).join(" · ")),
            ...result.releases.map(release => h("details", { class: "whole" },
              h("summary", null, release.version + " · " + release.published),
              h("div", { class: "reference" }, release.notes || translated("No release notes.")),
              release.url?.startsWith("https://") && h("a", { href: release.url, target: "_blank", rel: "noopener noreferrer" }, translated("Release page")))),
          );
          if (!result.releases.length) notes.append(result.installed ? translated("No newer releases.") : translated("Couldn’t determine the installed version."));
          if (result.can_update_now && result.releases.length) {
            notes.append(primary(translated("Check and Update…"), () => {
              if (confirm(formatMessage("Update {0} on the {1} channel? Your Kobo will download the update when idle and use it the next time Cobalt starts.", reader, channelLabel(data.channel)))) save("updates.now", "");
            }));
          } else if (result.releases.length) notes.append(translated("Check for updates in Settings → Software update on your Kobo."));
        } catch (error) {
          notes.replaceChildren(note(error.message, true), button(translated("Retry"), refreshNotes));
        }
      };
      refreshNotes();
      const channel = select(translated("Update channel"), data.channel, [["stable", translated("Stable")], ["beta", translated("Beta")]], next => {
        if (next === "beta" && !confirm(formatMessage("Switch {0} to beta updates? Beta releases can contain bugs. Switching back keeps this version until a newer stable release is available.", reader))) {
          channel.value = data.channel;
          return;
        }
        save("updates.channel", next);
      });
      return [group(
        row(translated("Update channel"), null, channel),
        toggle(translated("Update Cobalt automatically"), "updates.cobalt", data.cobalt),
        toggle(translated("Update apps automatically"), "updates.apps", data.apps)),
        h("h3", null, translated("Release Notes")), notes];
    }
    if (what === "lastbackup") return backupPanel(data);
    if (what === "timezone") return [generalSettings()];
    if (what === "flashcards") return ankiPanel(reader);
    if (what === "birds") {
      if (ui.computer.os === "windows") {
        return [note(translated("Live listening requires macOS or Linux. Send a saved sighting with its picture below."))];
      }
      const source = h("input", { class: "field", type: "url", required: true, placeholder: "http://localhost:8080",
        "aria-label": translated("Birds station URL"), value: data.source ?? "" });
      const last = data.delivered_at && new Date(data.delivered_at * 1000).toLocaleString(language);
      return [group(
        row(translated("Birds listener"), data.cause || (last ? formatMessage("Last sent {0}", last) : data.state), button(translated("Refresh"), openPanel)),
        row(translated("Station URL"), data.running ? data.source : translated("Enter the HTTP address of your station."),
          data.running ? button(translated("Stop"), () => helper("stop")) :
            [source, primary(translated("Listen"), () => {
              if (source.reportValidity()) helper("listen", { source: source.value });
            })]))];
    }
    if (what === "sidekick") {
      const unmanaged = data.running && data.managed === false;
      const missing = [!data.browse?.node && "Node.js", !data.browse?.chromium && translated("a Chromium browser")].filter(Boolean);
      return [group(
        row(translated("Sidekick helper"), data.running ? (data.watching ? translated("Reader connected") : translated("Running")) : translated("Stopped"),
          button(translated("Refresh"), openPanel),
          !data.running ? primary(translated("Start"), () => helper("run")) : !unmanaged && button(translated("Stop"), () => {
            if (confirm(translated("Stop Sidekick on this computer? Paired readers will disconnect."))) helper("stop");
          })),
        unmanaged && row(translated("Managed elsewhere"), translated("Stop the helper where it was started.")),
        row(translated("Reader pairing"), translated("Connect Sidekick, Deck, Books, Paperterm and Browse to this computer."), button(translated("Pair"), () => {
          if (confirm(formatMessage("Use this computer for Sidekick, Deck, Books, Paperterm and Browse on {0}?", reader))) helper("pair");
        })),
        data.browse && row(translated("Browse rendering"), !data.browse.on ? translated("Off") : missing.length ? missing.length > 1 ? translated("Install Node.js and a Chromium browser to render web pages.")
          : formatMessage("Install {0} to render web pages.", missing[0]) : translated("On")),
        data.running && row(translated("Check the connection"), translated("Open Sidekick on your paired Kobo."), button(translated("Send test question"), () => helper("test"))),
        ui.computer.os === "windows" && row(translated("At login"), translated("Enable Start at login in Service to keep pairing checks running.")))];
    }
    if (what === "paperterm") {
      const ready = data.paired && data.reaches;
      const sharing = data.listener?.stream;
      const paired = (data.paired_hosts ?? []).join(", ");
      const busy = data.listener && !sharing;
      const command = "kobo stream terminal";
      return [group(
        row(translated("Pairing"), ready ? translated("Paired") : data.paired ? translated("Address changed. Pair again to reconnect.") : translated("Not paired"),
          button(translated("Refresh"), openPanel), button(data.paired ? translated("Pair again") : translated("Pair"), () => {
            if (confirm(formatMessage("Pair Paperterm on {0} with this computer?", reader))) helper("pair");
          })),
        paired && row(translated("Paired addresses"), paired),
        data.address && row(translated("Current address"), data.address),
        row(formatMessage("Port {0}", data.port), sharing ? translated("Streaming") : busy ? translated("Port in use. Close the previous session or the app using this port, then refresh.") : translated("Available"),
          sharing && ui.computer.os !== "windows" && button(translated("Stop stream"), () => {
            if (confirm(translated("End the current Paperterm session?"))) helper("stop");
          }))),
        ready && !data.listener && h("div", { class: "actions" }, h("code", null, command), copyButton(command)),
        h("p", { class: "quiet" }, ready && !data.listener ?
          translated("Run the command in your terminal, then open Paperterm on your paired Kobo. Anyone using that reader can control this terminal.") :
          ready ? translated("Keep this computer awake while sharing.") : translated("Pair your reader before sharing a terminal.")),
        h("p", { class: "quiet" }, translated("Press Ctrl+] in the terminal to stop sharing."))];
    }
    const folder = h("input", { class: "field", placeholder: translated("Folder path inside your home folder"), "aria-label": translated("Folder path") });
    if (what === "sync") {
      const which = select(translated("Sync folder"), "vault", [["vault", translated("Vault")], ["frame", translated("Frame")], ["books", translated("Books")], ["out", translated("Out")]]);
      folder.required = true;
      const example = ui.computer.os === "windows" ? "C:\\Users\\You\\Books" : ui.computer.os === "macos" ? "/Users/you/Books" : "/home/you/Books";
      folder.placeholder = example;
      return [group(
        row(translated("Folder sync"), data.running ? translated("Running") : data.set_up === false ? translated("Not set up") : translated("Stopped"),
          button(translated("Refresh"), openPanel),
          data.running ? [button(translated("Pause"), () => helper("pause")), button(translated("Resume"), () => helper("resume")), button(translated("Stop"), () => helper("stop"))]
            : data.set_up !== false && button(translated("Start"), () => helper("run"))),
        (data.folders ?? []).map(f => row(f.path, [f.state, f.direction, f.errors > 0 && formatMessage("{0} errors", f.errors)].filter(Boolean).join(" · ")))),
        h("p", { class: "quiet" }, data.running ? translated("Stop Sync before linking another folder.") :
          translated("Use a folder under your home directory. Sync requires Syncthing on this computer.")),
        !data.running && h("div", { class: "actions" }, folder, which, primary(translated("Set up sync"), () => {
          if (folder.reportValidity() && confirm(formatMessage("Link {0} to Sync on {1}?", folder.value, reader))) helper("setup", { folder: folder.value, which: which.value });
        }))];
    }
    const items = data.photos || data.scores || data.notes || [];
    const photos = what === "frame";
    const checked = new Set();
    const clear = button(translated("Deselect all"), () => {
      for (const box of list.querySelectorAll("input:checked")) box.checked = false;
      checked.clear();
      selectionChanged();
    }, { hidden: true });
    function selectionChanged() {
      clear.hidden = !checked.size;
      remove.disabled = !checked.size;
      remove.textContent = checked.size ? formatMessage("Remove selected ({0})", checked.size) : translated("Remove selected");
    }
    const remove = button(translated("Remove selected"), () => {
      if (confirm(formatMessage("Remove {0} selected photos from {1}?", checked.size, reader))) save("frame.rm", [...checked].join(","));
    }, { disabled: true });
    const list = group(items.map(item => {
        const name = item.title || item.name || item.path || item.id;
        return row(name, item.album || (item.pages ? formatMessage("{0} pages", item.pages) : item.synced ? translated("Synced") : null),
          photos && items.length > 1 && h("input", { type: "checkbox", "aria-label": formatMessage("Select {0}", name), onchange: event => {
            if (event.target.checked) checked.add(item.id);
            else checked.delete(item.id);
            selectionChanged();
          } }),
          !item.synced && button(translated("Remove"), () => {
            if (confirm(formatMessage("Remove {0} from {1}?", name, reader))) save(`${what}.rm`, item.id);
          }, { "aria-label": formatMessage("Remove {0}", name) }));
      }));
    return [
      h("div", { class: "actions" }, h("h3", null, formatMessage("On {0} · {1}", reader, items.length)), photos && items.length > 1 && [clear, remove]),
      list,
    ];
  }

  const ui = { h, translated, formatMessage, shape, button, primary, select, reader, desk, change, upload, feedback, run, openPanel, volumes:view.state.readers, computer: view.state.computer };
  async function load(result = "", failed = false, updated = null) {
    try {
      if (service) {
        const update = view.state.computer.update;
        const send = await ask("/api/send");
        const state = view.state.daemon ? await change("/api/service", { action: "status" }) : null;
        content.replaceChildren(group(
          row("Cobalt", state ? formatMessage("Running in the background · PID {0}", state.pid) : translated("Running in this window"), state && button(translated("Stop service"), async () => {
            if (!confirm(translated("Stop Cobalt after current work finishes? Background delivery by this service will stop."))) return;
            try {
              await change("/api/service", { action: "stop" });
              lose("stopping");
            } catch (error) { feedback(error.message, true); }
          })),
          state && row(translated("Start at login"), translated("Run the web service without opening a tab."), select(translated("Start at login"), state.login ? "on" : "off",
            [["on", translated("On")], ["off", translated("Off")]], next => run(() => change("/api/service", { action: next === "on" ? "enable" : "disable" })))),
          row(translated("Compatibility"), translated("Check the installed components and versions."),
            button(translated("Show versions"), () => run(() => change("/api/panels/run", { action: "version-full" }), true))),
          row(translated("Command reference"), translated("Search commands available in this version of kobo."),button(translated("Browse commands"),async () => {
            try {
              const {reference} = await ask("/api/commands");
              const output = h("pre",{class:"reference"},reference);
              const query = h("input",{type:"search",class:"field",placeholder:translated("Search commands"),"aria-label":translated("Search commands"),
                oninput: () => {
                  const term = query.value.toLowerCase().trim();
                  output.textContent = term ? reference.split(/\n(?=  \S)/).filter(block => block.toLowerCase().includes(term)).join("\n") || translated("No matching commands.") : reference;
                }});
              message.replaceChildren(h("div",{class:"row"},query,button(translated("Close"),() => feedback(""))),output);
              query.focus();
            } catch (error) { feedback(error.message,true); }
          })),
          row(translated("Diagnostics"), translated("Show a local report for troubleshooting."), button(translated("View report"),async () => {
            try {
              const {text} = await ask("/api/report");
              message.replaceChildren(button(translated("Close"),() => feedback("")),h("pre",{class:"reference"},text));
            } catch (error) { feedback(error.message,true); }
          })),
          row(translated("Companion version"), [view.state.computer.kobo, channelLabel(update?.channel)].filter(Boolean).join(" · ")),
          !update ? row(translated("Updates"), translated("This build cannot update itself. Use the installer or rebuild from source."),
            guide(translated("Installation guide"), "INSTALL.md#updating"))
            : update.running ? row(translated("Updates"), translated("Updates stay on the installed channel."), button(translated("Update…"), () => {
                const target = update.app ? translated("the CLI and Mac app") : translated("the CLI");
                if (confirm(formatMessage("Update {0} on this computer from the {1} channel? Reopen the service after updating.", target, channelLabel(update.channel)))) run(() => change("/api/update"));
              }))
            : row(translated("Update installed"), formatMessage("Reopen Cobalt to use version {0}.", update.installed)),
          row(translated("File Tools"), translated("Check dictionaries and save articles as EPUB files."), link(translated("Open"), "tools/files")),
          row(translated("File delivery"), formatMessage("{0} waiting", send.waiting.length), link(translated("Transfers"), "send")),
          row(translated("Sidekick"), send.helper?.said || translated("Checks pairing while Cobalt runs."),
            h("a", { href: "#tools", class: "button", onclick: () => { desk.tool = "sidekick"; } }, translated("Manage"))),

          row(translated("Folder sync and Birds"), translated("Manage listeners and shared folders."), h("a", { href: "#tools", class: "button", onclick: () => { desk.tool = "sync"; } }, translated("Reader tools")))),
          h("p", { class: "quiet service-note" }, translated("Only this computer can open the dashboard. To reopen it, run"), " ", h("code", null, "kobo daemon open"), "."));
      } else if (spec) {
        const definitions = availableTasks(spec, reader);
        if (!reader && !spec.local && !definitions?.length) {
          content.replaceChildren(h("p",null,translated("Set up a Kobo to use these controls.")));
        } else if (what === "deck") {
          content.replaceChildren(deckPanel(ui,await change("/api/deck",{action:"show"})));
        } else if (what === "accounts") {
          const accounts = desk.accounts.length ? desk.accounts : await loadAccounts();
          content.replaceChildren(accountsPanel(ui,accounts));
        } else {
          const live = h("div");
          content.replaceChildren(live);
          if (definitions?.length) {
            const tasks = renderTasks(ui, definitions);
            content.append(what === "flashcards" && reader ? h("details",{class:"whole"},h("summary",null,translated("Collection tools")),tasks) : tasks);
          }
          if (what === "musicstand") {
            const status = h("p", { class: "quiet", role: "status" }, translated("Checking transcription models…"));
            const install = band => {
              const message = band
                ? translated("Install whole-band transcription? It needs about 740 MB plus the base models and another 120 MB at first use. Some training data was for non-commercial use only.")
                : translated("Install the transcription models for one instrument or voice? This downloads about 360 MB.");
              if (confirm(message)) helper("models", { band });
            };
            content.append(status, h("div", { class: "actions" },
              button(translated("Install models"), () => install(false)),
              button(translated("Install band model"), () => install(true)),
              button(translated("Remove models"), () => { if (confirm(translated("Remove the transcription models?"))) helper("remove-models"); })));
            read("scoremodels").then(models => {
              status.textContent = models.band ? translated("Solo and band models installed.") :
                models.solo ? translated("Solo model installed.") : translated("Install models to make a score. This requires Python 3.10 or later, or uv.");
            }).catch(error => { status.textContent = error.message; });
          }
          if (!reader) {
            feedback(result, failed);
            return;
          }
          if (["frame", "musicstand", "vault"].includes(what)) {
            // Sending can queue while the Kobo sleeps. Keep the selection
            // available even when asking for the current shelf takes time.
            const pickFiles = what === "vault" ? vaultForm() :
              what === "frame" ? chooseFile(what, translated("Choose photos…"), "image/jpeg,image/png,image/gif,image/webp") :
                chooseFile(what, translated("Choose sheet music…"), "application/pdf,image/jpeg,image/png");
            live.before(pickFiles);
            const refreshShelf = async () => {
              live.replaceChildren(h("p", { class: "quiet" }, formatMessage("Checking {0}…", reader)));
              try {
                const data = updated ?? await read(what);
                live.replaceChildren(...panel(data));
              } catch (error) {
                live.replaceChildren(note(error.message, true),
                  h("p", { class: "quiet" }, translated("If the reader is asleep, new items can wait for it. Previews need a connection.")),
                  button(translated("Retry"), refreshShelf));
              }
            };
            refreshShelf();
          } else if (spec.read || what === "flashcards") {
            try {
              const data = spec.read ? await read(what) : {};
              live.replaceChildren(...panel(data).filter(Boolean));
            } catch (error) {
              live.replaceChildren(note(error.message,true),button(translated("Retry"),openPanel));
            }
          }
        }
      } else {
        let data;
        if (what === "lastbackup" && mounted) {
          // Backups are discovered on the computer. A completed job may
          // have changed the latest backup since this panel was opened.
          if (result) await refresh();
          const current = view.state.readers.find(item => item.volume === mounted.volume);
          if (!current) throw new Error(translated("That USB reader is no longer connected."));
          data = current.backup ?? {};
        } else if (what === "dictionaries") data = await ask(`/api/dictionaries?${new URLSearchParams(dictTarget)}`, 100_000);
        else if (what === "timezone") data = null;
        else data = updated ?? await read(what);
        content.replaceChildren(...panel(data).filter(Boolean));
      }
      feedback(result, failed);
    } catch (error) {
      feedback(error.message, true);
      content.replaceChildren(button(translated("Try again"), () => openPanel()));
    }
  }
  feedback(service ? translated("Checking the service…") : formatMessage("Reading from {0}…", reader));
  load();
}

// The Reader place.

const slots = Object.fromEntries(PLACES.map(place => [place, document.querySelector(`#place-${place} [data-body]`)]));
const DONE = {
  "Installing Cobalt": translated("Cobalt is installed."),
  "Installing Cobalt again": translated("Cobalt is installed again."),
  "Updating Cobalt": translated("Cobalt is updated."),
  "Removing Cobalt": translated("Cobalt is removed."),
};

function drawReader() {
  const local = view.reader;
  updateReaderLabel();
  const slot = slots.reader;
  if (local.job && isArrival(local.job)) return slot.replaceChildren(...arrivalView(local.job).flat().filter(Boolean));
  if (local.job) {
    const back = () => { local.job = null; local.error = ""; drawReader(); refresh(); };
    // A reader still mounted after a finished job has not seen what was
    // written to it, and pulling the cable now can lose the end of it.
    const reader = view.state?.readers.find(found => found.volume === local.job.volume);
    const extra = reader && h("div", { class: "note" },
      h("p", null, translated("The reader is still connected. Eject it before you unplug it."), " ",
        view.state.computer.ejects && plain(translated("Eject it now"), () => eject(reader))));
    return slot.replaceChildren(...jobView(local.job, {
      done: local.job.check ? formatMessage("{0} is reachable.", local.job.check) : DONE[local.job.title] ?? translated("Done."),
      waiting: local.job.check ? translated("Waiting for the reader to answer.") : translated("Leave the reader plugged in."),
      extra,
      after: afterFailure(local.job, view.state, formatMessage),
      back,
      again: local.job.again,
    }).filter(Boolean));
  }
  if (!view.state) return slot.replaceChildren(h("p", { class: "quiet" }, translated("Looking for a reader.")));
  const chosen = chosenReader(view.state.readers, view.volume);
  if (chosen.kind === "none") return slot.replaceChildren(...awayView());
  if (chosen.kind === "several") return slot.replaceChildren(...severalReaders(chosen.readers));
  if (local.repair?.volume === chosen.reader.volume) {
    const { model, volume, repair } = chosen.reader;
    const plan = local.repair;
    return slot.replaceChildren(h("h2", null, formatMessage("Repair {0}?", model)), h("p", { class: "quiet" }, volume),
      said(plan.found.join("\n")), said(plan.lines.join("\n")),
      h("div", { class: "actions" },
        primary(translated("Back up and repair"), () => { local.repair = null; startReader("/api/reader/repair", volume); },
          { disabled: chosen.reader.writable === false || !repair.some(item => item.fixable) }),
        button(translated("Cancel"), () => { local.repair = null; drawReader(); })));
  }
  local.repair = null;
  if (local.plan?.volume === chosen.reader.volume) return slot.replaceChildren(...planView(chosen.reader, local.plan).filter(Boolean));
  local.plan = null;
  slot.replaceChildren(...oneReader(chosen).filter(Boolean));
}

function networkPairing() {
  const name = h("input", { class: "field", required: true, maxLength: 40, placeholder: translated("Reader name") });
  const address = h("input", { class: "field", required: true, placeholder: "192.168.1.10", autoComplete: "off" });
  const error = h("div", { role: "alert" });
  const submit = h("button", { class: "button primary", type: "submit" }, translated("Save Reader…"));
  const form = h("form", { class: "workbench" },
    h("p", null, translated("Use a Kobo already set up for access from this computer. Find its address in Wi-Fi settings on the reader.")),
    h("div", { class: "panel-fields" },
      h("label", { class: "panel-field" }, translated("Reader name"), name),
      h("label", { class: "panel-field" }, translated("Wi-Fi or Tailscale IPv4 address"), address)), submit, error);
  form.addEventListener("submit", async event => {
    event.preventDefault();
    const pair = { name: name.value.trim(), address: address.value.trim(), confirmed: true };
    if (!confirm(formatMessage("Save {0} as “{1}”? Confirm the address on your Kobo first. This trusts the reader’s current SSH key and can replace its saved name and key.", pair.address, pair.name))) return;
    submit.disabled = true;
    try {
      const { job } = await change("/api/readers/pair", pair);
      view.reader.job = follow(job, drawReader, async result => {
        if (result.ok) {
          view.reader.adding = false;
          await refresh();
          setSelected(pair.name);
        }
      });
      drawReader();
    } catch (problem) {
      error.replaceChildren(note(problem.message, true));
      submit.disabled = false;
    }
  });
  return h("details", { class: "whole" }, h("summary", null, translated("Already set up? Add a reader by address")), form);
}

const guide = (text, page) => h("a", {
  class: "button", href: "https://github.com/BandarLabs/Cobalt/blob/main/docs/" + page,
  target: "_blank", rel: "noopener noreferrer",
}, text);

function setupOptions(reader) {
  const computer = view.state.computer;
  if (reader && !reader.supported) {
    return group(row(translated("Check compatibility"), translated("Check the model and firmware before trying another installation method. The browser installer has the same device requirements."),
      guide(translated("Supported readers"), "DEVICES.md#device-support-matrix")));
  }
  if (reader?.writable === false) {
    return group(row(translated("Troubleshoot USB"), translated("Check that you can write to the Kobo drive before trying setup again."),
      guide(translated("USB help"), "INSTALL.md#if-something-goes-wrong")));
  }
  if (computer.release || reader?.saved_as) return null;
  const windows = computer.os === "windows";
  return group(
    !reader?.cobalt && row(translated("Install on the Kobo"), translated("This copy of the companion has no device installer. Open the browser installer in Chrome, Edge or Opera on a computer with USB access."),
      h("a", { class: "button primary", href: "https://bandarlabs.github.io/Cobalt/install/", target: "_blank", rel: "noopener noreferrer" }, translated("Open browser installer"))),
    row(translated("Link this computer"), windows
      ? translated("After browser installation, use the Windows setup helper with the stable Windows CLI to link this computer.")
      : translated("Use the full Mac or Linux installation to link this computer over USB. Installing in the browser alone does not set up wireless access."),
      windows ? guide(translated("Windows setup instructions"), "WINDOWS.md#link-a-kobo-installed-from-the-browser")
        : guide(translated("Mac and Linux setup"), "INSTALL.md#option-2-install-from-a-terminal")));
}

function noReader() {
  const missing = absence(view.state);
  const mac = view.state.computer.os === "macos";
  if (missing.kind === "blocked") {
    return [
      h("h2", null, translated("This computer is not letting Cobalt read the reader.")),
      !mac && h("p", { class: "reading" }, translated("Check that your account may open the Kobo’s drive, then unplug it and plug it in again.")),
      !mac && guide(translated("USB help"), "INSTALL.md#if-something-goes-wrong"),
      mac && h("ol", { class: "steps reading" },
        h("li", null, translated("Open System Settings, then Privacy & Security, then Files and Folders.")),
        h("li", null, translated("Find the terminal app you ran kobo ui from and turn on Removable Volumes.")),
        h("li", null, translated("Unplug the reader, plug it in again and tap Connect."))),
    ].filter(Boolean);
  }
  if (missing.kind === "unconnected") {
    // How long it has been on the cable without connecting decides what is
    // said, so the page is drawn again when that changes.
    const local = view.reader;
    local.unconnectedSince ??= Date.now();
    const waited = Date.now() - local.unconnectedSince;
    if (waited < CONNECT_PATIENCE) setTimeout(drawReader, CONNECT_PATIENCE - waited + 50);
    const advice = connecting(waited);
    return [
      h("h2", null, translated(advice.title)),
      advice.causes.length > 0 && h("ul", { class: "reading causes" }, advice.causes.map(cause => h("li", null, translated(cause)))),
    ].filter(Boolean);
  }
  view.reader.unconnectedSince = null;
  return [
    note(view.reader.notice),
    h("div", { class: "hero" }, cover(), h("div", null,
      h("div", { class: "signal", role: "status" }, view.state.computer.release ? translated("Waiting for USB") : translated("Setup options")),
      h("h2", null, translated("Set up your Kobo")),
      h("p", null, view.state.computer.release
        ? translated("Plug in your Kobo with a USB data cable and tap Connect on its screen.")
        : translated("Choose how to install Cobalt or connect a Kobo already set up for this computer.")))),
    setupOptions(),
    networkPairing(),
    view.state.computer.release && h("h3", null, translated("Next steps")),
    view.state.computer.release && group(row(translated("Review the installation"), translated("Check your model and firmware before you install.")),
      row(translated("Pair over Wi-Fi"), translated("Follow the instructions here after your Kobo restarts."))),
  ].filter(Boolean);
}

function severalReaders(readers) {
  return [
    h("h2", null, formatMessage("{0} readers are connected.", readers.length)),
    h("ul", { class: "entries" }, readers.map(reader =>
      h("li", null,
        h("div", null, h("span", { class: "name" }, reader.model), h("span", { class: "version" }, translated("Firmware") + " " + reader.firmware)),
        h("p", { class: "about path" }, pathText(reader.volume)),
        h("div", { class: "does" }, button(translated("Choose"), () => { view.volume = reader.volume; view.apps.target = null; view.reader.notice = ""; drawReader(); drawApps(); }))))),
  ];
}

// One reader: its name, what is true of it as a table, and what can be done.
// A sentence appears only when it is the reason something cannot be done,
// or the code's own account of what untested means for this reader.
function oneReader({ reader, among }) {
  const computer = view.state.computer;
  const local = view.reader;
  const standing = readerStanding(reader, computer, formatMessage);
  const cobalt = reader.cobalt ? formatMessage("{0}, {1} channel", reader.cobalt.cobalt_version, channelLabel(reader.cobalt.channel)) : translated("Not installed");
  const plan = undo => openPlan(reader, undo);
  const locked = reader.writable === false;
  // A reader with Cobalt that this computer never saved is linked by the
  // same install, which is what gives this computer its way in.
  const linking = needsLinking(reader) && standing.repair && !locked;
  return [
    h("h2", null, reader.model),
    h("dl", { class: "facts" },
      h("dt", null, translated("Firmware")), h("dd", null, reader.firmware),
      h("dt", null, "Cobalt"), h("dd", null, cobalt),
      computer.release && [h("dt", null, translated("This computer has")), h("dd", null, `Cobalt ${computer.release}`)],
      Number.isFinite(reader.free_bytes) && [h("dt", null, translated("Free space")), h("dd", null, fileSize(reader.free_bytes))],
      reader.saved_as && [h("dt", null, translated("Saved as")), h("dd", null, reader.saved_as)]),
    note(standing.reason, !reader.supported || Boolean(reader.cobalt_problem)),
    setupOptions(reader),
    linking && note(translated("This computer has not been set up to send to this Kobo.")),
    standing.primary && !locked && note(sentence(reader.untested)),
    locked && note(translated("This reader's storage is mounted read-only, so nothing can be written to it. Eject it, unplug it, restart the reader and connect it again."), true),
    !locked && standing.primary === "install" && h("p", { class: "reading" },
      translated("Keep the Kobo connected. You’ll see what will change before you confirm installation.")),
    note(local.error, true),
    h("div", { class: "actions" },
      !locked && standing.primary === "install" && primary(translated("Review installation"), () => plan(false)),
      !locked && standing.primary === "update" && primary(formatMessage("Update to {0}", computer.release), () => plan(false)),
      linking && primary(translated("Link this computer"), () => plan(false)),
      !locked && standing.repair && !linking && button(translated("Install again"), () => plan(false)),
      !locked && standing.removable && button(translated("Remove Cobalt"), () => plan(true)),
      computer.ejects && button(translated("Eject"), () => eject(reader))),
    reader.cobalt && group(
      row(translated("Dictionaries"), translated("Manage dictionaries over USB"), h("a", {
        href: "#settings/dictionaries", class: "button", onclick: () => { desk.volume = reader.volume; },
      }, translated("Manage"))),
      row(translated("Backup"), reader.backup ? new Date(reader.backup.taken).toLocaleString(language) : translated("No backup yet"),
        button(translated("Back Up Now"), () => startReader("/api/reader/backup", reader.volume)),
        !locked && h("a", { href: "#settings/lastbackup", class: "button", onclick: () => { desk.volume = reader.volume; } }, translated("Restore…")))),
    reader.repair?.length > 0 && group(row(translated("Repair"), reader.repair.map(item => item.text).join(" "),
      reader.repair.some(item => item.fixable) && button(translated("Review Repair…"), async () => {
        local.error = "";
        try {
          const plan = await ask("/api/repair?volume=" + encodeURIComponent(reader.volume));
          local.repair = { ...plan, volume: reader.volume };
        } catch (error) { local.error = error.message; }
        drawReader();
      }, { disabled: locked }))),
    (reader.cobalt || among) && h("p", { class: "after" },
      reader.cobalt && h("a", { href: "#apps" }, translated("The apps on this reader")),
      among && plain(translated("Choose another reader"), () => { view.volume = null; view.apps.target = null; drawReader(); drawApps(); })),
  ];
}

async function openPlan(reader, undo) {
  const local = view.reader;
  local.error = "";
  try {
    const plan = await ask(`/api/plan?volume=${encodeURIComponent(reader.volume)}${undo ? "&undo=1" : ""}`);
    local.plan = { ...plan, volume: reader.volume };
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
}

function planView(reader, plan) {
  const local = view.reader;
  const release = view.state.computer.release;
  const verb = plan.undo ? translated("Remove Cobalt") : needsLinking(reader) && reader.standing === "current" ? translated("Link this computer") : reader.cobalt ? formatMessage("Update to {0}", release) : formatMessage("Install Cobalt {0}", release);
  const path = plan.undo ? "/api/reader/remove" : "/api/reader/install";
  return [
    h("h2", null, plan.undo ? translated("What removing Cobalt changes") : formatMessage("What installing Cobalt {0} changes", release)),
    h("p", { class: "quiet" }, reader.model),
    h("ul", { class: "reading causes" }, plainPlan(reader, view.state.computer, plan.undo).map(line => h("li", null, translated(line)))),
    note(sentence(plan.untested)),
    h("details", { class: "whole" }, h("summary", null, translated("Exactly what changes")),
      h("ol", { class: "plan" }, plan.lines.map(line => h("li", null, planStep(line))))),
    note(local.error, true),
    h("div", { class: "actions" }, primary(verb, () => startReader(path, reader.volume)), button(translated("Cancel"), () => { local.plan = null; local.error = ""; drawReader(); })),
  ];
}

async function startReader(path, volume) {
  const local = view.reader;
  local.error = "";
  try {
    const { job } = await change(path, { volume });
    local.plan = null;
    local.notice = "";
    local.sought = false;
    local.corner = view.state?.readers.find(reader => reader.volume === volume)?.menu_corner ?? null;
    local.job = follow(job, drawReader, refresh);
    local.job.volume = volume;
    // Known to be an install before its first report says so, so the page
    // goes straight to its steps.
    if (path === "/api/reader/install") local.job.setup = { stage: "writing", notes: [] };
    local.job.again = () => { local.job = null; startReader(path, volume); };
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
}

async function eject(reader) {
  const local = view.reader;
  local.error = "";
  try {
    await change("/api/reader/eject", { volume: reader.volume });
    local.notice = formatMessage("The {0} is ejected and can be unplugged.", reader.model);
    view.apps.changed = false;
    await refresh();
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
  drawApps();
}

// The way in.
//
// A first reader is walked from the cable to the first thing sent to it,
// one step on the page at a time. Which step it is comes from path.mjs,
// which reads it from what the server reports, so a page closed half way
// opens again on the same step. The command's own account of what it did
// is kept, behind a disclosure, for whoever wants it.

const isArrival = job => Boolean(job.setup) || /^(Installing Cobalt|Installing Cobalt again|Updating Cobalt|Looking for the reader)$/.test(job.title ?? "");

// The four things an install does, each marked with how far it has got.
function advance(stage) {
  const SAID = { done: "Done", doing: "Working", yours: "Action", stopped: "Stopped", todo: "" };
  return h("ol", { class: "advance" }, installSteps(stage).map(step =>
    h("li", { class: step.state, "aria-current": step.state === "doing" || step.state === "yours" ? "step" : null },
      h("span", null, translated(step.text), SAID[step.state] && h("span", { class: "unseen" }, `, ${translated(SAID[step.state])}`)))));
}

async function startFind() {
  const local = view.reader;
  local.error = "";
  try {
    const { job } = await change("/api/reader/find", {});
    local.job = follow(job, drawReader, refresh);
    Object.assign(local.job, { title: "Looking for the reader", setup: { stage: "finding", waited: 0, limit: 300, notes: [] } });
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
}

// Ejects the reader an install has finished copying to, then looks for it.
async function ejectThenFind(volume) {
  const local = view.reader;
  local.error = "";
  try {
    await change("/api/reader/eject", { volume });
    await refresh();
    return startFind();
  } catch (error) {
    local.error = error.message;
  }
  drawReader();
}

function arrivalView(job) {
  const local = view.reader;
  const setup = job.setup ?? { stage: "writing" };
  const computer = view.state?.computer ?? {};
  // How long the page has been waiting to see the cable come out. It is
  // drawn again when that wait is up, in case nothing else changes.
  if (setup.stage === "finding") {
    if (!local.unplugSince) setTimeout(drawReader, UNPLUG_PATIENCE + 50);
    local.unplugSince ??= Date.now();
  } else {
    local.unplugSince = null;
  }
  const { scene, title: sourceTitle, plugged } = arrivalScene(job, view.state, local.unplugSince ? Date.now() - local.unplugSince : 0);
  const title = scene === "ready" && setup.saved_as ? formatMessage("{0} is ready.", "“" + setup.saved_as + "”")
    : scene === "failed" ? formatMessage("{0} did not finish.", jobLabel(job)) : translated(sourceTitle);
  const back = () => { local.job = null; local.error = ""; local.adding = false; drawReader(); refresh(); };
  const whole = job.text ? h("details", { class: "whole" }, h("summary", null, translated("Details")), said(job.text)) : null;
  const notes = (setup.notes ?? []).map(text => note(text));
  const lookAgain = h("div", { class: "actions" }, primary(translated("Scan again"), startFind), button(translated("Not now"), back));
  const steps = advance(setup.stage ?? "writing");

  if (scene === "failed") {
    const after = afterFailure(job, view.state, formatMessage);
    return [
      h("h2", null, title),
      note(whyFailed(job) || translated("It stopped without saying why."), true),
      after && h("p", { class: "reading" }, translated(after)),
      whole,
      h("div", { class: "actions" }, job.again && primary(translated("Try again"), job.again), button(translated("Back"), back)),
    ];
  }
  if (scene === "writing") {
    return [
      h("h2", null, title),
      h("div", { class: "working", role: "progressbar", "aria-label": title }),
      steps,
      h("p", { class: "quiet" }, job.title === "Looking for the reader" ? "" : `${translated(copying(Date.now() - job.started))} `, formatMessage("{0} so far.", elapsed(Date.now() - job.started))),
      whole,
    ];
  }
  if (scene === "eject") {
    // Ejected by hand, or by the system's own button: the reader going is
    // the thing to see, and the search starts by itself.
    const mounted = view.state?.readers.some(reader => reader.volume === job.volume);
    if (!mounted && !local.error && !local.sought) { local.sought = true; startFind(); }
    return [
      h("h2", null, title),
      notes,
      steps,
      note(local.error, true),
      computer.ejects
        ? h("div", { class: "actions" }, primary(translated("Eject"), () => ejectThenFind(job.volume)))
        : h("p", { class: "reading" }, translated("Eject it the way this computer ejects a USB drive. This page carries on when it has gone.")),
      whole,
    ];
  }
  if (scene === "unplug") return [h("h2", null, title), notes, steps, whole];
  if (scene === "on_kobo") {
    const search = looking(setup);
    return [
      h("h2", null, title),
      notes,
      h("ol", { class: "steps reading" }, onTheKobo(local.corner, plugged, formatMessage).map(step => h("li", null, translated(step)))),
      h("progress", { max: search.limit, value: search.waited, "aria-label": translated("Looking for the Kobo on Wi-Fi") }),
      h("p", { class: "quiet" }, formatMessage("Looking for it on Wi-Fi, {0}.", formatMessage("{0} of {1}", elapsed(search.waited * 1000), elapsed(search.limit * 1000)))),
      note(stillLooking(setup)),
      whole,
    ];
  }
  if (scene === "securing") return [h("h2", null, title), h("div", { class: "working", role: "progressbar", "aria-label": translated("Saving the Kobo") }), steps, whole];
  if (scene === "ready") {
    return [
      h("h2", null, title),
      notes,
      h("ul", { class: "entries next" }, NEXT_THINGS.map(thing =>
        h("li", null, h("div", null, h("a", { class: "name", href: thing.href, onclick: () => { local.job = null; } }, translated(thing.label)))))),
      h("div", { class: "actions" }, button(translated("Done"), back)),
      whole,
    ].flat();
  }
  if (scene === "not_found") {
    return [
      h("h2", null, title),
      notes,
      h("ul", { class: "reading causes" }, notFoundCauses(computer).map(cause => h("li", null, translated(cause)))),
      note(local.error, true),
      lookAgain,
      whole,
    ];
  }
  const what = scene === "several"
    ? translated("Give it a minute to settle on one, then scan again.")
    : translated("Join the Wi-Fi network the Kobo is on, then scan again.");
  return [h("h2", null, title), h("p", { class: "reading" }, what), note(local.error, true), lookAgain, whole];
}

// The Reader place with nothing plugged in and nothing going on: the way in
// for a first reader, the rest of the way for one that was set up and not
// found, or the readers this computer already knows.
function awayView() {
  const local = view.reader;
  const kind = withoutReader(view.state, local.adding);
  if (kind === "waiting") {
    return [
      note(local.notice),
      h("h2", null, translated("Finish on the Kobo.")),
      h("ol", { class: "steps reading" }, onTheKobo(local.corner, false, formatMessage).map(step => h("li", null, translated(step)))),
      note(local.error, true),
      h("div", { class: "actions" }, primary(translated("Look for it on Wi-Fi"), startFind)),
    ].filter(Boolean);
  }
  if (kind === "saved") {
    const act = async (path, body) => {
      local.error = "";
      try {
        await change(path, body);
        Object.assign(local, { renaming: null, forgetting: null });
        await refresh();
      } catch (error) {
        local.error = error.message;
      }
      drawReader();
    };
    return [
      note(local.notice),
      dashboard(),
      h("div", {class:"reader-heading"},h("h3", null, translated("Saved readers")),
        button(translated("+ Add reader"), () => { local.adding = true; drawReader(); })),
      note(local.error, true),
      h("ul", { class: "entries level" }, view.state.saved.map(reader => {
        if (local.renaming === reader.name) {
          const field = h("input", { class: "field", value: reader.name, maxLength: 40, "aria-label": formatMessage("A new name for {0}", reader.name) });
          return h("li", null,
            h("form", { class: "row", onsubmit: event => { event.preventDefault(); act("/api/readers/rename", { name: reader.name, to: field.value.trim() }); } },
              field, h("button", { type: "submit", class: "button primary" }, translated("Save"))),
            h("div", { class: "does" }, button(translated("Cancel"), () => { local.renaming = null; local.error = ""; drawReader(); })));
        }
        const asking = local.forgetting === reader.name;
        return h("li", null,
          h("div", {class:"row"}, symbol("reader"), h("span", { class: "name" }, reader.name)),
          asking && h("p", { class: "about" }, formatMessage("Forget “{0}”? Nothing on the Kobo changes.", reader.name)),
          h("div", { class: "does" }, asking
            ? [button(translated("Forget"), () => act("/api/readers/forget", { name: reader.name })), button(translated("Keep"), () => { local.forgetting = null; drawReader(); })]
            : [button(translated("Rename"), () => { Object.assign(local, { renaming: reader.name, forgetting: null, error: "" }); drawReader(); }),
               button(translated("Forget"), () => { Object.assign(local, { forgetting: reader.name, renaming: null, error: "" }); drawReader(); })]));
      })),

    ].filter(Boolean);
  }
  return [...noReader(), local.adding && h("p", { class: "after" }, plain(translated("Cancel"), () => { local.adding = false; drawReader(); }))].filter(Boolean);
}

// Pictures.
//
// Every picture comes from this server, which fetches it from the published
// site the first time and keeps it. A frame asks for its picture when it
// comes near the window, and three are asked for at a time, so that a store
// of forty apps does not queue forty requests in front of the one that says
// whether a reader was just plugged in. A frame is the reader's shape from
// the moment it is drawn, with or without its picture: empty while it
// waits, and marked with the app's initial when there is no picture to
// show. Nothing spins, because nothing here knows a picture is coming.

const pictures = { known: new Map(), waiting: [], going: 0 };
const shotAddress = name => `/api/shot?name=${encodeURIComponent(name)}`;

const nearWindow = new IntersectionObserver(entries => {
  for (const entry of entries) {
    if (!entry.isIntersecting) continue;
    nearWindow.unobserve(entry.target);
    pictures.waiting.push(entry.target);
  }
  fetchPictures();
}, { rootMargin: "300px" });

// A frame for one picture of an app, or for an app that has none.
//
// A frame on a shelf waits until it is near the window. One on an app's
// page is `eager`: there are a handful, they are what the page is for, and
// the ones further along the row would otherwise be found empty by
// whoever scrolls to them.
function shotFrame(shot, title, tag = "span", eager = false) {
  const frame = h(tag, { class: "shot" }, h("span", { class: "initial", "aria-hidden": "true" }, title.trim().charAt(0).toUpperCase()));
  if (!shot) {
    frame.classList.add("missing");
    return frame;
  }
  frame.dataset.shot = shot.name;
  frame.dataset.alt = storeCaption(shot.caption);
  if (pictures.known.get(shot.name)?.state === "here") settleFrame(frame);
  else if (eager) pictures.waiting.push(frame);
  else nearWindow.observe(frame);
  return frame;
}

// Draws a frame as what is now known of its picture.
function settleFrame(frame) {
  const record = pictures.known.get(frame.dataset.shot);
  if (record?.state === "here" && !frame.querySelector("img")) {
    frame.classList.remove("missing");
    frame.append(h("img", { src: shotAddress(frame.dataset.shot), alt: frame.dataset.alt, decoding: "async", draggable: false }));
  } else if (record?.state === "failed") {
    frame.classList.add("missing");
  }
}

function fetchPictures() {
  while (pictures.going < 3 && pictures.waiting.length > 0) {
    const frame = pictures.waiting.shift();
    if (!frame.isConnected) continue;
    const name = frame.dataset.shot;
    if (!pictureDue(pictures.known.get(name), Date.now())) {
      settleFrame(frame);
      continue;
    }
    pictures.going += 1;
    pictures.known.set(name, { state: "asked", at: Date.now() });
    const picture = new Image();
    const settle = state => {
      pictures.going -= 1;
      pictures.known.set(name, { state, at: Date.now() });
      // Every frame showing this picture, not only the one that asked.
      for (const shown of document.querySelectorAll(".shot[data-shot]")) {
        if (shown.dataset.shot === name) settleFrame(shown);
      }
      notePictures();
      fetchPictures();
    };
    picture.onload = () => settle("here");
    picture.onerror = () => settle("failed");
    picture.src = shotAddress(name);
  }
}

// Says once, where the pictures would be, that they could not be fetched:
// in the store when none has arrived and one has failed, which is a
// computer that is offline, and on an app's page when one of its own did.
function notePictures() {
  const states = [...pictures.known.values()].map(record => record.state);
  const none = states.includes("failed") && !states.includes("here");
  for (const line of document.querySelectorAll("[data-pictures]")) {
    const names = line.dataset.pictures.split(" ").filter(Boolean);
    line.hidden = names.length === 0 ? !none : !names.some(name => pictures.known.get(name)?.state === "failed");
  }
}

const pictureNote = names => h("p", { class: "quiet", hidden: true, "data-pictures": names.join(" ") }, translated("The pictures could not be fetched."));

// One picture at a time, at its full size, for reading what is on the
// screen in it. The arrow keys move through an app's pictures and stop at
// each end. What it is and the way out of it stay at the top while the
// picture scrolls under them, because a reader's screen at full size is
// taller than most windows.
const closer = { shots: [], title: "", index: 0 };
closer.frame = h("div", { class: "full" });
closer.scroll = h("div", { class: "scroll" }, closer.frame);
closer.caption = h("p", { class: "caption" });
closer.count = h("span", { class: "quiet count" });
closer.back = button(caption("Previous"), () => lookCloser(closer.index - 1));
closer.on = button(caption("Next"), () => lookCloser(closer.index + 1));
closer.close = button(caption("Close"), () => closer.dialog.close());
closer.dialog = h("dialog", { class: "closer" },
  h("div", { class: "head" },
    closer.caption,
    h("div", { class: "actions" }, closer.back, closer.count, closer.on, closer.close)),
  closer.scroll);
closer.dialog.addEventListener("keydown", event => {
  if (event.key === "ArrowLeft") lookCloser(closer.index - 1);
  if (event.key === "ArrowRight") lookCloser(closer.index + 1);
});
// A click outside the picture closes it, as a click on the dimmed page
// behind any sheet does.
closer.dialog.addEventListener("click", event => { if (event.target === closer.dialog) closer.dialog.close(); });
document.body.append(closer.dialog);

// How wide a picture is when each of its pixels is one of the screen's.
const fullWidth = shot => Math.round((shot.width || 1072) / (window.devicePixelRatio || 1));
// How wide an app's page draws its pictures: half the reader's panel, which
// is every pixel of it on a dense screen, and a quarter in a narrow window.
const shownWidth = () => (matchMedia("(max-width: 760px)").matches ? 268 : 536);

function lookCloser(index) {
  closer.index = galleryStep(index, 0, closer.shots.length);
  const shot = closer.shots[closer.index];
  closer.dialog.setAttribute("aria-label", formatMessage("{0}, picture {1} of {2}", closer.title, closer.index + 1, closer.shots.length));
  closer.frame.style.width = `${fullWidth(shot)}px`;
  closer.frame.replaceChildren(shotFrame(shot, closer.title, "span", true));
  closer.scroll.scrollTop = 0;
  fetchPictures();
  closer.caption.textContent = storeCaption(shot.caption);
  closer.count.textContent = formatMessage("{0} of {1}", closer.index + 1, closer.shots.length);
  closer.back.disabled = closer.index === 0;
  closer.on.disabled = closer.index === closer.shots.length - 1;
  closer.back.hidden = closer.on.hidden = closer.count.hidden = closer.shots.length < 2;
  if (!closer.dialog.open) closer.dialog.showModal();
}

// The Apps place.
//
// A store. With no reader it is still all there to read, from what the
// command was built with; a reader adds what it holds and what the signed
// catalog offers it today. The shelves are for looking and each app's page
// is where anything is done to it.

const appsTitle = document.getElementById("title-apps");
const appsBack = h("p", { class: "back", hidden: true }, h("a", { href: "#apps" }, caption("All apps")));
appsTitle.before(appsBack);

const search = h("input", {
  class: "field",
  type: "search",
  id: "find-app",
  autocomplete: "off",
  oninput: () => { view.apps.query = search.value; drawShelves(); },
});
captioned(search, "placeholder", "Search apps");
captioned(search, "aria-label", "Search apps");
const appsHead = h("div");
const scopeButtons = [["all", "All"], ["installed", "On Reader"], ["updates", "Updates"]]
  .map(([id, title]) => button(caption(title), () => {
    view.apps.scope = id;
    drawShelves();
  }, { "data-scope": id }));
const reloadApps = button(symbol("scan"), () => {
  loadStore();
  loadApps();
});
captioned(reloadApps, "title", "Refresh apps");
captioned(reloadApps, "aria-label", "Refresh apps");
const appsTools = h("div", { class: "toolbar" },
  captioned(h("div", { class: "scope", role: "group" }, scopeButtons), "aria-label", "Show apps"), reloadApps, search);
const appsBody = h("div");
slots.apps.append(appsHead, appsTools, appsBody);

// The reader the Apps place is about, when it is one with Cobalt on it.
function appsReader() {
  if (!view.state) return null;
  const targets = appTargets(view.state);
  if (view.apps.target) return targets.find(item => targetKey(item) === view.apps.target) ?? null;
  const chosen = chosenReader(view.state.readers, view.volume);
  if (chosen.kind === "none") return targets.find(item => item.wifi === selected()) ?? null;
  return chosen.kind === "one" && chosen.reader.cobalt ? chosen.reader : null;
}

function appsPicker(reader) {
  const targets = appTargets(view.state);
  const title = target => target.wifi
    ? target.wifi + " · " + (routeName(desk.found?.find(item => item.name === target.wifi)) || translated("Network"))
    : (target.saved_as || target.model) + " · USB · " + target.volume;
  if (targets.length < 2 && reader) return h("p", { class: "quiet" }, title(reader));
  if (!targets.length) return null;
  const options = targets.map(target => [targetKey(target), title(target)]);
  if (!reader) options.unshift(["", translated("Choose a reader")]);
  return select(translated("Manage apps on"), targetKey(reader), options, key => {
    const target = targets.find(item => targetKey(item) === key);
    if (!target) return;
    view.apps.target = key;
    if (target.volume) view.volume = target.volume;
    if (target.wifi || target.saved_as) setSelected(target.wifi || target.saved_as);
    else drawApps();
  });
}

function drawApps() {
  const local = view.apps;
  const reader = appsReader();
  const key = reader?.wifi ? `wifi:${reader.wifi}` : (reader ? `${reader.volume} ${reader.cobalt.cobalt_version}` : "");
  if (key !== local.key) {
    Object.assign(local, { key, installed: null, catalog: null, problem: "", removing: null, said: "", changed: false });
    if (reader && view.place === "apps") loadApps();
  }
  drawSidebar();
  const chosen = view.state ? chosenReader(view.state.readers, view.volume) : { kind: "none" };
  const busy = Boolean(local.job?.running);
  const needs = reader ? "" : local.target ? translated("The previous reader is unavailable. Choose a reader to continue.") : translated(installingNeeds(chosen, view.state));
  reloadApps.disabled = busy || local.loading;
  appsHead.replaceChildren(...[
    appsPicker(reader),
    needs && h("p", { class: "quiet" }, needs),
    !view.app && pictureNote([]),
    local.job && h("div", { class: "strip" },
      h("p", null, h("strong", null, busy ? jobLabel(local.job) : local.job.ok ? translated("Finished.") : translated("Not everything was installed."))),
      busy && h("div", { class: "working", role: "progressbar", "aria-label": jobLabel(local.job) }),
      said(local.job.text),
      !busy && h("div", { class: "actions" }, button(translated("Dismiss"), () => { local.job = null; drawApps(); }))),
    !local.job && local.said && note(local.said),
    local.problem && h("div", { class: "note wrong" }, h("p", null, prose(local.problem)), h("p", null, plain(translated("Try again"), loadApps))),
    local.changed && !busy && reader && !reader.wifi && h("div", { class: "note" },
      h("p", null, translated("Eject the reader before you unplug it."), " ",
        view.state.computer.ejects && plain(translated("Eject it now"), () => eject(reader)))),
    reader && !local.catalog && !local.problem && h("p", { class: "quiet" }, local.installed === null ? translated("Reading the apps on the reader.") : translated("Fetching the signed app catalog.")),
  ].filter(Boolean));
  appsBack.hidden = !view.app;
  appsTools.hidden = Boolean(view.app) || !view.store;
  if (view.app) drawAppPage();
  else drawShelves();
}

// One app in a shelf: its picture, its name, one line, and a few words
// about this reader when there is something to say. The whole of it is a
// link to the app's page.
function tile(app, standing) {
  return h("li", { class: "tile" },
    h("a", { href: `#apps/${app.id}` },
      shotFrame(app.shots[0], app.title),
      h("span", { class: "name" }, app.title),
      h("span", { class: "about" }, app.summary),
      standing && h("span", { class: "standing" }, translated(standing))));
}

function drawShelves() {
  const local = view.apps;
  if (view.app) return;
  appsTitle.textContent = translated("Apps");
  if (!view.store) return appsBody.replaceChildren();
  const reader = appsReader();
  for (const button of scopeButtons) button.setAttribute("aria-pressed", String(button.dataset.scope === local.scope));
  const shelves = storeShelves(view.store, reader ? local.installed : null, reader ? local.catalog : null, local.query, local.scope, storeText, language);
  if (local.scope !== "all" && !shelves.onReader) {
    return appsBody.replaceChildren(h("p", { class: "quiet" }, reader ? translated("No installed app list available yet.") : translated("Select a reader to see its apps.")));
  }
  if (local.scope === "updates" && !local.catalog) {
    return appsBody.replaceChildren(h("p", { class: "quiet" }, local.loading ? translated("Checking for updates…") : translated("Refresh the catalog to see available updates.")));
  }
  const typed = local.query.trim();
  const busy = Boolean(local.job?.running) || local.loading;
  if (typed !== "" && shelves.found === 0) {
    return appsBody.replaceChildren(h("p", { class: "reading" }, formatMessage("No app matches “{0}”.", typed)));
  }
  const held = shelves.onReader;
  appsBody.replaceChildren(...[
    typed === "" && shelves.groups.length > 0 && h("nav", { class: "jump", "aria-label": translated("Kinds of app") },
      shelves.groups.map(group => plain(translated(group.title), () => document.getElementById(`group-${group.id}`)?.scrollIntoView({ block: "start" })))),
    held && !(typed !== "" && held.length === 0) && h("section", { class: "part" },
      h("h2", null, local.scope === "updates" ? translated("Updates") : translated("On This Reader")),
      shelves.updates.length > 1 && typed === "" && h("p", null, button(formatMessage("Update all {0}", shelves.updates.length), () => installApps(reader, shelves.updates), { disabled: busy })),
      held.length > 0
        ? h("ul", { class: "shelf" }, held.map(app => tile(app, app.update ? tileStanding(app, formatMessage) : app.installed_version)))
        : h("p", { class: "quiet" }, local.scope === "updates" ? translated("Your apps are up to date.") : translated("No apps are on this reader yet. Choose All to browse."))),
    shelves.groups.map(group => h("section", { class: "part", id: `group-${group.id}` },
      h("h2", null, translated(group.title)),
      h("ul", { class: "shelf" }, group.apps.map(app => tile(app, tileStanding(app, formatMessage)))))),
  ].flat().filter(Boolean));
  notePictures();
}

// One app's page: its pictures, what it says about itself, what is true of
// it, and the one or two things that can be done with it on this reader.
function drawAppPage() {
  const local = view.apps;
  if (!view.store) return appsBody.replaceChildren();
  const reader = appsReader();
  const app = storeApps(view.store, reader ? local.installed : null, reader ? local.catalog : null, storeText).get(view.app);
  if (!app) {
    appsTitle.textContent = translated("Apps");
    return appsBody.replaceChildren(h("p", { class: "reading" }, formatMessage("There is no app with the id “{0}”.", view.app)));
  }
  appsTitle.textContent = app.title;
  document.title = "Cobalt – " + app.title;
  const standing = appStanding(app, reader, Boolean(local.catalog), formatMessage);
  const busy = Boolean(local.job?.running) || local.loading;
  const asking = local.removing === app.id;
  const facts = appFacts(app, formatMessage);
  const look = index => { Object.assign(closer, { shots: app.shots, title: app.title }); lookCloser(index); };
  // A picture is something to press only where pressing it shows more: on
  // a screen dense enough to show every pixel already, it is just a picture.
  const closerShowsMore = app.shots.some(shot => fullWidth(shot) > shownWidth());

  appsBody.replaceChildren(...[
    !asking && toolLink(app.id,reader),
    asking
      ? h("div", { class: "note" },
          h("p", null, formatMessage("Remove {0} from this reader? Its data is kept.", app.title)),
          h("div", { class: "actions" },
            button(translated("Remove"), () => removeApp(reader, app), { disabled: busy }),
            button(translated("Keep"), () => { local.removing = null; drawApps(); })))
      : (standing.primary || standing.removable) && h("div", { class: "actions first" },
          standing.primary === "install" && primary(translated("Install"), () => installApps(reader, [app.id]), { disabled: busy }),
          standing.primary === "update" && primary(formatMessage("Update to {0}", app.version), () => installApps(reader, [app.id]), { disabled: busy }),
          standing.removable && button(translated("Remove"), () => { local.removing = app.id; drawApps(); }, { disabled: busy })),
    standing.reason && h("p", { class: "quiet" }, translated(standing.reason)),
    // An app with no pictures has no row of them: an empty frame the size
    // of a screen would be the largest thing on its page.
    app.shots.length > 0
      && h("div", { class: "gallery", role: "group", "aria-label": formatMessage("Pictures of {0}", app.title), tabIndex: closerShowsMore ? -1 : 0 },
          app.shots.map((shot, index) => {
            if (!closerShowsMore) return h("figure", null, shotFrame(shot, app.title, "span", true), h("figcaption", null, storeCaption(shot.caption)));
            const frame = shotFrame(shot, app.title, "button", true);
            frame.type = "button";
            frame.setAttribute("aria-label", formatMessage("{0}. Picture {1} of {2}, show at full size", storeCaption(shot.caption), index + 1, app.shots.length));
            frame.addEventListener("click", () => look(index));
            return h("figure", null, frame, h("figcaption", { "aria-hidden": "true" }, storeCaption(shot.caption)));
          })),
    pictureNote(app.shots.map(shot => shot.name)),
    h("p", { class: "reading about-app" }, app.description),
    facts.length > 0 && h("dl", { class: "facts" }, facts.map(([name, value]) => [h("dt", null, translated(name)), h("dd", null, translated(value))])),
    app.release_notes && [h("h3", null, formatMessage("New in {0}", app.version)), h("p", { class: "reading" }, app.release_notes)],
    app.access && [
      h("h3", null, translated("What it can use")),
      app.access.length > 0
        ? h("ul", { class: "reading uses" }, app.access.map(phrase => h("li", null, phrase)))
        : h("p", { class: "reading" }, translated("Nothing beyond its own storage.")),
    ],
    app.setup.length > 0 && [
      h("h3", null, translated("Setup")),
      h("ol", { class: "steps reading" }, app.setup.map(step => h("li", null,
        prose(step.text),
        step.link && h("p", null, h("a", { href: step.link.url, target: "_blank", rel: "noopener noreferrer" }, step.link.label)),
        /^kobo send .+\.(?:apkg|colpkg)(?:\s|$)/i.test(step.command) && toolLink("flashcards",reader,translated("Import from Anki")),
        step.command && h("p", { class: "row command" }, h("code", null, step.command), copyButton(step.command))))),
    ],
  ].flat(Infinity).filter(Boolean));
  fetchPictures();
  notePictures();
}

async function loadStore() {
  try {
    view.store = await ask("/api/store");
  } catch {
    // Without the store the place still lists nothing wrong; the next
    // look at the state says whether the server has gone.
    return;
  }
  drawApps();
}

async function loadApps() {
  const local = view.apps;
  const reader = appsReader();
  if (!reader || local.loading || local.job?.running) return;
  const key = local.key;
  local.loading = true;
  local.problem = "";
  drawApps();
  try {
    const here = await ask(`/api/apps?${new URLSearchParams(appTarget(reader))}`, 90_000);
    if (local.key !== key) { local.loading = false; loadApps(); return; }
    local.installed = here.apps;
    drawApps();
    const published = await change("/api/apps/catalog", appTarget(reader), reader.wifi ? 180_000 : 120_000);
    if (local.key === key) local.catalog = published.apps;
  } catch (error) {
    if (local.key === key) local.problem = error.message;
  }
  local.loading = false;
  drawApps();
  if (local.key !== key && view.place === "apps") loadApps();
}

async function installApps(reader, ids) {
  const local = view.apps;
  local.said = "";
  try {
    const { job } = await change("/api/apps/install", { ...appTarget(reader), ids });
    local.job = follow(job, drawApps, () => { local.changed = true; loadApps(); });
  } catch (error) {
    local.problem = error.message;
  }
  drawApps();
}

async function removeApp(reader, app) {
  const local = view.apps;
  local.removing = null;
  try {
    const key = local.key;
    const left = await change("/api/apps/remove", { ...appTarget(reader), id: app.id });
    if (local.key !== key) return;
    local.installed = left.apps;
    local.said = formatMessage("{0} is removed.", app.title);
    local.changed = true;
    loadApps();
  } catch (error) {
    local.problem = error.message;
  }
  drawApps();
}

// The Browser place.

function drawBrowser() {
  const local = view.browser;
  const rows = (local.list ?? []).map(browser => {
    const step = browserStep(browser.step, browser.title);
    const instruction = translated(step.instruction);
    const act = verb => setBrowser(browser, verb);
    return h("li", { class: browser.set_up ? "tall" : null },
      h("div", null, h("span", { class: "name" }, browser.title), h("span", { class: "state" }, translated(browserState(browser, step)))),
      browser.set_up && !browser.contacted && h("div", { class: "wide step" },
        h("p", null, step.paths.length > 0 ? formatMessage("One step is left, in {0} itself. {1}", browser.title, instruction) : instruction),
        step.paths.map(path => h("p", { class: "row" }, h("span", { class: "path" }, pathText(path)), copyButton(path))),
        step.notes.map(text => h("p", { class: "quiet" }, translated(text)))),
      local.said[browser.id] && h("p", { class: "about wide" }, local.said[browser.id]),
      h("div", { class: "does" }, browser.set_up
        ? button(translated("Remove"), () => act("remove"), { disabled: local.busy !== "" })
        : button(translated("Set up"), () => act("setup"), { disabled: local.busy !== "" })));
  });
  slots.browser.replaceChildren(...[
    note(local.problem, true),
    local.list === null && h("p", { class: "quiet" }, translated("Looking for browsers.")),
    local.list?.length === 0 && h("p", { class: "reading" }, translated("Install Chrome, Edge, Brave, Chromium or Firefox to use Send to Kobo.")),
    rows.length > 0 && h("ul", { class: "entries" }, rows),
  ].filter(Boolean));
}

function copyButton(text) {
  const copy = button(translated("Copy"), async () => {
    try {
      await navigator.clipboard.writeText(text);
      copy.textContent = translated("Copied");
    } catch {
      copy.textContent = translated("Select it to copy");
    }
    setTimeout(() => { copy.textContent = translated("Copy"); }, 2000);
  });
  return copy;
}

async function loadBrowsers() {
  try {
    view.browser.list = (await ask("/api/browsers")).browsers;
  } catch (error) {
    view.browser.problem = error.message;
  }
  drawBrowser();
}

async function setBrowser(browser, verb) {
  const local = view.browser;
  Object.assign(local, { busy: browser.id, problem: "" });
  drawBrowser();
  try {
    const done = await change(`/api/browsers/${verb}`, { browser: browser.id });
    local.list = done.browsers;
    // What Send to Kobo is, said once, to the owner who has just asked for
    // it; and after a removal, the one thing that is left for them to do.
    local.said[browser.id] = verb === "remove"
      ? formatMessage("Remove the extension on {0}’s own extensions page too.", browser.title)
      : translated("Send to Kobo adds Send page, Send link and Send selection to the right-click menu.");
  } catch (error) {
    local.problem = error.message;
  }
  local.busy = "";
  drawBrowser();
}

// The Send place.

const picker = h("input", { type: "file", hidden: true, onchange: () => {
  if (picker.files[0]) receive(picker.files[0]);
  picker.value = "";
} });
const address = h("input", { class: "field", type: "url", id: "web-address",
  autocomplete: "off", spellcheck: false, oninput: updateArticleButtons });
captioned(address, "placeholder", "Paste an article link");
captioned(address, "aria-label", "Article link");
const picturesForArticle = captioned(select("", "grey",
  [["grey", caption("Greyscale")], ["colour", caption("Colour")], ["none", caption("No pictures")]]), "aria-label", "Article pictures");
const submitArticle = h("button", { type: "submit", class: "button primary", id: "send-address" }, caption("Send Article"));
const queueArticle = button(caption("Send Later"), () => sendAddress(true));
const sendTo = h("div", { class: "part" });
const fileArea = h("div", { role: "status" });
const addressSaid = h("div", { role: "status" });
const dropProblem = h("div", { role: "alert" });
const queueArea = h("div", { class: "part" });
const transferArea = h("div", { class: "part" });
const browserArea = h("div", { class: "part" });
slots.send.append(
  sendTo, picker, dropProblem, fileArea,
  h("form", { class: "part send-article", noValidate: true, onsubmit: event => { event.preventDefault(); sendAddress(); } },
    h("div", { class: "row" }, address, submitArticle),
    h("details", { class: "whole" }, h("summary", null, caption("Article options")),
      row(caption("Pictures"), null, picturesForArticle), row(caption("Queue this article"), caption("Save it for delivery when the reader is available."), queueArticle)),
    addressSaid),
  queueArea, transferArea,
  h("details", { class: "part group send-print" },
    h("summary", null, caption("Print to Kobo")),
    h("ol", { class: "steps reading" },
      h("li", null, caption("On a supported Kobo, turn on Settings → Wi-Fi → Print to Kobo. Keep Cobalt awake on the same trusted Wi-Fi network as this computer.")),
      h("li", null, caption("Add your Kobo in this computer’s printer settings. Print from any app and choose Fit to Page.")),
      h("li", null, caption("Approve only a sender you recognize on the Kobo. Open Books → Printed to read the pages.")))),
  browserArea);

function updateArticleButtons() {
  const { file, job, starting } = view.send;
  const disabled = !selected() || !address.value.trim() || file.stage !== "idle" || starting || job?.running;
  submitArticle.disabled = queueArticle.disabled = Boolean(disabled);
}

// Accept files and web links anywhere in the window. Leave normal text
// editing and the file pickers in other tools to the browser.
function acceptsDrop(event) {
  if (event.target.closest?.("input, textarea, [contenteditable]") && !event.dataTransfer.types.includes("Files")) return false;
  if (event.target.closest?.("input[type=file]")) return false;
  return Array.from(event.dataTransfer.types).some(type => type === "Files" || type === "text/uri-list" ||
    (type === "text/plain" && fileArea.contains(event.target)));
}

addEventListener("dragover", event => {
  if (!acceptsDrop(event)) return;
  event.preventDefault();
  fileArea.querySelector(".drop")?.classList.add("over");
});
addEventListener("dragleave", event => {
  if (!event.relatedTarget) fileArea.querySelector(".drop")?.classList.remove("over");
});
addEventListener("drop", event => {
  fileArea.querySelector(".drop")?.classList.remove("over");
  if (!acceptsDrop(event)) return;
  event.preventDefault();
  if (view.lost) return;
  const { files } = event.dataTransfer;
  const links = event.dataTransfer.getData("text/uri-list").split(/\r?\n/).filter(line => line && !line.startsWith("#"));
  const wanted = webAddress(links[0] || event.dataTransfer.getData("text/plain"));
  // Browsers also offer our own navigation links as draggable URLs.
  // Ignore those before switching screens or starting an article transfer.
  if (!files.length && wanted.address.startsWith(location.origin + "/")) return;
  location.hash = "send";
  const { file, job, starting } = view.send;
  const warn = text => dropProblem.replaceChildren(note(text, true));
  if (!selected()) return warn(translated("Set up a reader first, then drop the file or article again."));
  if (starting || job?.running || file.stage !== "idle") return warn(translated("Finish the current transfer before dropping another item."));
  if (files.length > 1) return warn(translated("Drop one file at a time."));
  dropProblem.replaceChildren();
  if (files.length) return receive(files[0]);
  if (links.length > 1) return warn(translated("Drop one link at a time."));
  if (!wanted.address) return warn(wanted.problem || translated("Drop a file or an article link."));
  if (address.value && address.value !== wanted.address) return warn(translated("Clear the current article link before dropping another one."));
  address.value = wanted.address;
  sendAddress();
});

function drawTransfers(local) {
  const history = local.info?.history ?? [];
  const shown = local.expanded ? history : history.slice(0, 4);
  transferArea.hidden = !history.length;
  if (!history.length) return;
  const toggle = button(local.expanded ? translated("Show Fewer") : translated("Show All"), () => {
    local.expanded = !local.expanded;
    drawTransfers(local);
    transferArea.querySelector("button").focus();
  }, { class: "plain", "aria-expanded": String(Boolean(local.expanded)), "aria-controls": "transfer-list" });
  const list = group(shown.map(item => {
    const url = webAddress(item.url).address;
    const title = url ? h("a", { href: url, target: "_blank", rel: "noopener noreferrer" }, item.title, " ↗") : item.title;
    const failed = item.outcome === "failed";
    const facts = [item.kind === "book" ? translated("Book") : translated("Article"), item.site, age(item.at, Date.now(), formatMessage, language)].filter(Boolean);
    return row(title, [facts.join(" · "), item.note && h("div", null, item.note)],
      h("span", { class: failed ? "error" : "quiet" }, failed ? translated("Not sent") : translated("Sent")));
  }));
  list.id = "transfer-list";
  transferArea.replaceChildren(
    h("div", { class: "transfer-heading" }, h("h2", null, translated("Recent Transfers")), history.length > 4 && toggle), list);
  if (shown.some(item => item.kind === "book" && item.outcome === "sent")) {
    transferArea.append(h("p", { class: "quiet" }, translated("On your Kobo, look for new books in Books → Recent.")));
  }
}

function drawBrowserShortcuts() {
  browserArea.replaceChildren(h("h2", null, translated("From Your Browser")),
    group((view.browser.list ?? []).map(browser =>
      row(link(browser.title, "browser", "plain"), null, translated(browserState(browser, browserStep(browser.step, browser.title))))),
      row(link(translated("Manage Browsers"), "browser", "plain"), translated("Set up Send to Kobo in your browser."))));
}

function ankiPanel(reader) {
  const chooser = h("input", { type:"file", hidden:true, accept:".apkg,.colpkg", onchange: () => {
    const file = chooser.files[0];
    chooser.value = "";
    if (!file) return;
    if (!isAnki(file.name)) return problem.replaceChildren(note(translated("Choose an Anki deck (.apkg) or collection (.colpkg)."),true));
    problem.replaceChildren();
    receive(file, reader);
  }});
  const problem = h("div", { role:"alert" });
  const status = h("div", { role:"status" });
  const pick = primary(translated("Import deck…"), () => chooser.click());
  const search = h("input", { class:"field", type:"search", placeholder:translated("Search decks by topic"), "aria-label":translated("Search AnkiWeb") });
  const find = h("a", { class:"button", href:ankiLink(""), target:"_blank", rel:"noopener noreferrer" }, translated("Search AnkiWeb ↗"));
  search.addEventListener("input", () => { find.href = ankiLink(search.value); });
  search.addEventListener("keydown", event => {
    if (event.key === "Enter") { event.preventDefault(); find.click(); }
  });
  const suggestions = h("div",{class:"group anki-downloads"});
  const enabled = h("input", { type:"checkbox", disabled:true, onchange:() => refresh(enabled.checked ? "enable" : "disable") });
  let timer, disposed = false, revision = 0, lastFiles = null;
  desk.closeAnki = () => { disposed = true; clearTimeout(timer); desk.drawAnki = null; };
  desk.drawAnki = () => {
    const { file, job, jobFor, starting } = view.send;
    const busy = Boolean(job?.running || starting || file.stage !== "idle");
    pick.disabled = busy;
    for (const item of suggestions.querySelectorAll("button")) item.disabled = busy;
    const current = jobFor === "file" && isAnki(job?.fileName || job?.title) ? job : null;
    const nodes = current ? [current.running && h("p",null,jobLabel(current)),sendStatus(current)] : !isAnki(file.name) ? [] :
      file.stage === "idle" ? [note(file.problem,true)] : fileView(file,null,Boolean(starting));
    status.replaceChildren(...nodes.filter(Boolean));
  };
  async function refresh(action = "list", name) {
    if (disposed) return;
    clearTimeout(timer);
    const request = ++revision;
    if (action !== "list") enabled.disabled = true;
    try {
      const data = await change("/api/anki/downloads",{ action,name });
      if (disposed || request !== revision) return;
      enabled.checked = data.enabled;
      const files = JSON.stringify(data.files);
      if (files !== lastFiles) {
        lastFiles = files;
        suggestions.replaceChildren(...data.files.map(name => h("div",{class:"setting"},
          h("strong",null,name),
          h("div",{class:"actions"},
            button(translated("Import"),async () => { await receive({name}, reader, true); refresh(); }),
            button(translated("Ignore"),() => refresh("ignore",name))))));
        desk.drawAnki();
      }
    } catch (error) {
      if (disposed || request !== revision) return;
      if (action === "enable" || action === "disable") enabled.checked = action === "disable";
      lastFiles = null;
      suggestions.replaceChildren(note(error.message,true),button(translated("Retry"),() => refresh()));
    } finally {
      if (!disposed && request === revision) {
        enabled.disabled = false;
        if (enabled.checked) timer = setTimeout(() => refresh(), 4000);
      }
    }
  }
  desk.drawAnki();
  refresh();
  return [
    h("section",{class:"workbench"},
      h("h3",null,translated("Import from Anki")),
      h("div",{class:"deck-top"},h("span",null,translated("Choose a deck (.apkg) or a collection (.colpkg).")),chooser,pick),
      problem,status,suggestions),
    h("section",{class:"workbench"},
      h("h3",null,translated("Find decks")),
      h("div",{class:"row anki-search"},search,find),
      h("p",{class:"quiet"},translated("Download a deck from AnkiWeb, then choose Import deck.")),
      h("label",{class:"tick"},enabled,translated("Suggest decks from Downloads"))),
  ];
}


// The CLI names app parcels by their destination ("3 photos for Frame").
// Their refusal is actionable and they should never be labelled as articles.
function waitingDescription(item, readers) {
  if (item.kind !== "app") return waitingFacts(item, readers, Date.now(), formatMessage, language);
  return [item.bytes && fileSize(item.bytes), readers > 1 && item.reader && formatMessage("for “{0}”", item.reader),
    age(item.since, Date.now(), formatMessage, language)].filter(Boolean).join(" · ");
}

function drawSend() {
  const local = view.send;
  desk.drawAnki?.();
  const busy = Boolean(local.starting || local.job?.running || local.file.stage === "uploading");
  const saved = view.state?.saved ?? [];
  const reader = selected();
  const held = local.file.reader;
  updateSendConnection();
  const heading = reader ? formatMessage("Send to {0}", reader) : translated("Send to Kobo");
  sendTo.replaceChildren(...[
    h("div", { class: "send-heading" }, h("h2", null, heading),
      saved.length > 1 && h("select", { class: "field", id: "send-to", "aria-label": translated("Send to"),
        disabled: busy || local.file.stage !== "idle", onchange: event => setSelected(event.target.value) },
      saved.map(item => h("option", { value: item.name, selected: reader === item.name }, item.name)))),
    !view.state && h("p", { class: "quiet" }, translated("Looking for saved readers.")),
    view.state && !reader && h("p", null, link(translated("Set up a reader"), "reader")),
    held && held !== reader && note(formatMessage("This file was chosen for {0}. Cancel and choose it again to send to another reader.", held), true),
    sendConnection,
  ].filter(Boolean));

  updateArticleButtons();
  const mine = part => (local.jobFor === part ? local.job : null);
  fileArea.replaceChildren(...fileView(local.file, mine("file"), busy).filter(Boolean));
  addressSaid.replaceChildren(...[note(local.address.problem, true), sendStatus(mine("address"))].filter(Boolean));

  const waiting = local.info?.waiting ?? [];
  const background = local.info?.background;
  const forReader = waiting.filter(item => waitingFor(item, reader));
  const removable = forReader.filter(item => item.id && item.reader === reader);
  queueArea.replaceChildren(...[
    waiting.length > 0 && h("h2", null, translated("Waiting for the Reader")),
    waiting.length > 0 && h("ul", { class: "entries" }, waiting.map(item =>
      h("li", null,
        h("div", null, h("span", { class: "name" }, item.title)),
        h("p", { class: "about" }, waitingDescription(item, saved.length)),
        note(item.reader_missing ? translated("Reader no longer saved. Pair it again to send.") : item.refused, true),
        // A kobo command from before things could be removed gives them no
        // name to remove them by, and then nothing is offered.
        item.id && h("div", { class: "does" }, button(translated("Remove"), () => forgetWaiting([item]), { disabled: busy || local.removing, "aria-label": formatMessage("Remove {0} from the queue", item.title) }))))),
    forReader.length > 0 && reader && h("div", { class: "actions" },
      primary(saved.length > 1 ? formatMessage("Send to {0} now", reader) : translated("Send now"),
        () => startSend("queue", "/api/send/queue", {}), { disabled: busy || local.removing }),
      removable.length > 1 && button(formatMessage("Remove all for {0}…", reader), () => {
        if (confirm(formatMessage("Remove {0} waiting items for {1} from this computer? Files on the Kobo stay unchanged.", removable.length, reader))) {
          forgetWaiting(removable);
        }
      }, { disabled: busy || local.removing })),
    note(local.loadProblem, true),
    note(local.queueProblem, true),
    sendStatus(mine("queue")),
    view.state?.daemon && h("p", { class: "quiet" }, translated("Cobalt keeps sending while the service runs.")),
    !view.state?.daemon && background?.supported && h("p", null, h("label", null,
      h("input", { type: "checkbox", checked: background.on, disabled: local.settingBackground, onchange: event => setBackground(event.target.checked) }),
      " ", translated("Keep sending when this page is closed"))),
    note(local.backgroundProblem, true),
  ].filter(Boolean));
  drawTransfers(local);
}

// Refresh delivery status when the service sends a queued item, including
// while a browser tab was hidden. Do not interrupt a choice or a focused row.
function refreshTransfers() {
  if (view.lost || view.place !== "send" || document.hidden || view.send.removing || view.send.settingBackground ||
      view.send.starting || view.send.job?.running || view.send.file.stage !== "idle" ||
      slots.send.contains(document.activeElement)) return;
  loadSend();
}
document.addEventListener("visibilitychange", refreshTransfers);
setInterval(refreshTransfers, 15_000);

// Remove only the IDs the owner saw, even if the queue changed in between.
async function forgetWaiting(items) {
  const local = view.send;
  if (local.removing) return;
  local.removing = true;
  drawSend();
  try {
    for (const item of items) local.info = await change("/api/send/forget", { id: item.id });
    local.queueProblem = "";
  } catch (error) {
    local.queueProblem = error.message;
  }
  local.removing = false;
  drawSend();
}

// Turns sending with the page closed on or off.
async function setBackground(on) {
  const local = view.send;
  local.settingBackground = true;
  drawSend();
  try {
    local.info = await change("/api/send/background", { on });
    local.backgroundProblem = "";
  } catch (error) {
    local.backgroundProblem = error.message;
  }
  local.settingBackground = false;
  drawSend();
}

// How a send is going, or how it went, under the form that started it.
function sendStatus(job) {
  if (!job) return null;
  if (job.running) return h("div", null, h("div", { class: "working", role: "progressbar", "aria-label": jobLabel(job) }), said(job.text));
  // Kept and not gone. The command's own last sentence is how to send the
  // queue from a terminal; here that is the list below.
  if (job.ok && keptWaiting(job.text, formatMessage)) return h("p", { class: "reading" }, keptWaiting(job.text, formatMessage));
  if (job.ok && isAnki(job.fileName || job.title)) {
    const {summary,study} = ankiSummary(job.text);
    return h("div", {class:"reading"},h("p",null,h("strong",null,translated(summary))),
      h("p",null,translated("Open Flashcards, select your decks and tap Start review.")),
      study && h("p",{class:"quiet"},study),
      h("details",{class:"whole"},h("summary",null,translated("Details")),said(job.text)));
  }
  if (job.ok) return said(job.text);
  return h("div", null, note(whyFailed(job) || translated("The command stopped without saying why."), true),
    h("details", { class: "whole" }, h("summary", null, translated("Details")), said(job.text)));
}

function fileView(file, job, busy) {
  const again = () => { view.send.file = { stage: "idle" }; if (!view.send.job?.running) { view.send.job = null; } drawSend(); };
  if (job) {
    const skipped = job.ok && skippedSend(job.text);
    const retry = skipped === "receipt" && job.book;
    const heading = skipped === "receipt" ? translated("Previously sent.") : skipped === "present" ? translated("Already on the reader.") : translated("Sent.");
    return [
      !(job.ok && keptWaiting(job.text, formatMessage)) && h("p", null, h("strong", null,
        job.running ? jobLabel(job) : job.ok ? heading : formatMessage("{0} did not finish.", jobLabel(job)))),
      skipped === "receipt" ? h("p", { class: "reading" },
        translated("This computer has a record of sending the same file. The reader was not checked.")) : sendStatus(job),
      !job.running && h("div", { class: "actions" },
        retry && retry.reader === selected() && primary(translated("Check and resend…"), () => {
          if (selected() !== retry.reader) return;
          if (confirm(formatMessage("Check {0} for {1}? An identical copy will be left alone. A different file with the same name may be replaced.", retry.reader, retry.file.name))) {
            receive(retry.file, retry.reader, false, retry.convert);
          }
        }),
        button(translated("Send another file"), again)),
    ];
  }
  if (file.stage === "uploading") {
    if (!file.size) return [h("p",null,formatMessage("Preparing {0}…", file.name)), h("progress",null)];
    return [h("p", null, formatMessage("Handing over {0}, {1}.", file.name, fileSize(file.size))), h("progress", { max: file.size, value: file.sent })];
  }
  if (file.stage === "asking") {
    const go = more => startSend("file", "/api/send/start", { upload: file.upload, reader:file.reader, ...more });
    if (file.app?.name === "flashcards") return [
      h("p",{class:"reading"}, formatMessage("Sending {0} replaces every deck on your Kobo. Your review log is kept.", file.name)),
      h("div",{class:"actions"},primary(translated("Replace all decks"),() => go({to:"flashcards",replace:true}),{disabled:busy}),button(translated("Cancel"),again,{disabled:busy})),
    ];
    if (file.choices || file.app?.name === "books") {
      const choices = [...(file.choices ?? [])];
      if (file.canConvert) choices.push({ name: "epub", title: translated("Books as EPUB"), purpose: translated("adjustable text converted on this Mac") });
      const options = () => ({
        to: file.to === "epub" ? "books" : file.to,
        as_epub: file.to === "epub",
      });
      const send = primary(translated("Send"), () => go(options()));
      const later = button(translated("Send Later"), () => go({ ...options(), later: true }));
      const update = () => {
        send.disabled = !file.to || busy;
        send.textContent = file.to === "epub" ? translated("Convert and Send") : translated("Send");
        later.hidden = !["epub", "books"].includes(file.to);
        later.disabled = busy;
      };
      update();
      return [
        note(file.problem, true),
        h("p", { class: "reading" }, h("strong", null, file.name), " → ", file.reader),
        choices.length > 0 && h("ul", { class: "choices", role: "radiogroup", "aria-label": translated("Destination") }, choices.map(app =>
          h("li", null, h("label", null,
            h("input", { type: "radio", name: "send-app", value: app.name, disabled: busy, checked: file.to === app.name,
              onchange: () => { file.to = app.name; update(); } }),
            h("span", null, h("strong", null, translated(app.title)), ", ", translated(app.purpose)))))),
        /\.pdf$/i.test(file.name) && !file.canConvert && h("p", { class: "quiet" },
          translated("Books keeps the original PDF layout. Conversion to EPUB requires Cobalt for Mac.")),
        h("div", { class: "actions" }, send, later, button(translated("Cancel"), again, { disabled: busy })),
      ];
    }
    return [
      h("p", { class: "reading" }, formatMessage("{0} keeps one {1} at a time, so sending {2} replaces the {3} on the reader.", translated(file.app.title), translated(file.app.replaces), file.name, translated(file.app.replaces))),
      h("div", { class: "actions" }, primary(translated("Replace it and send"), () => go({ to: file.app.name, replace: true }), { disabled: busy }), button(translated("Cancel"), again)),
    ];
  }
  return [h("div", { class: "drop" },
    note(file.problem, true),
    h("div", { class: "row" },
      h("div", null, h("strong", null, translated("Drop a file or link here")),
        h("div", { class: "quiet" }, translated("Books, PDFs, comics and web articles"))),
      primary(translated("Choose File…"), () => picker.click(), { disabled: busy || !selected() })))];
}

async function receive(chosen, reader = selected(), fromDownloads = false, resendAsEpub = null) {
  if (!reader) return;
  dropProblem.replaceChildren();
  const local = view.send;
  if (local.starting || local.job?.running || local.file.stage !== "idle") return;
  if (local.jobFor === "file") { local.job = null; local.jobFor = ""; }
  const refusal = !fromDownloads && uploadRefusal(chosen, view.state?.computer.upload_limit, formatMessage);
  if (refusal) { local.file = { stage: "idle", name:chosen.name, problem: refusal }; return drawSend(); }
  local.file = { stage: "uploading", reader, name: chosen.name, size: chosen.size, sent: 0 };
  drawSend();
  try {
    const got = fromDownloads ? await change("/api/anki/downloads",{action:"import",name:chosen.name}) :
      await upload(`/api/send/file?name=${encodeURIComponent(chosen.name)}`, chosen, sent => { local.file.sent = sent; drawSend(); });
    if (resendAsEpub !== null) {
      return startSend("file", "/api/send/start", { upload: got.upload, reader, to: "books", as_epub: resendAsEpub, resend: true });
    }
    if (!got.choices && !got.app?.replaces && got.app?.name !== "books") return startSend("file", "/api/send/start", { upload: got.upload, reader });
    local.file = { stage: "asking", reader, source: chosen, name: got.name, upload: got.upload, app: got.app,
      choices: got.choices, canConvert: got.can_convert, to: got.app?.name ?? null };
  } catch (error) {
    local.file = { stage: "idle", name:chosen.name, problem: error.message };
  }
  drawSend();
}

function sendAddress(later = false) {
  const local = view.send;
  if (!selected() || local.file.stage !== "idle") return;
  const typed = address.value;
  const { address: wanted, problem } = webAddress(typed);
  local.address.problem = problem;
  if (!wanted) return drawSend();
  dropProblem.replaceChildren();
  startSend("address", "/api/send/address", { url: wanted, pictures: picturesForArticle.value, later }).then(started => {
    if (started && address.value === typed) address.value = "";
    updateArticleButtons();
  });
}

async function startSend(part, path, body) {
  const local = view.send;
  try {
    if (local.starting || local.job?.running) return false;
    local.starting = true;
    drawSend();
    const { job } = await change(path, { reader: selected(), ...body });
    local.starting = false;
    local.jobFor = part;
    local.job = follow(job, drawSend, done => {
      if (!done.ok || skippedSend(done.text) !== "receipt") delete done.book;
      loadSend();
    });
    if (part === "file") {
      local.job.fileName = local.file.name;
      // The service deletes its single-use upload after every attempt. Keep
      // the browser File for a confirmed second check on this reader only.
      if (body.to === "books" && local.file.source) {
        local.job.book = { file: local.file.source, reader: body.reader, convert: Boolean(body.as_epub) };
      }
      local.file = { stage:"idle" };
    }
    drawSend();
    return true;
  } catch (error) {
    local.starting = false;
    if (part === "address") local.address.problem = error.message;
    else if (part === "file" && body.as_epub && error.status === 400) {
      Object.assign(local.file, { problem: error.message, canConvert: false, to: "books" });
    } else if (part === "file") local.file = { stage: "idle", name:local.file.name, problem: error.message };
    else { local.jobFor = "queue"; local.job = { title: "Sending what is waiting", running: false, ok: false, text: `kobo: ${error.message}\n` }; }
    drawSend();
    return false;
  }
}

let transferRevision = 0;
async function loadSend() {
  if (view.place === "send") {
    drawBrowserShortcuts();
    if (!view.browser.list) loadBrowsers().then(drawBrowserShortcuts);
  }
  const request = ++transferRevision;
  const local = view.send;
  const prior = local.info;
  try {
    const current = await ask("/api/send");
    if (request !== transferRevision || local.info !== prior || local.removing || local.settingBackground) return;
    local.info = current;
    local.loadProblem = "";
  } catch (error) {
    if (request !== transferRevision || local.info !== prior) return;
    local.loadProblem = error.message;
  }
  drawSend();
}

// The whole page.

function show({ place, app }) {
  if (place !== "settings" || !location.hash.includes("/")) desk.volume = null;
  if (place !== "tools") slots.tools.replaceChildren();
  // Coming back to the shelves from an app's page lands where the owner
  // was looking, and an app's page opens at its top.
  const leavingShelves = view.place === "apps" && !view.app;
  if (leavingShelves) view.shelvesAt = scrollY;
  const returning = place === "apps" && !app && view.app;
  view.place = place;
  const detail = location.hash.split("/")[1];
  if (place === "settings" && sections.some(([id]) => id === detail)) desk.section = detail;
  if (place === "tools" && tools.some(([id]) => id === detail)) desk.tool = detail;
  updateReaderLabel();
  view.app = app;
  document.querySelector("main").dataset.place = place;
  for (const name of [...PLACES, "lost"]) document.getElementById(`place-${name}`).hidden = view.lost ? name !== "lost" : name !== place;
  drawSidebar();
  for (const link of document.querySelectorAll(".places > a")) {
    if (!view.lost && link.dataset.place === place && !(place === "tools" && detail)) link.setAttribute("aria-current", "page");
    else link.removeAttribute("aria-current");
  }
  if (view.lost) return;
  document.title = "Cobalt – " + (document.getElementById("title-" + place)?.textContent ?? "Cobalt");
  if (place === "apps") {
    drawApps();
    if (appsReader() && view.apps.installed === null) loadApps();
    scrollTo(0, returning ? view.shelvesAt ?? 0 : app ? 0 : scrollY);
  }
  if (place === "browser") loadBrowsers();
  if (view.state) openPanel();
  if (place !== "apps") scrollTo(0, 0);
  if (place === "reader" || place === "send") refreshVisibleReader();
  if (place === "send") loadSend();
  drawActivity();
}

// Only an explicit shutdown response tells us the service is stopping.
// An older window can lose access while another one continues to work.
function checkConnection(status, body) {
  if (status === 401 || (status === 403 && body?.kind === "session")) lose("session");
  if (status === 503 && body?.kind === "stopping") lose("stopping");
}

function lose(reason) {
  if (view.lost && view.lost !== "unreachable") return;
  view.lost = reason;
  closeRecording();
  desk.closeAnki?.();
  for (const dialog of document.querySelectorAll("dialog[open]")) dialog.close();
  show(view);
  document.querySelector(".places").hidden = true;
  document.querySelector(".wordmark").removeAttribute("href");
  document.getElementById("activity").hidden = true;
  const title = document.getElementById("title-lost");
  const detail = document.getElementById("lost-reason");
  const actions = document.getElementById("lost-actions");
  actions.replaceChildren();
  if (reason === "session") {
    title.textContent = translated("This window is no longer connected");
    detail.textContent = translated("This window’s session has ended. If you opened Cobalt in another window, continue there. You can close this one.");
  } else if (reason === "stopping") {
    title.textContent = translated("Cobalt is shutting down");
    detail.textContent = translated("The local service was asked to stop. It will finish any work in progress before it quits.");
  } else {
    title.textContent = translated("Can’t reach the local Cobalt service");
    detail.textContent = translated("The service may be busy or may have restarted. Check any transfers in the active window before sending again.");
    const retry = primary(translated("Reconnect"), async () => {
      retry.disabled = true;
      try {
        await ask("/api/state");
        if (view.lost === "unreachable") location.reload();
      } catch {
        retry.disabled = false;
        if (view.lost === "unreachable") detail.textContent = translated("The local service still isn’t responding. Try again or open a fresh window.");
      }
    });
    actions.append(retry);
  }
  document.title = "Cobalt – " + title.textContent;
  title.focus();
  scrollTo(0, 0);
}

// Reads the state, and draws again only when something in it changed, so a
// page that is being read or typed into is not redrawn under the owner.
async function refresh() {
  if (view.lost) return;
  let state;
  try {
    state = await ask("/api/state");
    view.misses = 0;
  } catch {
    if (!view.lost && ++view.misses >= 3) lose("unreachable");
    return;
  }
  if (view.lost) return;
  const text = JSON.stringify(state);
  if (text === view.stateText) return;
  const first = view.state === null;
  view.state = state;
  view.stateText = text;
  if (state.readers.length > 0) view.reader.notice = "";
  document.getElementById("colophon").replaceChildren(`kobo ${state.computer.kobo} · `,h("a",{href:"/font-licenses.txt",target:"_blank",rel:"noopener"},translated("Fonts")));
  if (first) resume(state.jobs);
  const mountedKey = JSON.stringify(state.readers.map(item => [item.volume, item.model, item.saved_as]));
  if (first || view.savedKey !== JSON.stringify(state.saved) || view.mountedKey !== mountedKey) {
    if (view.mountedKey !== mountedKey) {
      // A new Kobo can reuse the last drive letter or mount path.
      view.reader.plan = null;
      view.reader.repair = null;
    }
    view.mountedKey = mountedKey;
    view.savedKey = JSON.stringify(state.saved);
    if (!state.saved.some(saved => saved.name === desk.name)) desk.name = null;
    view.send.reader = selected() || "";
    drawSend();
    openPanel();
    refreshVisibleReader();
  }
  drawReader();
  drawApps();
}

// Picks up jobs that were already running when the page was opened.
function resume(jobs) {
  const reader = runningJob(jobs, "reader");
  if (reader?.operation === "apps") view.apps.job = follow(reader.id, drawApps, () => { view.apps.changed = true; loadApps(); });
  else if (reader) {
    view.reader.job = follow(reader.id, drawReader, refresh);
    Object.assign(view.reader.job, { title: reader.title, volume: reader.volume, setup: reader.setup });
  }
  const sending = runningJob(jobs, "send");
  const part = { queue: "queue", clip: "address", send: "file" }[sending?.operation];
  if (sending?.operation === "wait") {
    watchActivity(follow(sending.id, drawActivity, locate));
  } else if (sending && part) {
    view.send.jobFor = part;
    view.send.job = follow(sending.id, drawSend, loadSend);
  } else if (sending) watchActivity(follow(sending.id, drawActivity));
  const computer = runningJob(jobs, "computer");
  if (computer) watchActivity(follow(computer.id, drawActivity));
}

document.querySelector(".skip").addEventListener("click", event => {
  event.preventDefault();
  document.getElementById("content").focus();
});
addEventListener("hashchange", () => show(routeFor(location.hash)));
// Closing the window does not stop what is running: the command behind it
// finishes the job before it exits. The browser's own question is still
// asked, because an owner who closes the tab mid-install should do it
// knowing the reader is being written to.
addEventListener("beforeunload", event => {
  if (view.lost) return;
  if ([view.reader.job, view.apps.job, view.send.job].some(job => job?.running)) event.preventDefault();
});
// Tells the server the window is closing, so it can stop without waiting
// out its idle limit. Sent so that it outlives the page it is sent from.
addEventListener("pagehide", () => {
  desk.closeRecording?.();
  if (view.lost) return;
  fetch("/api/goodbye", { method: "POST", keepalive: true, headers: { "Content-Type": "application/json", "X-Kobo-Token": token }, body: "{}" }).catch(() => {});
});

drawReader();
drawBrowser();
drawSend();
show(view);
if (!localeData.selected) languageDialog(true);
loadAccounts().catch(() => {});
loadStore();
refresh();
setInterval(refresh, 2000);
function refreshVisibleReader() {
  if (document.hidden || view.lost || !["reader", "send"].includes(view.place) || view.reader.renaming ||
      view.reader.forgetting || view.reader.adding || view.reader.job || !selected() ||
      view.state.readers.length || view.state.awaiting) return;
  // Opening a session and switching views can both ask for discovery.
  // The explicit Find Readers button always bypasses this short cooldown.
  if (desk.discoveryKey === JSON.stringify(view.state.saved) && Date.now() - desk.discoveryStarted < 15_000) return;
  locate();
}
addEventListener("visibilitychange", () => {
  if (document.hidden) desk.closeRecording?.();
  if (!document.hidden && !view.lost) {
    refresh();
    refreshVisibleReader();
  }
});
setInterval(refreshVisibleReader, 60_000);
