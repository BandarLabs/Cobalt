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
  lastReached,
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

import { panels, appTool, accountsPanel, renderTasks, deckPanel, isAnki, ankiLink, ankiSummary } from "/panels.mjs";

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
  apps: { key: "", installed: null, catalog: null, problem: "", loading: false, query: "", job: null, removing: null, said: "", changed: false },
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
  if (response.status === 401) {
    lose();
    throw new Refused("", 401);
  }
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
      search.placeholder = translated("Name or what it is for");
      appsTools.querySelector("label").textContent = translated("Find an app");
      appsBack.querySelector("a").textContent = translated("All apps");
      closer.back.textContent = translated("Previous");
      closer.on.textContent = translated("Next");
      closer.close.textContent = translated("Close");
      buildSendForm();
      dialog.close();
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
  document.querySelector("#place-lost p").replaceChildren(
    translated("Run this command in a terminal to reopen the window."), " ", h("code", null, "kobo daemon open"));
  const fonts = document.querySelector("#colophon a");
  if (fonts) fonts.textContent = translated("Fonts");
  languageControl.textContent = translated("Language") + " · " + languages.find(item => item.tag === language).name;
  for (const item of document.querySelectorAll(".places a, .nav-heading, main h1")) {
    const node = item.lastChild;
    if (node?.nodeType !== Node.TEXT_NODE) continue;
    item.dataset.original ??= node.textContent;
    node.textContent = translated(item.dataset.original);
  }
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

