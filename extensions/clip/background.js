// Send to Kobo: the toolbar button, its keyboard shortcut and the
// right-click menu, and the hand-off to Cobalt's kobo command on this
// computer, which makes the article and sends it.
//
// The extension reads the page as the owner sees it and nothing else. It
// has no network access of its own and keeps no record of what was sent.

const api = globalThis.browser ?? globalThis.chrome;

// The host `kobo clip install` registers with the browser.
const HOST = "io.github.bandarlabs.cobalt_clip";

const MENUS = [
  { id: "send-page", title: "Send page to Kobo", contexts: ["page"] },
  { id: "send-link", title: "Send link to Kobo", contexts: ["link"] },
  { id: "send-selection", title: "Send selection to Kobo", contexts: ["selection"] }
];

// Menus are made again on every start: a browser that restarted an event
// page without them would show none, and one that kept them would refuse
// a second item with the same id.
function makeMenus() {
  api.contextMenus.removeAll(() => {
    for (const menu of MENUS) api.contextMenus.create(menu);
  });
}

// Says hello to Cobalt's kobo command and closes the connection when it
// answers. Nothing is sent; the command only notes that the extension got
// through, which is how Cobalt's window learns the extension was loaded and
// stops saying there is a step left.
function greet() {
  let port;
  try {
    port = api.runtime.connectNative(HOST);
  } catch {
    return;
  }
  port.onMessage.addListener(() => port.disconnect());
  // Read so the browser does not log a host that is not set up yet as an
  // error nobody looked at.
  port.onDisconnect.addListener(() => void api.runtime.lastError);
  port.postMessage({ type: "hello" });
}

function started() {
  makeMenus();
  greet();
}

api.runtime.onInstalled.addListener(started);
api.runtime.onStartup.addListener(started);

// Runs inside the page. It must stand alone: the browser copies its source
// into the tab, so nothing outside it is in reach.
function capturePage() {
  const HIDDEN = "data-send-to-kobo-hidden";
  const live = document.documentElement;
  const marked = [];
  for (const element of live.querySelectorAll("body *")) {
    const style = getComputedStyle(element);
    if (style.display === "none" || style.visibility === "hidden" || element.hidden) {
      element.setAttribute(HIDDEN, "");
      marked.push(element);
    }
  }
  const copy = live.cloneNode(true);
  for (const element of marked) element.removeAttribute(HIDDEN);

  // Pictures as the page shows them now: a lazy picture's real address is
  // in currentSrc once it has loaded, and in a data attribute before.
  const liveImages = live.querySelectorAll("img");
  const copiedImages = copy.querySelectorAll("img");
  copiedImages.forEach((image, index) => {
    const shown = liveImages[index];
    const lazy = ["data-src", "data-lazy-src", "data-original", "data-url", "data-hi-res-src"]
      .map(name => image.getAttribute(name))
      .find(value => value && !value.startsWith("data:"));
    const current = shown && shown.currentSrc;
    const source = current && !current.startsWith("data:") ? current : lazy;
    if (source) {
      image.setAttribute("src", new URL(source, document.baseURI).href);
      image.removeAttribute("srcset");
      image.removeAttribute("sizes");
    }
  });
  for (const source of copy.querySelectorAll("picture source")) source.remove();
  for (const element of copy.querySelectorAll(`[${HIDDEN}], script, template`)) element.remove();

  return {
    url: location.href,
    title: document.title,
    html: "<!DOCTYPE html>\n" + copy.outerHTML
  };
}

function notify(id, title, message) {
  // Cleared and made again rather than updated, which every browser here
  // can do.
  api.notifications.clear(id, () => {
    api.notifications.create(id, {
      type: "basic",
      iconUrl: api.runtime.getURL("icons/icon-128.png"),
      title,
      message
    });
  });
}

// The toolbar button carries the outcome too. Notifications are the
// browser's to show, and a computer with them turned off for the browser
// showed nothing at all: a click looked like it did nothing. The badge and
// the button's tooltip need no permission and are always drawn.
const BADGES = {
  sending: { text: "\u2026", color: "#5f5f5f" },
  landed: { text: "\u2713", color: "#2e6b3a" },
  waiting: { text: "\u2713", color: "#5f5f5f" },
  failed: { text: "!", color: "#b3261e" }
};

const DEFAULT_TITLE = "Send page to Kobo";

// How long an outcome stays on the button before it goes back to plain.
const BADGE_FOR_MS = 8000;

let badgeTimer = null;

function badge(state, sentence) {
  const shown = BADGES[state];
  clearTimeout(badgeTimer);
  api.action.setBadgeBackgroundColor({ color: shown.color });
  api.action.setBadgeText({ text: shown.text });
  api.action.setTitle({ title: sentence });
  if (state === "sending") return;
  badgeTimer = setTimeout(() => {
    api.action.setBadgeText({ text: "" });
    api.action.setTitle({ title: DEFAULT_TITLE });
  }, BADGE_FOR_MS);
}

// One outcome, said on the button and in a notification.
function tell(id, state, title, message) {
  badge(state, message ? `${title}: ${message}` : title);
  notify(id, title, message);
}

function failed(message) {
  tell(`send-to-kobo-${Date.now()}`, "failed", "Could not send to your Kobo", message);
}

const NOT_SET_UP =
  "Cobalt's kobo command is not set up for this browser. In a terminal, run kobo clip install.";

// What kobo says an article that landed did. A copy sent again replaces
// the one on the reader, and saying it landed hid that from the owner. A
// kobo too old to say is read as it always was.
const LANDINGS = {
  updated: "Updated on your Kobo",
  already: "Already on your Kobo"
};

