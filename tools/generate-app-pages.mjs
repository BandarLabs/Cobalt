import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { setupPanel } from "./app-page-setup.mjs";
import { thumbsFor } from "./app-thumbs.mjs";
import { collectRegistry } from "./app-registry.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const catalog = collectRegistry();
const systemApps = [
  {
    id: "launcher",
    display_name: "Launcher",
    summary: "Opens installed apps and always keeps a route back to the Kobo reader."
  },
  {
    id: "store",
    display_name: "App Store",
    summary: "Installs, updates, removes and reinstalls signed apps over Wi-Fi."
  },
  {
    id: "terminal",
    display_name: "Terminal",
    summary: "A shell with an on-screen keyboard."
  },
  {
    id: "settings",
    display_name: "Settings",
    summary: "Manage connections, display, sleep and updates. See which apps use the most space."
  }
];
const screenshots = {
  arxiv: ["arxiv.png", "Fields in Preprints with subject counts and a button to search arXiv"],
  audiobook: ["audiobook.png", "An audiobook player with cover art and playback controls on a Kobo"],
  backgammon: ["backgammon.png", "Backgammon on a Kobo in the middle of a game against the computer, with its last move marked on the board and described below it."],
  birds: ["birds.png", "A labelled collage of public-domain bird plates filling a Kobo screen."],
  brief: ["brief.png", "A numbered daily news brief on a Kobo"],
  browser: ["browser.png", "Browse showing the Wikipedia article on Earthrise, with its photograph and navigation controls below."],
  "calibre-web": ["calibre-web.png", "Six books from a home library in Library on a Kobo, each shown by its cover."],
  chat: ["chat.png", "An answer displayed for touch-friendly reading on a Kobo"],
  stash: ["stash.png", "Stash on a Kobo listing four unread Web Clipper articles by published date, with sort and filter buttons in the bar."],
  crossword: ["crossword.png", "Crossword grid on a Kobo with an answer filled in, the current clue above it and every clue below it."],
  deck: ["deck.png", "Deck paired with a computer, showing twelve pads such as Play or pause, Timer, Mail and Desk lamp."],
  draft: ["draft.png", "A page of a draft on a Kobo, the paragraph being written in black and the ones before it in grey."],
  fanshelf: ["fanshelf.png", "A followed work in Fanshelf with actions to read it or download new chapters."],
  fieldbook: ["fieldbook.png", "Fieldbook during an outing at Lake Merced, listing the birds logged so far with a Finish outing button."],
  flashcards: ["flashcards.png", "A Flashcards review showing the revealed answer with Again, Hard, Good and Easy rating buttons."],
  frame: ["frame.png", "Ansel Adams's The Tetons and the Snake River filling the Frame screen on a Kobo Clara BW."],
  gallery: ["components.png", "Cobalt typography and interface components on a Kobo"],
  grimoire: ["grimoire.png", "Grimoire initiative order showing the active combatant and round counter on a Kobo."],
  gutenbird: ["gutenbird.png", "Popular Project Gutenberg books with their covers in Gutenbird on a Kobo"],
  habits: ["habits.png", "Habits today screen on a Kobo Clara BW, with Read 20 pages checked off and two more habits due."],
  hn: ["hackernews.png", "A ranked list of Show HN stories on a Kobo"],
  homepanel: ["homepanel.png", "Home Panel tile grid on a Kobo showing eight Home Assistant tiles with the last refresh time."],
  inkling: ["inkling.png", "A solved Inkling puzzle in three guesses, with right-spot letters in black squares."],
  kitchencard: ["kitchencard.png", "Kitchen Card showing a large cooking instruction with Steps and Ingredients tabs."],
  lichess: ["lichess.png", "Lichess on Kobo with Play the computer first, then Play online, Your games, Puzzles and How to play."],
  logicpack: ["logicpack.png", "A solved Hashi puzzle in Logic Pack, with sixteen islands joined by single and double bridges."],
  launcher: ["launcher.png", "The Cobalt launcher with three updates beside the App Store icon"],
  magnet: ["magnet.png", "The Kobo hall sensor responding to a magnet"],
  mirror: ["mirror.png", "A NASA Science story from a web page on the computer, set as a page on a Kobo."],
  morse: ["morse.png", "A letter filling the Kobo screen while the front light sends Morse code"],
  musicstand: ["musicstand.png", "Music Stand showing the opening of the Prelude from Bach's Cello Suite No. 1 at reading size."],
  needles: ["needles.png", "Needles showing the row count in large figures, with the pattern and section above it and +1 row and Undo below."],
  nonograms: ["nonograms.png", "A Nonograms puzzle with the selected square and its row and column clues highlighted."],
  panels: ["panels.png", "The Panels shelf on a Kobo with five Winsor McCay comics shown by cover, two of them partly read."],
  paperterm: ["paperterm.png", "Paperterm showing a laptop terminal session in portrait, with the keyboard open."],
  parlor: ["parlor.png", "Reversi against the computer on a Kobo, on a ruled board with the computer's last disc marked and the legal moves shown as grey dots."],
  parser: ["parser.png", "Parser opening Lamplight, with every word of the story tappable, a run of verbs such as Look and Take, and a row of compass directions."],
  post: ["post.png", "Post inbox listing Hermes letters newest first, with Newer and Older paging."],
  pubquiz: ["pubquiz.png", "Pub Quiz pass-around question on Ada's turn, with four numbered answer choices."],
  readlater: ["readlater.png", "Read Later's unread queue of synced Wallabag articles with reading times."],
  readeck: ["readeck/inbox.png", "Readeck inbox on a Kobo listing seven public-domain essays with their reading times."],
  linkwarden: ["linkwarden/inbox.png", "Linkwarden inbox on a Kobo listing saved articles with their site, collection and tags."],
  rss: ["feeds.png", "Unread articles from The Public Domain Review in the Feeds app on a Kobo"],
  "rss-miniflux": ["rss-miniflux.png", "An essay from Walden open in Digest on a Kobo, under an engraving of Thoreau's house."],
  settings: ["settings.png", "Cobalt Settings with display, sleep, software update and storage controls"],
  sidekick: ["sidekick.png", "Sidekick showing several coding-agent sessions and their pending approvals."],
  store: ["store.png", "The App Store with the Books and audiobooks bundle and two app updates"],
  sudoku: ["sudoku.png", "An original Sudoku puzzle with pencil notes, an answer entered in grey and the selected square's row, column and box shaded"],
  syncthing: ["syncthing.png", "Sync folders: notes for Vault, photos for Frame and books come from the computer, and out goes back to it."],
  tailscale: ["tailscale.png", "Tailscale connected on a Kobo, with the reader's tailnet name and address"],
  terminal: ["terminal.png", "A shell and touch keyboard on a Kobo"],
  tictactoe: ["tictactoe.png", "A completed game of tic-tac-toe on a Kobo"],
  todo: ["todo.png", "A to-do list with four open items and one done on a Kobo."],
  vault: ["vault.png", "Vault home on a Kobo with eight notes and Browse, Tags, Recent and Search rows."],
  verses: ["verses.png", "William Blake's The Tiger in Verses, set in a spacious Kobo reading layout."],
  "zotero-reader": ["zotero-reader.png", "The opening of a PLOS Biology paper, How Many Species Are There on Earth and in the Ocean?, read from a Zotero library on a Kobo"],
  bookclock: ["bookclock.png", "Book Clock on a Kobo. A line from a novel that names the minute."],
  calendar: ["calendar.png", "Calendar on a Kobo. A week on one page."],
  chessbooks: ["chessbooks.png", "Chess Books on a Kobo. A game in a book, with its moves to tap."],
  chessclock: ["chessclock.png", "Chess Clock on a Kobo. The clock while it runs."],
  crossstitch: ["crossstitch.png", "Cross Stitch on a Kobo. Ten squares by ten, with their symbols."],
  cryptograms: ["cryptograms.png", "Cryptograms on a Kobo. A quotation partly worked out."],
  dailyoffice: ["dailyoffice.png", "Daily Office on a Kobo. The day, with its psalms and readings."],
  dayboard: ["dayboard.png", "Day Board on a Kobo. The day, the time and notes from family."],
  diary: ["diary.png", "Five-Year Diary on a Kobo. The same day in two years."],
  euclid: ["euclid.png", "Euclid on a Kobo. A step of the proof beside its figure."],
  featured: ["featured.png", "Featured Article on a Kobo. The day's article."],
  go: ["go.png", "Go on a Kobo. An old game, near its end."],
  honeycomb: ["honeycomb.png", "Seven Letters on a Kobo. Words made from seven letters."],
  japanesereader: ["japanesereader.png", "Japanese Reader on a Kobo. A story with its readings."],
  knownwords: ["knownwords.png", "Known Words on a Kobo. A page, with dots under the new words."],
  mahjong: ["mahjong.png", "Mahjong Solitaire on a Kobo. A layout under way."],
  morningpaper: ["morningpaper.png", "Morning Paper on a Kobo. The front page."],
  oldnews: ["oldnews.png", "Old Newspapers on a Kobo. A page from this date long ago."],
  openpapers: ["openpapers.png", "Open Papers on a Kobo. The first page of a paper."],
  pictureschedule: ["pictureschedule.png", "Picture Schedule on a Kobo. What is now and what is next."],
  plays: ["plays.png", "Plays on a Kobo. The first page."],
  readinglog: ["readinglog.png", "Reading Log on a Kobo. A year of books."],
  recipebox: ["recipebox.png", "Recipe Box on a Kobo. A step while cooking."],
  reference: ["reference.png", "Reference on a Kobo. An article."],
  rfcs: ["rfcs.png", "RFCs on a Kobo. An RFC as a book."],
  shortstories: ["shortstories.png", "Short Stories on a Kobo. The first page, with a story for the day."],
  slidingblocks: ["slidingblocks.png", "Sliding Blocks on a Kobo. A puzzle."],
  cratepusher: ["cratepusher.png", "Crate Pusher on a Kobo. A level."],
  solitaire: ["solitaire.png", "Solitaire on a Kobo. Klondike."],
  starbattle: ["starbattle.png", "Star Battle on a Kobo. A puzzle under way."],
  starchart: ["starchart.png", "Star Chart on a Kobo. The sky, turned to face east."],
  wordsearch: ["wordsearch.png", "Word Search on a Kobo. A grid under way."],
  parallel: ["parallel.png", "Two Languages on a Kobo. Two languages, one under the other."],
  characters: ["characters.png", "Characters on a Kobo. The first page, with famous novels."],
  instalments: ["instalments.png", "Instalments on a Kobo. The first page, with the novel of the week."]
};
// Categories are a property of the listing, not of the app, so they live here
// rather than in cobalt-app.json. A manifest field would ship inside every
// package and force all 45 apps to publish a new version for a line of text
// that only the website draws.
const categories = {
  arxiv: "Reading",
  audiobook: "Audio",
  backgammon: "Games",
  birds: "Devices",
  brief: "Reading",
  browser: "Reading",
  "calibre-web": "Reading",
  chat: "Developer",
  stash: "Reading",
  crossword: "Games",
  deck: "Devices",
  draft: "Productivity",
  fanshelf: "Reading",
  fieldbook: "Productivity",
  flashcards: "Productivity",
  frame: "Devices",
  gallery: "Developer",
  grimoire: "Reference",
  gutenbird: "Reading",
  habits: "Productivity",
  hn: "Reading",
  homepanel: "Devices",
  inkling: "Games",
  kitchencard: "Productivity",
  linkwarden: "Reading",
  lichess: "Games",
  logicpack: "Games",
  magnet: "Developer",
  morse: "Devices",
  mirror: "Devices",
  musicstand: "Reference",
  needles: "Productivity",
  nonograms: "Games",
  panels: "Reading",
  paperterm: "Devices",
  parlor: "Games",
  parser: "Games",
  post: "Productivity",
  pubquiz: "Games",
  readlater: "Reading",
  readeck: "Reading",
  rss: "Reading",
  "rss-miniflux": "Reading",
  sidekick: "Developer",
  sudoku: "Games",
  syncthing: "Devices",
  tailscale: "Devices",
  tictactoe: "Games",
  todo: "Productivity",
  vault: "Reference",
  verses: "Reading",
  "zotero-reader": "Reading",
  bookclock: "Reading",
  calendar: "Productivity",
  characters: "Reading",
  chessclock: "Games",
  chessbooks: "Games",
  crossstitch: "Productivity",
  cryptograms: "Games",
  dailyoffice: "Reading",
  dayboard: "Productivity",
  diary: "Productivity",
  euclid: "Reading",
  featured: "Reading",
  go: "Games",
  honeycomb: "Games",
  instalments: "Reading",
  japanesereader: "Reading",
  knownwords: "Reading",
  mahjong: "Games",
  morningpaper: "Reading",
  oldnews: "Reading",
  openpapers: "Reading",
  parallel: "Reading",
  pictureschedule: "Productivity",
  plays: "Reading",
  readinglog: "Reading",
  recipebox: "Productivity",
  reference: "Reference",
  rfcs: "Reading",
  shortstories: "Reading",
  slidingblocks: "Games",
  cratepusher: "Games",
  solitaire: "Games",
  starbattle: "Games",
  starchart: "Reference",
  wordsearch: "Games"
};
const categoryFor = app => {
  const category = categories[app.id];
  if (!category) {
    throw new Error(`${app.id} has no listing category; add one to categories`);
  }
  return category;
};
// schema.org's application types, so search engines file each page under a
// kind of software rather than the generic SoftwareApplication.
const schemaCategories = {
  Audio: "MultimediaApplication",
  Developer: "DeveloperApplication",
  Devices: "UtilitiesApplication",
  Games: "GameApplication",
  Productivity: "UtilitiesApplication",
  Reading: "ReferenceApplication",
  Reference: "ReferenceApplication"
};
const schemaCategoryFor = app =>
  categories[app.id] ? schemaCategories[categoryFor(app)] : "UtilitiesApplication";