// Follows a job to its end, drawing again each time it has said more.
function follow(id, draw, finished) {
  const job = { id, title: "", text: "", next: 0, running: true, ok: null, volume: null, started: Date.now() };
  const look = async () => {
    try {
      const report = await ask(`/api/job?id=${id}&from=${job.next}`);
      Object.assign(job, { title: report.title, text: job.text + report.text, next: report.next, running: report.running, ok: report.ok, reason: report.reason ?? null, volume: report.volume ?? job.volume, setup: report.setup ?? job.setup });
    } catch (error) {
      if (error.status === 404) Object.assign(job, { running: false, ok: false, text: `${job.text}\nkobo: this job is no longer remembered\n` });
    }
    draw();
    if (job.running && !view.lost) setTimeout(look, 700);
    else if (!job.running) finished?.(job);
  };
  look();
  return job;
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
const readerPicker = name => view.state.saved.length > 1
  ? select(translated("Reader"), name, view.state.saved.map(r => [r.name, r.name]), next => {
      desk.name = next;
      view.send.reader = next;
      drawReader();
      drawApps();
      openPanel();
    })
  : h("span", { class: "quiet" }, name);

async function locate() {
  if (desk.looking) return;
  desk.looking = true;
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
  return [landscape(),h("div", { class: "device", "aria-hidden": "true" },
    h("img", { alt: "", src: "/api/reader/picture?name=cobalt.great-wave.jpg" }),h("span",null,"kobo"))];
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
  tools:"M4 7h16M4 17h16M8 4v6m8 4v6",
};
function symbol(id) {
  return shape("svg",{viewBox:"0 0 24 24",class:"symbol","aria-hidden":"true",fill:"none",stroke:"currentColor",
    "stroke-width":1.85,"stroke-linecap":"round","stroke-linejoin":"round"},shape("path",{d:symbols[id] || symbols.tools}));
}

function dashboard() {
  const name = selected();
  const reader = desk.found?.find(r => r.name === name);
  const battery = reader?.battery?.percent;
  const connected = reader?.via && reader.via !== "offline" && reader.address;
  return h("div", {class:"dashboard"},
    h("div", { class: "hero" }, cover(), h("div", {class:"device-info"},
      h("div", { class: connected ? "signal online" : "signal", role: "status" },
        desk.looking ? translated("Looking for readers…") : connected
          ? formatMessage("Connected via {0}", reader.via === "wifi" ? translated("Wi-Fi") : reader.via === "tailscale" ? "Tailscale" : "USB") : translated("Waiting for reader")),
      h("h2", null, view.state.saved.length > 1 ? readerPicker(name) : name),
      Number.isFinite(battery) && h("p", { class: "charge" },
        h("meter", { min: 0, max: 100, value: battery, "aria-label": translated("Battery") }), formatMessage(reader.battery.charging ? "{0}% · Charging" : "{0}% battery", battery)),
      !connected && !desk.looking && h("p", null, translated("Wake your Kobo and connect to Wi-Fi.")),
      h("div", { class: "actions" }, link([symbol("send"),translated("Send to Kobo")], "send", "button primary"),
        button([symbol("scan"),translated("Find readers")], locate, { disabled: desk.looking })))),
    note(desk.problem, true),
    h("h3", null, translated("Quick access")),
    h("div",{class:"shortcuts"},[
      [translated("Apps"), translated("Browse and install apps"), "apps","apps"],
      [translated("Display & sleep"), translated("Wallpaper and sleep timer"), "settings", "sleep"],
      [translated("Deck"), translated("Edit your shortcuts"), "tools", "deck"],
      [translated("App accounts"), translated("Connect your services"), "tools", "accounts"],
      [translated("Updates"), translated("Software and channels"), "settings", "updates"],
      [translated("Backups"), translated("Save or restore your data"), "settings", "lastbackup"],
    ].map(([title, detail, place, section]) => h("a", { class: "shortcut", href: "#" + place,
      onclick: () => { if (place !== "apps") desk[place === "tools" ? "tool" : "section"] = section; } },
        symbol(section), symbol("next"),
        h("strong",null,title), h("span",{class:"quiet"},detail)))));
}

const sections = [["sleep", "Display & sleep"], ["timezone", "General"], ["dictionaries", "Dictionaries"], ["updates", "Updates"], ["lastbackup", "Backups"]];
const tools = panels.map(item => [item.id,item.title]);
async function loadAccounts() {
  const answer = await ask("/api/accounts");
  desk.accounts = answer.accounts;
  drawApps();
  return desk.accounts;
}

function toolLink(id, reader, label) {
  const tool = appTool(id,desk.accounts);
  if (!tool) return null;
  return h("a", { class:"button", href:"#tools", onclick:() => {
    if (reader?.wifi) desk.name = reader.wifi;
    desk.tool = tool;
    if (tool === "accounts") desk.account = id;
  } }, label || (tool === "accounts" ? translated("Connect account") : translated("Open settings")));
}

function openPanel() {
  desk.closeAnki?.();
  desk.closeAnki = null;
  const place = view.place;
  if (!["settings", "tools", "service"].includes(place)) return;
  const root = slots[place];
  const reader = selected();
  const service = place === "service";
  if (!reader && place === "settings") {
    root.replaceChildren(h("p", null, translated("Set up a Kobo to use these controls.")), link(translated("Set up a reader"), "reader"));
    return;
  }
  const setting = place === "settings";
  const what = setting ? desk.section : desk.tool;
  const spec = place === "tools" && panels.find(item => item.id === what);
  const content = h("div");
  const message = h("div", { role: "status", class: "feedback" });
  const form = h("fieldset", { class: "controls" },
    !service && h("div", { class: "picker" }, reader ? readerPicker(reader) : link(translated("Set up a reader"), "reader"),
      select(setting ? translated("Reader settings") : translated("Reader tools"), what, (setting ? sections : tools).map(([id, label]) => [id, translated(label)]), value => {
        desk[setting ? "section" : "tool"] = value;
        openPanel();
      })), content);
  const tabs = spec && h("div",{class:"tool-tabs"},[
    ["deck",translated("Deck")],["accounts",translated("Accounts")],["access",translated("Keys")],["sidekick",translated("Sidekick")],
  ].map(([id,title])=>button([symbol(id),title],() => {desk.tool=id;openPanel();},{"aria-pressed":String(id===what)})));
  if (tabs) form.prepend(tabs);
  root.replaceChildren(message, form);
  const feedback = (text, failed = false) => {
    message.replaceChildren(...(text ? [note(text, failed)] : []));
  };
  async function run(work, keep = false, success) {
    if (form.disabled) return;
    form.disabled = true;
    feedback(translated("Working…"));
    try {
      const result = await work();
      if (result?.job) {
        const done = await new Promise(resolve => {
          const job = follow(result.job, () => feedback(jobLabel(job)), resolve);
        });
        if (!done.ok) throw new Error(whyFailed(done) || done.text || translated("The command failed."));
        const summary = success || done.text.trim() || translated("Finished.");
        if (keep) feedback(summary);
        else await load(summary);
      } else if (result?.kept) feedback(result.said);
      else await load(result?.said || translated("Saved."));
    } catch (error) {
      feedback(error.message, true);
      if (!spec) await load(message.textContent, true);
    } finally {
      form.disabled = false;
    }
  }
  const read = key => ask(`/api/reader/read?what=${key}&reader=${encodeURIComponent(reader)}`, 90_000);
  const save = (key, value) => run(() => change("/api/reader/change", { what: key, reader, value: String(value) }));
  const helper = (action, extra = {}) => run(() => change("/api/helper", { what, action, reader, ...extra }));
  const pick = (label, key, value, options, detail) =>
    row(label, detail, select(label, value, options, next => save(key, next)));
  const toggle = (label, key, checked, detail) => pick(label, key, checked ? "on" : "off", [["on", translated("On")], ["off", translated("Off")]], detail);
  const chooseFile = (app, title, accept) => {
    const fit = select(translated("Photo fit"), "crop", [["crop", translated("Crop")], ["pad", translated("Fit")]]);
    const album = h("input", { class: "field", placeholder: translated("Photos"), "aria-label": translated("Album"), maxLength: 60 });
    const field = h("input", { type: "file", accept, hidden: true, onchange: () => {
      const file = field.files[0];
      if (!file) return;
      const query = new URLSearchParams({ app, reader, name: file.name });
      if (app === "frame") {
        query.set("fit", fit.value);
        query.set("album", album.value);
      }
      run(() => upload(`/api/app/file?${query}`, file, sent => feedback(formatMessage("Uploading {0}", fileSize(sent)))));
    } });
    return h("div", { class: "actions" }, app === "frame" && [album, fit], field, primary(title, () => field.click()));
  };

  function display(data) {
    const paper = data.wallpaper;
    const pictures = paper.pictures;
    const current = pictures.find(p => p.name === paper.chosen);
    return [
      group(pick(translated("Appearance"), "sleep.appearance", data.appearance, [["light", translated("Light")], ["dark", translated("Dark")], ["auto", translated("Automatic")]]),
        pick(translated("Sleep after"), "sleep.after", data.after_minutes, data.after_choices.map(n => [n, formatMessage("{0} minutes", n)])),
        toggle(translated("Stay in Cobalt when asleep"), "sleep.stay", data.stay)),
      h("h3", null, translated("Sleep wallpaper")),
      group(pick(translated("Wallpaper"), "wallpaper.choose", paper.chosen, pictures.map(p => [p.name, p.title || p.name]), current?.hint),
        toggle(translated("Border"), "wallpaper.border", paper.border),
        pick(translated("Logo position"), "wallpaper.logo", paper.logo, [["top", translated("Top")], ["bottom", translated("Bottom")]])),
      h("div", { class: "pictures" }, pictures.filter(p => p.name.startsWith("cobalt.")).map(p =>
        h("button", { type: "button", "aria-pressed": String(p.chosen), onclick: () => save("wallpaper.choose", p.name) },
          h("img", { src: `/api/reader/picture?name=${encodeURIComponent(p.name)}`, alt: "" }), p.title))),
      chooseFile("wallpaper", translated("Add wallpaper"), "image/jpeg,image/png"),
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
          return change("/api/dictionaries/install", { reader, upload: got.upload });
        });
      } });
      return [h("p", { class: "quiet" }, formatMessage("{0} of {1} files · {2} used", data.files, data.most_files, fileSize(data.bytes))),
        group(data.dictionaries.map(item => row(item.name, fileSize(item.bytes), button(translated("Remove"), () => {
          if (confirm(formatMessage("Remove {0} from {1}?", item.name, reader))) run(() => change("/api/dictionaries/remove", { reader, name: item.name }, 250_000));
        })))),
        h("div", { class: "actions" }, file, primary(translated("Add dictionary"), () => file.click()), translated("Choose a .tsv or StarDict .zip file."))];
    }
    if (what === "updates") return [group(
      pick(translated("Update channel"), "updates.channel", data.channel, [["stable", translated("Stable")], ["beta", translated("Beta")]]),
      toggle(translated("Update Cobalt automatically"), "updates.cobalt", data.cobalt),
      toggle(translated("Update apps automatically"), "updates.apps", data.apps)),
      h("div", { class: "actions" }, button(translated("Check for updates"), () => save("updates.now", "")))];
    if (what === "lastbackup") return [group(row(translated("Last backup"), data.taken ? new Date(data.taken).toLocaleString(language) : translated("No backup yet"),
      data.bytes ? fileSize(data.bytes) : null)), h("div", { class: "actions" },
      primary(translated("Back up now"), () => helper("backup", { what: "reader" })),
      button(translated("Repair reader"), () => {
        if (confirm(formatMessage("Back up and repair {0}?", reader))) helper("repair",{what:"reader"});
      }),
      data.taken && button(translated("Restore backup"), () => {
        if (confirm(formatMessage("Restore the latest backup to {0}? This replaces the current data on the Kobo.", reader))) helper("restore", { what: "reader" });
      }))];
    if (what === "timezone") {
      const [zone, list, wifi] = data;
      return [group(row(translated("Time zone"), null, select(translated("Time zone"), zone.zone?.id || "",
        [["", translated("Automatic")], ...list.zones.map(z => [z.id, z.id])], id => save(id ? "timezone.set" : "timezone.clear", id))),
        wifi.supported && row(translated("Keep Wi-Fi on"), wifi.pending_restart && translated("Restart your reader to finish."),
          select(translated("Keep Wi-Fi on"), String(wifi.on), [["true", translated("On")], ["false", translated("Off")]],
            value => run(() => change("/api/reader/wifi/set", { reader, on: value === "true" })))))];
    }
    if (what === "flashcards") return ankiPanel(reader);
    if (what === "birds") {
      const source = h("input", { class: "field", type: "url", placeholder: translated("Station URL"), "aria-label": translated("Station URL"), value: data.source ?? "" });
      return [group(row(translated("Birds listener"), data.cause || data.state, data.running ? button(translated("Stop"), () => helper("stop")) :
        [source, primary(translated("Listen"), () => helper("listen", { source: source.value }))]))];
    }
    if (what === "sidekick") return [group(
      row(translated("Sidekick helper"), data.running ? (data.watching ? translated("Reader connected") : translated("Running")) : translated("Stopped"),
        data.running ? button(translated("Stop"), () => helper("stop")) : primary(translated("Start"), () => helper("run"))),
      row(translated("Reader pairing"), translated("Connect Sidekick, Deck, Books, Paperterm and Browse to this computer."), button(translated("Pair"), () => {
        if (confirm(formatMessage("Use this computer for Sidekick, Deck, Books, Paperterm and Browse on {0}?", reader))) helper("pair");
      })),
      data.running && row(translated("Check the connection"), translated("Open Sidekick on your paired Kobo."), button(translated("Send test question"), () => helper("test"))))];
    if (what === "paperterm") return [group(row("Paperterm", data.listener?.stream ? translated("Streaming") :
      data.paired && data.reaches ? translated("Paired") : translated("Pair this computer to use the terminal on your Kobo."),
      button(translated("Pair"), () => helper("pair")), data.listener?.stream && button(translated("Stop stream"), () => helper("stop"))))];
    const folder = h("input", { class: "field", placeholder: translated("Folder path inside your home folder"), "aria-label": translated("Folder path") });
    if (what === "sync") {
      const which = select(translated("Sync folder"), "vault", [["vault", translated("Vault")], ["frame", translated("Frame")], ["books", translated("Books")], ["out", translated("Out")]]);
      return [group(row(translated("Folder sync"), data.running ? translated("Running") : data.set_up === false ? translated("Not set up") : translated("Stopped"),
        data.running ? [button(translated("Pause"), () => helper("pause")), button(translated("Resume"), () => helper("resume")), button(translated("Stop"), () => helper("stop"))]
          : data.set_up !== false && button(translated("Start"), () => helper("run"))),
        (data.folders ?? []).map(f => row(f.path, f.state))),
        h("div", { class: "actions" }, folder, which, primary(translated("Set up sync"), () => helper("setup", { folder: folder.value, which: which.value })))];
    }
    const items = data.photos || data.scores || data.notes || [];
    return [
      what === "vault" ? h("div", { class: "actions" }, folder,
        ...["Compare", "Send notes"].map(label => button(translated(label), () => run(() =>
          change("/api/app/push", { reader, app: "vault", folder: folder.value, plan: label === "Compare" })))))
        : chooseFile(what, what === "frame" ? translated("Add photo") : translated("Add score"), what === "frame" ? "image/jpeg,image/png" : "application/pdf,image/jpeg,image/png"),
      h("h3", null, formatMessage("On {0} · {1}", reader, items.length)),
      group(items.map(item => row(item.title || item.name || item.path || item.id,
        item.album || (item.pages ? formatMessage("{0} pages", item.pages) : item.synced ? translated("Synced") : null),
        !item.synced && button(translated("Remove"), () => {
          if (confirm(formatMessage("Remove {0} from {1}?", item.title || item.name || item.path || item.id, reader))) save(`${what}.rm`, item.id);
        })))),
    ];
  }

  const ui = { h, translated, formatMessage, shape, button, primary, select, reader, desk, change, upload, feedback, run, openPanel, volumes:view.state.readers };
  async function load(result = "", failed = false) {
    try {
      if (service) {
        const send = await ask("/api/send");
        const state = view.state.daemon ? await change("/api/service", { action: "status" }) : null;
        content.replaceChildren(group(
          row("Cobalt", state ? formatMessage("Running in the background · PID {0}", state.pid) : translated("Running in this window"), state && button(translated("Stop service"), async () => {
            if (!confirm(translated("Stop Cobalt after current work finishes? Background delivery by this service will stop."))) return;
            try {
              await change("/api/service", { action: "stop" });
              lose();
            } catch (error) { feedback(error.message, true); }
          })),
          state && row(translated("Start at login"), translated("Run the web service without opening a tab."), select(translated("Start at login"), state.login ? "on" : "off",
            [["on", translated("On")], ["off", translated("Off")]], next => run(() => change("/api/service", { action: next === "on" ? "enable" : "disable" })))),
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
          row(translated("Companion version"), view.state.computer.kobo,button(translated("Update"),() => {
            if (confirm(translated("Update Cobalt on this computer? Reopen the service after updating."))) run(() => change("/api/update"));
          })),
          row(translated("File delivery"), formatMessage("{0} waiting", send.waiting.length), link(translated("Transfers"), "send")),
          row(translated("Sidekick"), send.helper?.said || translated("Checks pairing while Cobalt runs."),
            h("a", { href: "#tools", class: "button", onclick: () => { desk.tool = "sidekick"; } }, translated("Manage"))),

          row(translated("Folder sync and Birds"), translated("Manage listeners and shared folders."), h("a", { href: "#tools", class: "button", onclick: () => { desk.tool = "sync"; } }, translated("Reader tools")))),
          h("p", { class: "quiet service-note" }, translated("Only this computer can open the dashboard. To reopen it, run"), " ", h("code", null, "kobo daemon open"), "."));
      } else if (spec) {
        if (!reader && !spec.local) {
          content.replaceChildren(h("p",null,translated("Set up a Kobo to use these controls.")));
        } else if (what === "deck") {
          content.replaceChildren(deckPanel(ui,await change("/api/deck",{action:"show"})));
        } else if (what === "accounts") {
          const accounts = desk.accounts.length ? desk.accounts : await loadAccounts();
          content.replaceChildren(accountsPanel(ui,accounts));
        } else {
          const live = h("div");
          content.replaceChildren(live);
          if (spec.tasks) {
            const tasks = renderTasks(ui,spec.tasks);
            content.append(what === "flashcards" ? h("details",{class:"whole"},h("summary",null,translated("Collection tools")),tasks) : tasks);
          }
          if (what === "musicstand") content.append(h("div",{class:"actions"},
            button(translated("Install models"),() => helper("models")),
            button(translated("Install band model"),() => helper("models",{band:true})),
            button(translated("Remove models"),() => { if (confirm(translated("Remove the transcription models?"))) helper("remove-models"); })));
          if (spec.read || what === "flashcards") {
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
        if (what === "dictionaries") data = await ask(`/api/dictionaries?reader=${encodeURIComponent(reader)}`, 100_000);
        else if (what === "timezone") data = await Promise.all([read("timezone"), read("zones"),
          ask(`/api/reader/wifi?reader=${encodeURIComponent(reader)}`, 90_000)]);
        else data = await read(what);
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
  "Installing Cobalt": "Cobalt is installed.",
  "Installing Cobalt again": "Cobalt is installed again.",
  "Updating Cobalt": "Cobalt is updated.",
  "Removing Cobalt": "Cobalt is removed.",
};

function drawReader() {
  const local = view.reader;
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
      done: translated(DONE[local.job.title] ?? "Done."),
      waiting: translated("Leave the reader plugged in."),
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
  if (local.plan?.volume === chosen.reader.volume) return slot.replaceChildren(...planView(chosen.reader, local.plan).filter(Boolean));
  local.plan = null;
  slot.replaceChildren(...oneReader(chosen).filter(Boolean));
}

function noReader() {
  const missing = absence(view.state);
  const mac = view.state.computer.os === "macos";
  if (missing.kind === "blocked") {
    return [
      h("h2", null, translated("This computer is not letting Cobalt read the reader.")),
      !mac && h("p", { class: "reading" }, translated("Check that your account may open the Kobo’s drive, then unplug it and plug it in again.")),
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
      h("div", { class: "signal", role: "status" }, translated("Waiting for USB")),
      h("h2", null, translated("Set up your Kobo")),
      h("p", null, translated("Plug in your Kobo with a USB data cable and tap Connect on its screen.")))),
    view.state.computer.os === "windows" && !view.state.computer.release &&
      h("p", { class: "service-note" }, translated("For the first USB installation on Windows, use the browser installer. Then return here to manage the reader."), " ",
        h("a", { href: "https://bandarlabs.github.io/Cobalt/install/", target: "_blank", rel: "noopener noreferrer" }, translated("Install Cobalt"))),
    h("h3", null, translated("Next steps")),
    group(row(translated("Review the installation"), translated("Check your model and firmware before you install.")),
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
        h("div", { class: "does" }, button(translated("Choose"), () => { view.volume = reader.volume; view.reader.notice = ""; drawReader(); drawApps(); }))))),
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
    linking && note(translated("This computer has not been set up to send to this Kobo.")),
    standing.primary && !locked && note(sentence(reader.untested)),
    locked && note(translated("This reader's storage is mounted read-only, so nothing can be written to it. Eject it, unplug it, restart the reader and connect it again."), true),
    note(local.error, true),
    h("div", { class: "actions" },
      !locked && standing.primary === "install" && primary(translated("Install Cobalt"), () => plan(false)),
      !locked && standing.primary === "update" && primary(formatMessage("Update to {0}", computer.release), () => plan(false)),
      linking && primary(translated("Link this computer"), () => plan(false)),
      !locked && standing.repair && !linking && button(translated("Install again"), () => plan(false)),
      !locked && standing.removable && button(translated("Remove Cobalt"), () => plan(true)),
      computer.ejects && button(translated("Eject"), () => eject(reader))),
    (reader.cobalt || among) && h("p", { class: "after" },
      reader.cobalt && h("a", { href: "#apps" }, translated("The apps on this reader")),
      among && plain(translated("Choose another reader"), () => { view.volume = null; drawReader(); drawApps(); })),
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
closer.back = button(translated("Previous"), () => lookCloser(closer.index - 1));
closer.on = button(translated("Next"), () => lookCloser(closer.index + 1));
closer.close = button(translated("Close"), () => closer.dialog.close());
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
const appsBack = h("p", { class: "back", hidden: true }, h("a", { href: "#apps" }, translated("All apps")));
appsTitle.before(appsBack);

const search = h("input", {
  class: "field",
  type: "search",
  id: "find-app",
  placeholder: translated("Name or what it is for"),
  autocomplete: "off",
  oninput: () => { view.apps.query = search.value; drawShelves(); },
});
const appsHead = h("div");
const appsTools = h("div", { class: "toolbar" }, h("div", { class: "grow" }, h("label", { class: "over", htmlFor: "find-app" }, translated("Find an app")), search));
const appsBody = h("div");
slots.apps.append(appsHead, appsTools, appsBody);

// The reader the Apps place is about, when it is one with Cobalt on it.
function appsReader() {
  const chosen = view.state ? chosenReader(view.state.readers, view.volume) : { kind: "none" };
  if (chosen.kind === "none" && selected()) return { wifi: selected(), model: selected() };
  return chosen.kind === "one" && chosen.reader.cobalt ? chosen.reader : null;
}

function drawApps() {
  const local = view.apps;
  const reader = appsReader();
  const key = reader?.wifi ? `wifi:${reader.wifi}` : (reader ? `${reader.volume} ${reader.cobalt.cobalt_version}` : "");
  if (key !== local.key) {
    Object.assign(local, { key, installed: null, catalog: null, problem: "", removing: null, said: "" });
    if (reader && view.place === "apps") loadApps();
  }
  const chosen = view.state ? chosenReader(view.state.readers, view.volume) : { kind: "none" };
  const busy = Boolean(local.job?.running);
  const needs = reader ? "" : installingNeeds(chosen, view.state);
  // Which reader this is about is said over the shelves. On an app's page
  // it is said only when more than one is connected, which is the one time
  // the button under the app's name could be about the wrong one.
  const naming = reader && (!view.app || reader.wifi || view.state.readers.length > 1);
  appsHead.replaceChildren(...[
    naming && h("p", { class: "quiet" }, reader.wifi ? `${reader.wifi} · ${translated("Wi-Fi")}` : formatMessage("{0}, Cobalt {1}, {2} catalog.", reader.model, reader.cobalt.cobalt_version, channelLabel(reader.cobalt.channel))),
    needs && h("p", { class: "quiet" }, translated(needs)),
    !view.app && pictureNote([]),
    local.job && h("div", { class: "strip" },
      h("p", null, h("strong", null, busy ? jobLabel(local.job) : local.job.ok ? translated("Finished.") : translated("Not everything was installed."))),
      busy && h("div", { class: "working", role: "progressbar", "aria-label": jobLabel(local.job) }),
      said(local.job.text),
      !busy && h("div", { class: "actions" }, button(translated("Dismiss"), () => { local.job = null; drawApps(); }))),
    !local.job && local.said && note(local.said),
    local.problem && h("div", { class: "note wrong" }, h("p", null, prose(local.problem)), h("p", null, plain(translated("Try again"), loadApps))),
    local.changed && !busy && reader && h("div", { class: "note" },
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
  const shelves = storeShelves(view.store, reader ? local.installed : null, reader ? local.catalog : null, local.query, storeText, language);
  const typed = local.query.trim();
  const busy = Boolean(local.job?.running) || local.loading;
  if (typed !== "" && shelves.found === 0) {
    return appsBody.replaceChildren(h("p", { class: "reading" }, formatMessage("No app matches “{0}”.", typed)));
  }
  const held = shelves.onReader;
  appsBody.replaceChildren(...[
    typed === "" && h("nav", { class: "jump", "aria-label": translated("Kinds of app") },
      shelves.groups.map(group => plain(translated(group.title), () => document.getElementById(`group-${group.id}`)?.scrollIntoView({ block: "start" })))),
    held && !(typed !== "" && held.length === 0) && h("section", { class: "part" },
      h("h2", null, translated("On this reader")),
      shelves.updates.length > 1 && typed === "" && h("p", null, button(formatMessage("Update all {0}", shelves.updates.length), () => installApps(reader, shelves.updates), { disabled: busy })),
      held.length > 0
        ? h("ul", { class: "shelf" }, held.map(app => tile(app, app.update ? tileStanding(app, formatMessage) : app.installed_version)))
        : h("p", { class: "quiet" }, translated("No apps are on this reader yet; open one below to install it."))),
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

const picker = h("input", { type: "file", hidden: true, onchange: () => { if (picker.files[0]) receive(picker.files[0]); picker.value = ""; } });
const address = h("input", { class: "field", type: "url", id: "web-address", placeholder: "https://", autocomplete: "off", spellcheck: false });
const sendTo = h("div", { class: "part" });
const fileArea = h("div");
const addressSaid = h("div");
const queueArea = h("div");
function buildSendForm() {
  slots.send.replaceChildren(
    sendTo,
    h("div", { class: "part" }, h("h2", null, translated("A file")), picker, fileArea),
    h("div", { class: "part" },
      h("h2", null, translated("A web article")),
      h("form", { noValidate: true, onsubmit: event => { event.preventDefault(); sendAddress(); } },
        h("label", { class: "over", htmlFor: "web-address" }, translated("The page’s address")),
        h("div", { class: "row" }, address, h("button", { type: "submit", class: "button primary", id: "send-address" }, translated("Send")))),
      addressSaid),
    h("div", { class: "part" }, h("h2", null, translated("Waiting for the reader")), queueArea));
}
buildSendForm();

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


function drawSend() {
  const local = view.send;
  desk.drawAnki?.();
  const busy = Boolean(local.starting || local.job?.running || local.file.stage === "uploading");
  const saved = local.info?.readers ?? [];
  // With more than one saved there is no reader a send goes to by itself,
  // so one is always chosen, and it starts as the first.
  if (saved.length > 1 && !saved.some(reader => reader.name === local.reader)) local.reader = saved[0].name;
  if (saved.length <= 1) local.reader = "";
  sendTo.replaceChildren(...[
    !local.info && h("p", { class: "quiet" }, translated("Looking for saved readers.")),
    local.info && saved.length === 0 && note(translated("No reader is saved on this computer yet; set one up in Reader first.")),
    saved.length === 1 && h("p", { class: "quiet" }, formatMessage("To “{0}”, over Wi-Fi.", saved[0].name)),
    saved.length > 0 && local.info?.reached && h("p", { class: "quiet" }, lastReached(local.info.reached, saved.length, Date.now(), formatMessage, language)),
    saved.length > 1 && h("p", null,
      h("label", { class: "over", htmlFor: "send-to" }, translated("Send to")),
      h("select", { class: "field", id: "send-to", onchange: event => { local.reader = event.target.value; } },
        saved.map(reader => h("option", { value: reader.name, selected: local.reader === reader.name }, reader.name)))),
  ].filter(Boolean));

  document.getElementById("send-address").disabled = busy;
  const mine = part => (local.jobFor === part ? local.job : null);
  fileArea.replaceChildren(...fileView(local.file, mine("file"), busy).filter(Boolean));
  addressSaid.replaceChildren(...[note(local.address.problem, true), sendStatus(mine("address"))].filter(Boolean));

  const waiting = local.info?.waiting ?? [];
  const background = local.info?.background;
  queueArea.replaceChildren(...[
    waiting.length === 0 && h("p", { class: "quiet" }, translated("Nothing is waiting.")),
    waiting.length > 0 && h("ul", { class: "entries" }, waiting.map(item =>
      h("li", null,
        h("div", null, h("span", { class: "name" }, item.title)),
        h("p", { class: "about" }, waitingFacts(item, saved.length, Date.now(), formatMessage, language)),
        // A kobo command from before things could be removed gives them no
        // name to remove them by, and then nothing is offered.
        item.id && h("div", { class: "does" }, button(translated("Remove"), () => forgetWaiting(item), { disabled: busy || local.removing, "aria-label": formatMessage("Remove {0} from the queue", item.title) }))))),
    waiting.length > 0 && h("div", { class: "actions" }, primary(translated("Send now"), () => startSend("queue", "/api/send/queue", {}), { disabled: busy })),
    note(local.queueProblem, true),
    sendStatus(mine("queue")),
    view.state?.daemon && h("p", { class: "quiet" }, translated("Cobalt keeps sending while the service runs.")),
    !view.state?.daemon && background?.supported && h("p", null, h("label", null,
      h("input", { type: "checkbox", checked: background.on, disabled: local.settingBackground, onchange: event => setBackground(event.target.checked) }),
      " ", translated("Keep sending when this page is closed"))),
    note(local.backgroundProblem, true),
    local.info?.history?.length > 0 && h("h3", null, translated("Recent transfers")),
    (local.info?.history ?? []).map(item => row(item.title, item.note || new Date(item.at * 1000).toLocaleString(language), transferOutcome(item.outcome))),

  ].flat().filter(Boolean));
}

// Takes one waiting thing out of the queue without sending it.
async function forgetWaiting(item) {
  const local = view.send;
  if (local.removing) return;
  local.removing = true;
  drawSend();
  try {
    local.info = await change("/api/send/forget", { id: item.id });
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
  if (job) return [!(job.ok && keptWaiting(job.text, formatMessage)) && h("p", null, h("strong", null, job.running ? jobLabel(job) : job.ok ? translated("Sent.") : formatMessage("{0} did not finish.", jobLabel(job)))), sendStatus(job), !job.running && h("div", { class: "actions" }, button(translated("Send another file"), again))];
  if (file.stage === "uploading") {
    if (!file.size) return [h("p",null,translated("Preparing") + " " + file.name + "…"), h("progress",null)];
    return [h("p", null, formatMessage("Handing over {0}, {1}.", file.name, fileSize(file.size))), h("progress", { max: file.size, value: file.sent })];
  }
  if (file.stage === "asking") {
    const go = more => startSend("file", "/api/send/start", { upload: file.upload, reader:file.reader, ...more });
    if (file.app?.name === "flashcards") return [
      h("p",{class:"reading"}, formatMessage("Sending {0} replaces every deck on your Kobo. Your review log is kept.", file.name)),
      h("div",{class:"actions"},primary(translated("Replace all decks"),() => go({to:"flashcards",replace:true}),{disabled:busy}),button(translated("Cancel"),again,{disabled:busy})),
    ];
    if (file.choices) {
      return [
        h("p", { class: "reading" }, formatMessage("{0} could go to more than one app.", file.name)),
        h("ul", { class: "choices" }, file.choices.map(app =>
          h("li", null, h("label", null,
            h("input", { type: "radio", name: "send-app", value: app.name, checked: file.to === app.name, onchange: () => { file.to = app.name; drawSend(); } }),
            h("span", null, h("strong", null, translated(app.title)), formatMessage(", for {0}", translated(app.purpose))))))),
        h("div", { class: "actions" }, primary(translated("Send"), () => go({ to: file.to }), { disabled: !file.to || busy }), button(translated("Cancel"), again)),
      ];
    }
    return [
      h("p", { class: "reading" }, formatMessage("{0} keeps one {1} at a time, so sending {2} replaces the {3} on the reader.", translated(file.app.title), translated(file.app.replaces), file.name, translated(file.app.replaces))),
      h("div", { class: "actions" }, primary(translated("Replace it and send"), () => go({ to: file.app.name, replace: true }), { disabled: busy }), button(translated("Cancel"), again)),
    ];
  }
  const zone = h("div", { class: "drop" },
    note(file.problem, true),
    h("p", null, button(translated("Choose a file"), () => picker.click(), { disabled: busy }), " ", translated("or drag one onto this box.")));
  zone.addEventListener("dragover", event => { event.preventDefault(); zone.classList.add("over"); });
  zone.addEventListener("dragleave", () => zone.classList.remove("over"));
  zone.addEventListener("drop", event => { event.preventDefault(); zone.classList.remove("over"); if (event.dataTransfer.files[0] && !busy) receive(event.dataTransfer.files[0]); });
  return [zone];
}

async function receive(chosen, reader = view.send.reader, fromDownloads = false) {
  const local = view.send;
  if (local.starting || local.job?.running || local.file.stage !== "idle") return;
  if (local.jobFor === "file") { local.job = null; local.jobFor = ""; }
  const refusal = !fromDownloads && uploadRefusal(chosen, view.state?.computer.upload_limit, formatMessage);
  if (refusal) { local.file = { stage: "idle", name:chosen.name, problem: refusal }; return drawSend(); }
  local.file = { stage: "uploading", name: chosen.name, size: chosen.size, sent: 0 };
  drawSend();
  try {
    const got = fromDownloads ? await change("/api/anki/downloads",{action:"import",name:chosen.name}) :
      await upload(`/api/send/file?name=${encodeURIComponent(chosen.name)}`, chosen, sent => { local.file.sent = sent; drawSend(); });
    if (!got.choices && !got.app?.replaces) return startSend("file", "/api/send/start", { upload: got.upload, reader });
    local.file = { stage: "asking", reader, name: got.name, upload: got.upload, app: got.app, choices: got.choices, to: null };
  } catch (error) {
    local.file = { stage: "idle", name:chosen.name, problem: error.message };
  }
  drawSend();
}

function sendAddress() {
  const local = view.send;
  const { address: wanted, problem } = webAddress(address.value);
  local.address.problem = problem;
  if (!wanted) return drawSend();
  startSend("address", "/api/send/address", { url: wanted }).then(started => { if (started) address.value = ""; });
}

async function startSend(part, path, body) {
  const local = view.send;
  try {
    if (local.starting || local.job?.running) return false;
    local.starting = true;
    drawSend();
    const { job } = await change(path, { reader: local.reader, ...body });
    local.starting = false;
    local.jobFor = part;
    local.job = follow(job, drawSend, loadSend);
    if (part === "file") {
      local.job.fileName = local.file.name;
      local.file = { stage:"idle" };
    }
    drawSend();
    return true;
  } catch (error) {
    local.starting = false;
    if (part === "address") local.address.problem = error.message;
    else if (part === "file") local.file = { stage: "idle", name:local.file.name, problem: error.message };
    else { local.jobFor = "queue"; local.job = { title: translated("Sending what is waiting"), running: false, ok: false, text: `kobo: ${error.message}\n` }; }
    drawSend();
    return false;
  }
}

async function loadSend() {
  try {
    view.send.info = await ask("/api/send");
  } catch {
    view.send.info ??= { readers: [], waiting: [] };
  }
  drawSend();
}

// The whole page.

function show({ place, app }) {
  if (place !== "tools") slots.tools.replaceChildren();
  // Coming back to the shelves from an app's page lands where the owner
  // was looking, and an app's page opens at its top.
  const leavingShelves = view.place === "apps" && !view.app;
  if (leavingShelves) view.shelvesAt = scrollY;
  const returning = place === "apps" && !app && view.app;
  view.place = place;
  view.app = app;
  document.querySelector("main").dataset.place = place;
  for (const name of [...PLACES, "lost"]) document.getElementById(`place-${name}`).hidden = view.lost ? name !== "lost" : name !== place;
  for (const link of document.querySelectorAll(".places a")) {
    if (!view.lost && link.dataset.place === place) link.setAttribute("aria-current", "page");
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
  if (place === "reader") refreshVisibleReader();
  if (place === "send") loadSend();
}

function lose() {
  if (view.lost) return;
  view.lost = true;
  show(view);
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
    // One missed answer is a busy moment. Three in a row is a server that
    // has gone.
    view.misses += 1;
    if (view.misses >= 3) lose();
    return;
  }
  const text = JSON.stringify(state);
  if (text === view.stateText) return;
  const first = view.state === null;
  view.state = state;
  view.stateText = text;
  if (state.readers.length > 0) view.reader.notice = "";
  document.getElementById("colophon").replaceChildren(`kobo ${state.computer.kobo} · `,h("a",{href:"/font-licenses.txt",target:"_blank",rel:"noopener"},translated("Fonts")));
  if (first) resume(state.jobs);
  if (first || view.savedKey !== JSON.stringify(state.saved)) {
    view.savedKey = JSON.stringify(state.saved);
    openPanel();
    refreshVisibleReader();
  }
  drawReader();
  drawApps();
}

// Picks up jobs that were already running when the page was opened.
function resume(jobs) {
  const reader = runningJob(jobs, "reader");
  if (reader && /app/.test(reader.title)) view.apps.job = follow(reader.id, drawApps, () => { view.apps.changed = true; loadApps(); });
  else if (reader) {
    view.reader.job = follow(reader.id, drawReader, refresh);
    Object.assign(view.reader.job, { title: reader.title, volume: reader.volume, setup: reader.setup });
  }
  const sending = runningJob(jobs, "send");
  if (sending) {
    view.send.jobFor = /waiting/.test(sending.title) ? "queue" : /article/.test(sending.title) ? "address" : "file";
    view.send.job = follow(sending.id, drawSend, loadSend);
  }
}

addEventListener("hashchange", () => show(routeFor(location.hash)));
// Closing the window does not stop what is running: the command behind it
// finishes the job before it exits. The browser's own question is still
// asked, because an owner who closes the tab mid-install should do it
// knowing the reader is being written to.
addEventListener("beforeunload", event => {
  if ([view.reader.job, view.apps.job, view.send.job].some(job => job?.running)) event.preventDefault();
});
// Tells the server the window is closing, so it can stop without waiting
// out its idle limit. Sent so that it outlives the page it is sent from.
addEventListener("pagehide", () => {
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
  if (document.hidden || view.lost || view.place !== "reader" || view.reader.renaming ||
      view.reader.forgetting || view.reader.adding || view.reader.job || !selected() ||
      view.state.readers.length || view.state.awaiting) return;
  locate();
}
addEventListener("visibilitychange", refreshVisibleReader);
setInterval(refreshVisibleReader, 60_000);