function send(ask) {
  const id = `send-to-kobo-${Date.now()}`;
  tell(id, "sending", "Sending to your Kobo", ask.title || ask.url);
  let finished = false;
  let port;
  try {
    port = api.runtime.connectNative(HOST);
  } catch {
    tell(id, "failed", "Could not send to your Kobo", NOT_SET_UP);
    return;
  }
  port.onMessage.addListener(reply => {
    if (reply.type !== "done") return;
    finished = true;
    if (reply.outcome === "landed") {
      tell(id, "landed", LANDINGS[reply.landing] || "Landed on your Kobo", reply.title);
    } else if (reply.outcome === "waiting") {
      tell(id, "waiting", "Waiting for your Kobo", reply.message);
    } else {
      tell(id, "failed", "Could not send to your Kobo", reply.message);
    }
    port.disconnect();
  });
  port.onDisconnect.addListener(() => {
    if (!finished) tell(id, "failed", "Could not send to your Kobo", NOT_SET_UP);
  });
  port.postMessage(ask);
}

function isWebPage(url) {
  return /^https?:\/\//i.test(url || "");
}

// Reads the page in `tab` as the owner sees it and sends it. The browser
// lets the extension into a tab only for the moment the owner asks, by the
// button, the shortcut or the menu, so this is called from nowhere else.
function sendPage(tab, url) {
  if (!tab || !isWebPage(url)) {
    failed("Only web pages can be sent.");
    return;
  }
  api.scripting
    .executeScript({
      target: { tabId: tab.id },
      func: capturePage
    })
    .then(results => {
      const page = results && results[0] && results[0].result;
      // A page the browser will not let extensions read is fetched by the
      // computer instead, as a link would be.
      send(page || { url, title: tab.title || "" });
    })
    .catch(() => send({ url, title: tab.title || "" }));
}

// Runs inside the frame the owner selected in. It must stand alone, as
// capturePage does. Returns the selection as HTML, or "" when nothing that
// reads is selected.
function captureSelection() {
  const chosen = getSelection();
  if (!chosen || chosen.rangeCount === 0) return "";
  const box = document.createElement("div");
  for (let index = 0; index < chosen.rangeCount; index += 1) {
    box.appendChild(chosen.getRangeAt(index).cloneContents());
  }
  // Addresses are made whole here, where the frame's own address is known:
  // the computer reads them against the page's, which a frame may not share.
  const whole = address => {
    try { return new URL(address, document.baseURI).href; } catch { return null; }
  };
  for (const [selector, attribute] of [["a[href]", "href"], ["img[src]", "src"], ["img[data-src]", "data-src"]]) {
    for (const element of box.querySelectorAll(selector)) {
      const made = whole(element.getAttribute(attribute));
      if (made) element.setAttribute(attribute, made);
      else element.removeAttribute(attribute);
    }
  }
  // Candidate lists would be read against the page too, and could win over
  // the image's own address, so they go: the image keeps the one made whole.
  for (const image of box.querySelectorAll("img")) {
    image.removeAttribute("srcset");
    image.removeAttribute("data-srcset");
  }
  for (const source of box.querySelectorAll("picture source")) source.remove();
  for (const element of box.querySelectorAll("script, template")) element.remove();
  if (!box.textContent.trim() && !box.querySelector("img")) return "";
  return box.innerHTML;
}

// The text the browser says was selected, as paragraphs of HTML. Used when
// the frame cannot be read, so the owner still gets what they chose.
function selectionTextAsHtml(text) {
  return (text || "")
    .split(/\n+/)
    .map(line => line.trim())
    .filter(line => line)
    .map(line => {
      const escaped = line
        .replace(/&/g, "&amp;")
        .replace(/</g, "&lt;")
        .replace(/>/g, "&gt;")
        .replace(/"/g, "&quot;");
      return `<p>${escaped}</p>`;
    })
    .join("");
}

// Send selection to Kobo. Only ever the selection: a frame that cannot be
// read falls back to the text the browser reports as selected, and with no
// selection at all nothing is sent. Sending the page instead would put a
// whole article on the reader when the owner chose two paragraphs.
function sendSelection(info, tab) {
  const url = info.pageUrl || (tab && tab.url);
  if (!tab || !isWebPage(url)) {
    failed("Only web pages can be sent.");
    return;
  }
  const title = tab.title || "";
  const sendText = () => {
    const selection = selectionTextAsHtml(info.selectionText);
    if (!selection) {
      failed("Nothing was selected.");
      return;
    }
    send({ kind: "selection", url, title, selection });
  };
  // The selection may be in a frame inside the page, and only that frame
  // holds it.
  const target = { tabId: tab.id };
  if (typeof info.frameId === "number") target.frameIds = [info.frameId];
  api.scripting
    .executeScript({ target, func: captureSelection })
    .then(results => {
      const selection = results && results[0] && results[0].result;
      if (selection) {
        send({ kind: "selection", url, title, selection });
      } else {
        sendText();
      }
    })
    .catch(sendText);
}

// One click on the toolbar button. The keyboard shortcut arrives here too:
// the manifest binds it to the button, so there is one way in and the
// browser's own shortcuts page is where the owner changes the keys.
api.action.onClicked.addListener(tab => sendPage(tab, tab && tab.url));

api.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === "send-link") {
    if (!isWebPage(info.linkUrl)) {
      failed("Only links to web pages can be sent.");
      return;
    }
    send({ url: info.linkUrl, title: info.linkText || info.selectionText || "" });
    return;
  }
  if (info.menuItemId === "send-selection") {
    sendSelection(info, tab);
    return;
  }
  sendPage(tab, info.pageUrl || (tab && tab.url));
});