// Every listed app, system apps included, is a package under apps/ or examples/.
const sourceDirFor = id =>
  ["apps", "examples"].find(dir => existsSync(resolve(root, dir, id, "Cargo.toml")));
// A page title is what a search result shows, so it names the app and what it
// is for. Apps whose name does not say what they do carry a short phrase that
// does; the rest are named plainly.
const titlePhrases = {
  arxiv: "research preprints on Kobo",
  "calibre-web": "read your calibre-web books on Kobo",
  deck: "a computer remote on Kobo",
  grimoire: "tabletop RPG reference on Kobo",
  inkling: "a daily word puzzle on Kobo",
  needles: "a knitting row counter on Kobo",
  parlor: "Reversi for two on Kobo",
  parser: "a text adventure on Kobo",
  post: "letters from Hermes on Kobo",
  "rss-miniflux": "a Miniflux reader for Kobo",
  syncthing: "Syncthing folder sync on Kobo",
  birds: "BirdNET-Go sightings on Kobo",
  fanshelf: "AO3 works offline on Kobo",
  fieldbook: "a bird sighting log on Kobo",
  frame: "a photo frame on Kobo",
  gutenbird: "OPDS library books on Kobo",
  homepanel: "Home Assistant controls on Kobo",
  kitchencard: "Mealie recipes on Kobo",
  musicstand: "sheet music on Kobo",
  panels: "comics on Kobo",
  paperterm: "a computer terminal on Kobo",
  readlater: "Wallabag articles on Kobo",
  sidekick: "answer coding-agent prompts on Kobo",
  vault: "your notes on Kobo",
  "zotero-reader": "your paper library on Kobo"
};
const pageTitle = app => {
  const phrase = titlePhrases[app.id];
  return phrase
    ? `${app.display_name}: ${phrase} | Cobalt`
    : `${app.display_name} for Kobo e-readers | Cobalt`;
};
const screenshotFor = app => {
  const screenshot = screenshots[app.id];
  return screenshot || [
    "store.png",
    `${app.display_name} available from the signed Cobalt Apps Catalog`
  ];
};
const appsRoot = resolve(root, "docs/apps");
for (const app of catalog.apps) {
  if (
    typeof app.id !== "string"
    || app.id.length === 0
    || app.id.length > 32
    || !/^[a-z][a-z0-9-]*$/.test(app.id)
    || app.id.endsWith("-")
    || app.id.includes("--")
  ) {
    throw new Error(`invalid app id: ${String(app.id)}`);
  }
}
const appIds = new Set([...catalog.apps, ...systemApps].map(app => app.id));

mkdirSync(appsRoot, { recursive: true });
for (const entry of readdirSync(appsRoot, { withFileTypes: true })) {
  if (entry.isDirectory() && !appIds.has(entry.name)) {
    rmSync(resolve(appsRoot, entry.name), { recursive: true });
  }
}

const escape = value => value
  .replaceAll("&", "&amp;")
  .replaceAll("<", "&lt;")
  .replaceAll(">", "&gt;")
  .replaceAll('"', "&quot;");
const jsonLd = value => JSON.stringify(value, null, 2).replaceAll("<", "\\u003c");

// A listing with one thumbnail tells a visitor nothing about what the app is
// like to use. Any app that published extra captures under its own media
// directory gets them as a gallery.
const galleryShots = id => {
  try {
    return readdirSync(resolve(root, "docs/media/site/apps", id))
      .filter(file => /\.(png|jpg)$/.test(file))
      .sort();
  } catch {
    return [];
  }
};
const shotCaption = file => {
  const words = file
    .replace(/\.(png|jpg)$/, "")
    .replace(/^\d+[-_]/, "")
    .replaceAll("-", " ")
    .replaceAll("_", " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
};
// Gallery images load lazily, so without their size the page jumps as each
// one arrives. A PNG keeps its size at a fixed offset; a JPEG keeps it in the
// first start-of-frame segment, which is found by walking the segments.
const imageSize = path => {
  const bytes = readFileSync(path);
  if (path.endsWith(".png")) return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
  let offset = 2;
  while (offset + 9 < bytes.length) {
    const marker = bytes[offset + 1];
    if (marker >= 0xc0 && marker <= 0xcf && ![0xc4, 0xc8, 0xcc].includes(marker)) {
      return [bytes.readUInt16BE(offset + 7), bytes.readUInt16BE(offset + 5)];
    }
    offset += 2 + bytes.readUInt16BE(offset + 2);
  }
  throw new Error(`${path} has no JPEG frame header`);
};
// A file name is a fallback caption. An app can say what each screen shows,
// and which screens lead, in captions.json beside the images.
const galleryCaptions = id => {
  const path = resolve(root, "docs/media/site/apps", id, "captions.json");
  return existsSync(path) ? JSON.parse(readFileSync(path, "utf8")) : {};
};
const paperCredits = `
    <p>Equations and plot from <a href="https://arxiv.org/abs/2503.04882v2">Sun et al.</a> and table from <a href="https://arxiv.org/abs/2503.06466v1">Eze et al.</a> Cobalt reflowed both papers for the screen under <a href="https://creativecommons.org/licenses/by/4.0/">CC BY 4.0</a>.</p>`;
const gallery = (app, name) => {
  const shots = galleryShots(app.id);
  if (shots.length < 2) return "";
  const captions = galleryCaptions(app.id);
  // Captioned screens lead, in the order captions.json lists them.
  const order = Object.keys(captions);
  const rank = file => (order.includes(file) ? order.indexOf(file) : order.length);
  shots.sort((a, b) => rank(a) - rank(b));
  const figures = shots
    .map(file => {
      const [width, height] = imageSize(resolve(root, "docs/media/site/apps", app.id, file));
      const caption = escape(captions[file] ?? shotCaption(file));
      return `      <figure><span class="panel-shot"><img src="../../media/site/apps/${app.id}/${file}" width="${width}" height="${height}" loading="lazy" alt="${name}: ${caption}"></span><figcaption>${caption}</figcaption></figure>`;
    })
    .join("\n");
  return `
  <section class="gallery wrap" aria-label="${name} screenshots">
    <div class="strip">
${figures}
    </div>${app.id === "arxiv" ? paperCredits : ""}
  </section>`;
};
const sourceLink = app => {
  const dir = sourceDirFor(app.id);
  return dir
    ? `\n        <a href="https://github.com/BandarLabs/Cobalt/tree/main/${dir}/${app.id}">Source code on GitHub</a>`
    : "";
};
// Some release notes describe repository work, such as a README or a test
// fixture, rather than anything a reader would notice. They are rewritten or
// hidden here, keyed by version, so each override lapses when that app ships
// its next version and its own note takes over. null hides the section.
const releaseNoteOverrides = {
  "backgammon@0.1.8": null,
  "grimoire@0.1.3": null,
  "morse@1.0.14": null,
  "paperterm@0.1.9": null,
  "sudoku@1.0.14": null
};
const releaseNote = app => {
  const key = `${app.id}@${app.version}`;
  return key in releaseNoteOverrides ? releaseNoteOverrides[key] : app.release_notes;
};
const whatsNew = app => {
  const note = releaseNote(app);
  return note
    ? `
  <section class="section whats-new">
    <h2>New in ${escape(app.version)}</h2>
    <p>${escape(note)}</p>
  </section>`
    : "";
};
const scriptHash = value => createHash("sha256").update(value).digest("base64");
const pageDescription = app => {
  if (app.page_description === undefined) return app.summary;
  if (
    typeof app.page_description !== "string"
    || app.page_description.trim().length === 0
    || app.page_description.length > 512
  ) {
    throw new Error(`${app.id} page_description must be a non-empty string of at most 512 characters`);
  }
  return app.page_description;
};
const installableDescription = app =>
  `${pageDescription(app)} Install it on a supported Kobo e-reader with Cobalt.`;
const systemDescription = app =>
  `${app.summary} Included with Cobalt on supported Kobo e-readers.`;
const appSchema = (app, canonical, screenshot, screenshotAlt) => ({
  "@context": "https://schema.org",
  "@graph": [
    {
      "@type": "SoftwareApplication",
      name: app.display_name,
      description: pageDescription(app),
      url: canonical,
      image: {
        "@type": "ImageObject",
        url: `https://bandarlabs.github.io/Cobalt/media/site/apps/${screenshot}`,
        width: 1072,
        height: 1448,
        caption: screenshotAlt
      },
      applicationSuite: "Cobalt",
      applicationCategory: schemaCategoryFor(app),
      operatingSystem: "Cobalt on supported Kobo e-readers",
      ...(app.version ? { softwareVersion: app.version } : {}),
      isAccessibleForFree: true,
      offers: { "@type": "Offer", price: "0", priceCurrency: "USD" },
      installUrl: canonical,
      ...(sourceDirFor(app.id)
        ? { sameAs: `https://github.com/BandarLabs/Cobalt/tree/main/${sourceDirFor(app.id)}/${app.id}` }
        : {})
    },
    {
      "@type": "BreadcrumbList",
      itemListElement: [
        {
          "@type": "ListItem",
          position: 1,
          name: "Cobalt",
          item: "https://bandarlabs.github.io/Cobalt/"
        },
        {
          "@type": "ListItem",
          position: 2,
          name: "Apps",
          item: "https://bandarlabs.github.io/Cobalt/#apps"
        },
        {
          "@type": "ListItem",
          position: 3,
          name: app.display_name,
          item: canonical
        }
      ]
    }
  ]
});

// What the listing calls each kind of app. The home page groups its index
// by these and an app's page names the one it is in, so a visitor who knows
// what they want to do finds the apps that do it.
const listingGroups = [
  { id: "reading", title: "Reading and listening", categories: ["Reading", "Audio"] },
  { id: "games", title: "Games", categories: ["Games"] },
  { id: "everyday", title: "Everyday tools", categories: ["Productivity", "Reference"] },
  { id: "home-and-computer", title: "Home and computer", categories: ["Devices"] },
  { id: "developers", title: "For developers", categories: ["Developer"] }
];
const includedGroup = { id: "included", title: "Included with Cobalt" };
const groupFor = app => {
  const group = listingGroups.find(group => group.categories.includes(categoryFor(app)));
  if (!group) throw new Error(`${app.id}'s category belongs to no listing group`);
  return group;
};
// A permission is named in a manifest for the runtime. A page names it for
// the person deciding whether to install, so a name the page does not know
// is an error here rather than a word of jargon there.
const capabilityNames = {
  audio: "sound",
  "bluetooth-audio": "Bluetooth headphones",
  "bluetooth-control": "Bluetooth control",
  "cover-sensor": "the cover sensor",
  "frontlight-control": "the front light",
  "hold-wifi": "keeping Wi-Fi connected",
  "keep-awake": "keeping the screen on",
  network: "the network",
  "scheduled-wake": "waking on a schedule"
};
const capabilitySentence = app => {
  if (app.capabilities.length === 0) return "Nothing beyond its own storage";
  const names = app.capabilities.map(capability => {
    const name = capabilityNames[capability];
    if (!name) throw new Error(`${app.id} uses ${capability}, which has no plain name in capabilityNames`);
    return name;
  });
  const sentence = names.join(", ");
  return sentence.charAt(0).toUpperCase() + sentence.slice(1);
};
// Every page opens and closes the same way. The paths differ only by how far
// below the site root the page sits.
const masthead = (up, active = "apps") => `<header class="masthead">
  <div class="wrap">
    <a class="brand" href="${up}"><img src="${up}logo.svg" alt="Cobalt" width="81" height="34"></a>
    <nav class="top" aria-label="Main navigation">
      <a${active === "apps" ? ' class="active"' : ""} href="${up}#apps">Apps</a>
      <a${active === "guides" ? ' class="active"' : ""} href="${up}guides/">Guides</a>
      <a href="${up}install/">Install</a>
      <a href="${up}developers.html">Developers</a>
      <a href="${up}faq.html">FAQ</a>
      <a href="https://github.com/BandarLabs/Cobalt">GitHub</a>
    </nav>
  </div>
</header>`;
const footer = up => `<footer>
  <div class="wrap">
    <div>
      <p>Cobalt is an independent project, not affiliated with Rakuten Kobo. Bluetooth, Wi-Fi and Kobo are trademarks of their owners; see <a href="https://github.com/BandarLabs/Cobalt/blob/main/TRADEMARKS.md">trademarks</a>.</p>
      <p>AGPL-3.0. Source at <a href="https://github.com/BandarLabs/Cobalt">BandarLabs/Cobalt</a>.</p>
    </div>
    <nav aria-label="Footer navigation">
      <a href="${up}">Home</a>
      <a href="${up}faq.html">FAQ</a>
      <a href="https://www.reddit.com/r/CobaltForKobo/">Community</a>
      <a href="https://github.com/BandarLabs/Cobalt">GitHub</a>
    </nav>
  </div>
</footer>`;
const reader = (screenshot, alt) => `<figure class="reader">
      <div class="reader-body">
        <div class="reader-screen">
          <img src="../../media/site/apps/${screenshot}" width="1072" height="1448" alt="${escape(alt)}">
        </div>
      </div>
    </figure>`;
const community = `<p class="after-index">Want another Kobo app? Request it, suggest a feature or report a bug in <a href="https://www.reddit.com/r/CobaltForKobo/">r/CobaltForKobo</a>.</p>`;

for (const app of catalog.apps) {
  const id = escape(app.id);
  const name = escape(app.display_name);
  const summary = escape(pageDescription(app));
  const description = escape(installableDescription(app));
  const canonical = `https://bandarlabs.github.io/Cobalt/apps/${id}/`;
  const [screenshot, screenshotAlt] = screenshotFor(app);
  const image = `https://bandarlabs.github.io/Cobalt/media/site/apps/${screenshot}`;
  const structuredData = jsonLd(appSchema(app, canonical, screenshot, screenshotAlt));
  const structuredDataHash = scriptHash(structuredData);
  const prerequisites = setupPanel(app);
  const group = groupFor(app);
  const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="#1a41a8">
<title>${escape(pageTitle(app))}</title>
<meta name="description" content="${description}">
<link rel="canonical" href="${canonical}">
<link rel="icon" href="../../logo.svg" type="image/svg+xml">
<meta property="og:type" content="website">
<meta property="og:title" content="${escape(pageTitle(app))}">
<meta property="og:description" content="${description}">
<meta property="og:url" content="${canonical}">
<meta property="og:site_name" content="Cobalt">
<meta property="og:image" content="${image}">
<meta property="og:image:width" content="1072">
<meta property="og:image:height" content="1448">
<meta property="og:image:alt" content="${escape(screenshotAlt)}">
<meta name="twitter:card" content="summary">
<meta name="twitter:title" content="${escape(pageTitle(app))}">
<meta name="twitter:description" content="${description}">
<meta name="twitter:image" content="${image}">
<meta name="twitter:image:alt" content="${escape(screenshotAlt)}">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self' 'sha256-${structuredDataHash}'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src https://cobalt-install-relay.anandabhishek.workers.dev; base-uri 'none'; form-action 'self'">
<script type="application/ld+json">${structuredData}</script>
<link rel="stylesheet" href="../../site.css">
</head>
<body>
${masthead("../../")}
<main data-app-id="${id}" data-minimum-cobalt-version="${escape(app.minimum_cobalt_version)}">
  <div class="app-head wrap">
    <div>
      <p class="crumb"><a href="../../#apps">Apps</a> / <a href="../../#${group.id}">${escape(group.title)}</a></p>
      <h1>${name}</h1>
      <p class="lede">${summary}</p>
      <div class="actions">
        <a class="btn primary" href="#setup-panel">Install on your Kobo</a>${sourceLink(app)}
      </div>
      <dl class="facts">
        <div><dt>Version</dt><dd>${escape(app.version)}</dd></div>
        <div><dt>Needs</dt><dd>Cobalt ${escape(app.minimum_cobalt_version)} or newer</dd></div>
        <div><dt>May use</dt><dd>${escape(capabilitySentence(app))}</dd></div>
      </dl>
    </div>
    ${reader(screenshot, screenshotAlt)}
  </div>${gallery(app, name)}
  <div class="wrap">${prerequisites}
  <section class="section" id="setup-panel">
    <h2>New to Cobalt? Install it from your browser.</h2>
    <p>Plug your Kobo into this computer and install Cobalt in about a minute. After that, apps install over Wi-Fi.</p>
    <p class="quiet">Works in Chrome, Edge and Opera. <a href="https://github.com/BandarLabs/Cobalt/blob/main/docs/DEVICES.md#device-support-matrix">Check your Kobo is supported</a>.</p>
    <p><a class="btn" href="../../install/">Install Cobalt</a></p>
  </section>
  <section class="section" id="pair-panel">
    <h2>Already have Cobalt? Link your Kobo.</h2>
    <p>On your Kobo, open <strong>App Store</strong> and tap <strong>Link a browser</strong> in the top bar, then <strong>Link a browser</strong> again. Scan the QR code, or enter the pairing code and verification key it shows.</p>
    <form id="pair-form">
      <div class="field">
        <label for="pair-code">Pairing code</label>
        <input id="pair-code" name="code" inputmode="text" autocomplete="one-time-code" maxlength="8" required>
      </div>
      <div class="field" id="pair-secret-field">
        <label for="pair-secret">Verification key</label>
        <input class="secret" id="pair-secret" name="secret" inputmode="text" autocomplete="off" autocapitalize="none" spellcheck="false" maxlength="45" required>
      </div>
      <button type="submit">Link Kobo</button>
    </form>
    <p class="status" id="pair-status" role="status" aria-live="polite"></p>
  </section>
  <section class="section" id="install-panel" hidden>
    <h2>Install on <span id="device-name">your Kobo</span></h2>
    <p>Your Kobo checks the app's signature before installing it.</p>
    <div class="actions">
      <button type="button" id="install">Install ${name}</button>
      <button type="button" id="forget" class="secondary">Forget this Kobo</button>
    </div>
    <p class="status" id="install-status" role="status" aria-live="polite"></p>
  </section>${whatsNew(app)}
  <section class="section">
    ${community}
  </section>
  </div>
</main>
${footer("../../")}
<script src="../install.js" defer></script>
</body>
</html>
`;
  const output = resolve(root, "docs/apps", app.id, "index.html");
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, html);
}

for (const app of systemApps) {
  const id = escape(app.id);
  const name = escape(app.display_name);
  const summary = escape(app.summary);
  const description = escape(systemDescription(app));
  const canonical = `https://bandarlabs.github.io/Cobalt/apps/${id}/`;
  const [screenshot, screenshotAlt] = screenshotFor(app);
  const image = `https://bandarlabs.github.io/Cobalt/media/site/apps/${screenshot}`;
  const structuredData = jsonLd(appSchema(app, canonical, screenshot, screenshotAlt));
  const structuredDataHash = scriptHash(structuredData);
  const html = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="#1a41a8">
<title>${escape(pageTitle(app))}</title>
<meta name="description" content="${description}">
<link rel="canonical" href="${canonical}">
<link rel="icon" href="../../logo.svg" type="image/svg+xml">
<meta property="og:type" content="website">
<meta property="og:title" content="${escape(pageTitle(app))}">
<meta property="og:description" content="${description}">
<meta property="og:url" content="${canonical}">
<meta property="og:site_name" content="Cobalt">
<meta property="og:image" content="${image}">
<meta property="og:image:width" content="1072">
<meta property="og:image:height" content="1448">
<meta property="og:image:alt" content="${escape(screenshotAlt)}">
<meta name="twitter:card" content="summary">
<meta name="twitter:title" content="${escape(pageTitle(app))}">
<meta name="twitter:description" content="${description}">
<meta name="twitter:image" content="${image}">
<meta name="twitter:image:alt" content="${escape(screenshotAlt)}">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'sha256-${structuredDataHash}'; style-src 'self'; img-src 'self'; font-src 'self'; base-uri 'none'">
<script type="application/ld+json">${structuredData}</script>
<link rel="stylesheet" href="../../site.css">
</head>
<body>
${masthead("../../")}
<main>
  <div class="app-head wrap">
    <div>
      <p class="crumb"><a href="../../#apps">Apps</a> / <a href="../../#${includedGroup.id}">${includedGroup.title}</a></p>
      <h1>${name}</h1>
      <p class="lede">${summary}</p>
      <div class="actions">
        <a class="btn primary" href="../../install/">Install Cobalt</a>${sourceLink(app)}
      </div>
      <dl class="facts">
        <div><dt>Comes with</dt><dd>Cobalt, with nothing separate to install</dd></div>
      </dl>
    </div>
    ${reader(screenshot, screenshotAlt)}
  </div>${gallery(app, name)}
  <div class="wrap">
  <section class="section">
    ${community}
  </section>
  </div>
</main>
${footer("../../")}
</body>
</html>
`;
  const output = resolve(root, "docs/apps", app.id, "index.html");
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, html);
}

// A guide is one task somebody searches for, such as using a Kobo as an exit
// node, written once in guides/ as the body of a page. Its opening comment
// holds what the page needs around that body. The header, footer and links to
// the apps it uses come from here, so a guide cannot drift from the rest of
// the site, and an app it names that does not exist fails the build.
const guideFields = ["title", "description", "order", "readers"];
// A guide shows a screen with <shot src="tailscale/options.png">Caption</shot>,
// naming a capture the app pages already publish, so the guides cost no new
// images and show the same screens. Shots next to each other share a row. A
// shot that names no capture fails the build rather than a reader's page.
const guideShots = (file, body) =>
  body.replace(/(?:<shot src="[^"]+">[^<]+<\/shot>\s*)+/g, run => {
    const figures = [...run.matchAll(/<shot src="([^"]+)">([^<]+)<\/shot>/g)].map(([, src, text]) => {
      const path = resolve(root, "docs/media/site/apps", src);
      if (!existsSync(path)) throw new Error(`guides/${file} shows ${src}, which is not in docs/media/site/apps`);
      const [width, height] = imageSize(path);
      const caption = text.trim();
      return `<figure><span class="panel-shot"><img src="../../media/site/apps/${src}" width="${width}" height="${height}" loading="lazy" alt="${caption}"></span><figcaption>${caption}</figcaption></figure>`;
    });
    return `<div class="guide-shots">\n${figures.join("\n")}\n</div>\n`;
  });
const readGuide = file => {
  const source = readFileSync(resolve(root, "guides", file), "utf8");
  const match = source.match(/^<!--\n([\s\S]*?)\n-->\n([\s\S]*)$/);
  if (!match) throw new Error(`guides/${file} must open with a comment holding its fields`);
  const fields = {};
  for (const line of match[1].split("\n")) {
    const at = line.indexOf(":");
    if (at < 0) throw new Error(`guides/${file}: "${line}" is not a field`);
    fields[line.slice(0, at).trim()] = line.slice(at + 1).trim();
  }
  for (const name of guideFields) {
    if (!fields[name]) throw new Error(`guides/${file} has no ${name}`);
  }
  const known = new Map([...catalog.apps, ...systemApps].map(app => [app.id, app]));
  const ids = (fields.apps ?? "").split(",").map(id => id.trim()).filter(Boolean);
  const apps = ids.map(id => {
    const app = known.get(id);
    if (!app) throw new Error(`guides/${file} names ${id}, which is not an app`);
    return app;
  });
  return {
    slug: file.replace(/\.html$/, ""),
    title: fields.title,
    description: fields.description,
    order: Number(fields.order),
    readers: fields.readers,
    apps,
    body: guideShots(file, match[2].trim()).trim()
  };
};
const guides = existsSync(resolve(root, "guides"))
  ? readdirSync(resolve(root, "guides"))
      .filter(file => file.endsWith(".html"))
      .map(readGuide)
      .sort((a, b) => a.order - b.order || a.slug.localeCompare(b.slug))
  : [];
const guideHead = (title, description, canonical) => `<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="theme-color" content="#1a41a8">
<title>${escape(title)}</title>
<meta name="description" content="${escape(description)}">
<link rel="canonical" href="${canonical}">
<link rel="icon" href="../../logo.svg" type="image/svg+xml">
<meta property="og:type" content="article">
<meta property="og:site_name" content="Cobalt">
<meta property="og:title" content="${escape(title)}">
<meta property="og:description" content="${escape(description)}">
<meta property="og:url" content="${canonical}">
<meta property="og:image" content="https://bandarlabs.github.io/Cobalt/media/site/og-card.jpg">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:title" content="${escape(title)}">
<meta name="twitter:description" content="${escape(description)}">
<meta name="twitter:image" content="https://bandarlabs.github.io/Cobalt/media/site/og-card.jpg">`;
rmSync(resolve(root, "docs/guides"), { recursive: true, force: true });
for (const guide of guides) {
  const canonical = `https://bandarlabs.github.io/Cobalt/guides/${guide.slug}/`;
  const appLinks = guide.apps
    .map(app => `<a href="../../apps/${escape(app.id)}/">${escape(app.display_name)}</a>`)
    .join(", ");
  const html = `<!doctype html>
<html lang="en">
<head>
${guideHead(guide.title, guide.description, canonical)}
<script type="application/ld+json">
${jsonLd({
    "@context": "https://schema.org",
    "@type": "TechArticle",
    headline: guide.title,
    description: guide.description,
    url: canonical,
    publisher: { "@type": "Organization", name: "Cobalt" }
  })}
</script>
<link rel="stylesheet" href="../../site.css">
</head>
<body>
${masthead("../../", "guides")}

<main>
  <div class="page-head wrap">
    <p class="crumb"><a href="../">Guides</a></p>
    <h1>${escape(guide.title)}</h1>
    <p class="lede">${escape(guide.description)}</p>
  </div>
  <div class="wrap guide-body">
    <article class="guide prose">
${guide.body}
    </article>
    <dl class="guide-facts">
      ${appLinks ? `<div><dt>Apps</dt><dd>${appLinks}</dd></div>` : ""}
      <div><dt>Tried on</dt><dd>${escape(guide.readers)}</dd></div>
    </dl>
    ${community}
  </div>
</main>
${footer("../../")}
</body>
</html>
`;
  const output = resolve(root, "docs/guides", guide.slug, "index.html");
  mkdirSync(dirname(output), { recursive: true });
  writeFileSync(output, html);
}
if (guides.length > 0) {
  const canonical = "https://bandarlabs.github.io/Cobalt/guides/";
  const title = "Kobo guides: what Cobalt can do on your e-reader";
  const description = "Step-by-step guides for using a Kobo e-reader with Cobalt, from a Tailscale exit node to a Home Assistant panel.";
  const items = guides.map(guide => `      <li><a href="${guide.slug}/"><b>${escape(guide.title)}</b><span class="says">${escape(guide.description)}</span></a></li>`).join("\n");
  const html = `<!doctype html>
<html lang="en">
<head>
${guideHead(title, description, canonical).replaceAll("../../", "../").replace('content="article"', 'content="website"')}
<link rel="stylesheet" href="../site.css">
</head>
<body>
${masthead("../", "guides")}

<main>
  <div class="page-head wrap">
    <h1>Guides</h1>
    <p class="lede">One task per page, with the steps and what has been tried on a real reader.</p>
  </div>
  <div class="wrap guide-body">
    <ul class="guide-list">
${items}
    </ul>
    ${community}
  </div>
</main>
${footer("../")}
</body>
</html>
`;
  writeFileSync(resolve(root, "docs/guides/index.html"), html);
}

const sitemapUrls = [
  "https://bandarlabs.github.io/Cobalt/",
  "https://bandarlabs.github.io/Cobalt/developers.html",
  "https://bandarlabs.github.io/Cobalt/faq.html",
  "https://bandarlabs.github.io/Cobalt/sdk.html",
  ...(guides.length > 0 ? ["https://bandarlabs.github.io/Cobalt/guides/"] : []),
  ...guides.map(guide => `https://bandarlabs.github.io/Cobalt/guides/${guide.slug}/`),
  ...[...catalog.apps, ...systemApps].map(
    app => `https://bandarlabs.github.io/Cobalt/apps/${app.id}/`
  )
];
const sitemap = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
${sitemapUrls.map(url => `  <url><loc>${url}</loc></url>`).join("\n")}
</urlset>
`;
writeFileSync(resolve(root, "docs/sitemap.xml"), sitemap);

// The landing page used to carry a hand-written excerpt of the catalog, which
// drifted until twenty-six shipped apps were missing from it. The grid is now
// derived from the same manifests the app pages come from, so an app that
// ships is an app the site shows.
// The index shows a screen 72 pixels wide beside each name, and the rows above
// it show one about 190. A screenshot with WebP copies offers them at the
// widths those use. One without keeps its PNG, so a new app is shown before
// anyone has encoded it, and the run says which are waiting.
const unencoded = new Set();
const shot = (screenshot, alt, sizes) => {
  const img = `<img src="media/site/apps/${screenshot}" width="1072" height="1448" loading="lazy" alt="${escape(alt)}">`;
  const thumbs = thumbsFor(screenshot);
  if (!thumbs) {
    unencoded.add(screenshot);
    return `<span class="panel-shot">${img}</span>`;
  }
  const srcset = thumbs.map(([width, name]) => `media/site/app-thumbs/${name} ${width}w`).join(", ");
  return `<span class="panel-shot"><picture><source type="image/webp" sizes="${sizes}" srcset="${srcset}">${img}</picture></span>`;
};
const indexEntry = app => {
  const [screenshot, screenshotAlt] = screenshotFor(app);
  return `        <li><a href="apps/${app.id}/">${shot(screenshot, screenshotAlt, "72px")}<span><b>${escape(app.display_name)}</b><span class="says">${escape(app.summary)}</span></span></a></li>`;
};
const byName = (a, b) => a.display_name.localeCompare(b.display_name);
const indexGroups = [
  ...listingGroups.map(group => ({
    ...group,
    apps: catalog.apps.filter(app => groupFor(app) === group).sort(byName)
  })),
  { ...includedGroup, apps: systemApps }
];
const indexHtmlFor = groups => `
    <nav class="index-nav" aria-label="Kinds of app">
${groups.map(group => `      <a href="#${group.id}">${escape(group.title)}</a>`).join("\n")}
    </nav>
${groups
  .map(
    group => `    <section class="index-group" id="${group.id}">
      <h3>${escape(group.title)} <span>${group.apps.length}</span></h3>
      <ul class="index">
${group.apps.map(indexEntry).join("\n")}
      </ul>
    </section>`
  )
  .join("\n")}
    `;
// What the home page leads with: four things people do with a Kobo that runs
// apps, each shown by the screens of four apps that do it. The apps are named
// here by id, so a row cannot outlive an app that left the catalog.
const uses = [
  {
    title: "Play",
    text: "Chess on Lichess or against the reader itself, sixty-one crosswords, sudoku and nonograms.",
    more: ["All games", "games"],
    apps: ["lichess", "crossword", "sudoku", "nonograms"]
  },
  {
    title: "Read and listen",
    text: "Follow feeds, read arXiv papers with their mathematics and tables, download free books from Project Gutenberg, and play audiobooks.",
    more: ["All reading apps", "reading"],
    apps: ["rss", "arxiv", "gutenbird", "audiobook"]
  },
  {
    title: "Around the house",
    text: "A photo frame that wakes on a schedule, Home Assistant tiles, recipes set for the kitchen counter, and sheet music with half-page turns.",
    more: ["Everyday tools", "everyday"],
    apps: ["frame", "homepanel", "kitchencard", "musicstand"]
  },
  {
    title: "With your computer",
    text: "Answer questions from Claude Code and Codex, run commands from a pad of keys, keep folders in sync, and use the reader as a terminal.",
    more: ["Home and computer", "home-and-computer"],
    apps: ["sidekick", "deck", "syncthing", "paperterm"]
  }
];
const listed = new Map([...catalog.apps, ...systemApps].map(app => [app.id, app]));
const useShot = id => {
  const app = listed.get(id);
  if (!app) throw new Error(`the home page shows ${id}, which is not in the catalog`);
  const [screenshot, screenshotAlt] = screenshotFor(app);
  return `          <li><a href="apps/${app.id}/">${shot(screenshot, screenshotAlt, "(max-width: 560px) 45vw, (max-width: 860px) 22vw, 190px")}<b>${escape(app.display_name)}</b></a></li>`;
};
const usesHtml = `
${uses
  .map(
    use => `      <div class="use">
        <div>
          <h3>${escape(use.title)}</h3>
          <p>${escape(use.text)}</p>
          <a class="more" href="#${use.more[1]}">${escape(use.more[0])}</a>
        </div>
        <ul class="use-shots">
${use.apps.map(useShot).join("\n")}
        </ul>
      </div>`
  )
  .join("\n")}
      `;
const indexPath = resolve(root, "docs/index.html");
// Replaces what sits between a pair of markers, and refuses a page that has
// lost them: a generated block written nowhere is a listing that silently
// stops following the catalog.
const between = (html, name, replacement) => {
  const start = `<!-- ${name}:start -->`;
  const end = `<!-- ${name}:end -->`;
  const startIndex = html.indexOf(start);
  const endIndex = html.indexOf(end);
  if (startIndex === -1 || endIndex === -1 || endIndex < startIndex) {
    throw new Error(`docs/index.html is missing its ${start} / ${end} markers`);
  }
  return `${html.slice(0, startIndex + start.length)}${replacement}${html.slice(endIndex)}`;
};
writeFileSync(
  indexPath,
  between(
    between(readFileSync(indexPath, "utf8"), "uses", usesHtml),
    "apps-grid",
    indexHtmlFor(indexGroups)
  )
);
if (unencoded.size > 0) {
  console.warn(
    `The home page serves PNG for ${[...unencoded].join(", ")}; `
    + "node tools/encode-app-thumbs.mjs writes their WebP copies."
  );
}

// The README's hand-written table had drifted to two Store apps out of
// thirty-four. This table is derived, so publishing an app lists it.
const storeApps = [...catalog.apps].sort((a, b) =>
  a.display_name.localeCompare(b.display_name)
);
// Some Store apps began as examples and still live under examples/, so the
// link follows the package to wherever it is rather than assuming apps/. A
// cell that points at a README which is not there is a 404 on the project's
// front page, so the generator refuses to write one.
const readmeHrefFor = app => {
  const dir = sourceDirFor(app.id);
  const href = dir && `${dir}/${app.id}/README.md`;
  if (!href || !existsSync(resolve(root, href))) {
    throw new Error(`${app.id} is in the README table but has no README.md under apps/ or examples/`);
  }
  return href;
};
const readmeCell = app => {
  const [screenshot, screenshotAlt] = screenshotFor(app);
  const href = readmeHrefFor(app);
  return `<td width="33%" valign="top"><a href="${href}"><img width="230" src="docs/media/site/apps/${screenshot}" alt="${escape(screenshotAlt)}"></a><br><b><a href="${href}">${escape(app.display_name)}</a></b><br>${escape(app.summary)}</td>`;
};
const readmeRows = [];
for (let index = 0; index < storeApps.length; index += 3) {
  const row = storeApps.slice(index, index + 3).map(readmeCell);
  while (row.length < 3) row.push("<td></td>");
  readmeRows.push(`<tr>\n${row.join("\n")}\n</tr>`);
}
const readmeTable = `<table>\n${readmeRows.join("\n")}\n</table>`;
const readmePath = resolve(root, "README.md");
const readmeText = readFileSync(readmePath, "utf8");
const storeStart = "<!-- store-apps:start -->";
const storeEnd = "<!-- store-apps:end -->";
const storeStartIndex = readmeText.indexOf(storeStart);
const storeEndIndex = readmeText.indexOf(storeEnd);
if (storeStartIndex === -1 || storeEndIndex === -1 || storeEndIndex < storeStartIndex) {
  throw new Error(`README.md is missing its ${storeStart} / ${storeEnd} markers`);
}
writeFileSync(
  readmePath,
  `${readmeText.slice(0, storeStartIndex + storeStart.length)}\n${readmeTable}\n${readmeText.slice(storeEndIndex)}`
);
