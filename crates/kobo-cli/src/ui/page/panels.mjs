import { interpolate } from "./logic.mjs";
import { microphone } from "./recording.mjs";

// Each entry owns the fields and actions that appear for one app. Action
// ids select fixed, validated operations in ui/api/panels.rs.
const file = (label, accept) => ({ type: "file", label, accept });
const output = (placeholder = "New folder path") => ({ label: "Save as", placeholder });
const folder = { label: "Source folder", placeholder: "Full path inside your home folder" };
const replace = { type: "checkbox", label: "Replace existing items on the reader" };
const title = { label: "Title" };
const actions = (id, label, fields = {}, warning = "") => ({ id, label, fields, warning });
const send = (id, fields) => actions(id, "Send to reader", fields);
const comic = file("Comic", ".cbz");
const puzzle = file("Photo", ".png,.jpg,.jpeg");
const story = file("Story", ".z3,.z5,.z8,.zcode");
const pattern = {
  file: file("Pattern", ".pdf,.md,.txt"),
  caption: { label: "Title (optional)" },
  section: { label: "Section (optional)" },
};
const pack = file("Pack manifest", ".json");
const deck = file("Anki deck", ".apkg");
const collection = file("Collection", ".cobfc");
const feeds = file("Subscriptions", ".opml,.xml");
const key = {
  label: "Name",
  choices: ["openai", "anthropic", "gemini", "exa", "elevenlabs", "lichess", "ravelry"],
};
const application = { application: { label: "App name", maxLength: 256, placeholder: "Text Editor" } };
const token = { label: "API key", type: "password" };
const certificate = { label: "Certificate name" };
const overwrite = "This replaces any existing value with the same name.";
const remove = "Apps using it may stop connecting.";

export const panels = [
  { id: "deck", title: "Deck", local: true },
  { id: "accounts", title: "App accounts" },
  {
    id: "files", title: "File Tools", local: true,
    tasks: [
      actions("check-dictionary", "Check dictionary", { file: file("Dictionary", ".tsv,.zip") }),
      actions("save-article", "Save article as EPUB", { address: { label: "Article URL" }, output: output("New .epub file") }),
      actions("save-page", "Convert saved web page", { file: file("Saved web page", ".html,.htm"), address: { label: "Original URL" }, output: output("New .epub file") }),
      actions("convert-pdf", "Convert PDF to EPUB", { file: file("PDF", ".pdf"), output: output("New .epub file") }),
    ],
  },
  {
    id: "access",
    title: "Keys & Certificates",
    tasks: [
      actions("key-set", "Save API key", { name: key, token }, overwrite),
      actions("key-list", "List key names"),
      actions("key-remove", "Remove key", { name: key }, remove),
      actions(
        "trust-set",
        "Trust certificate",
        { name: certificate, file: file("PEM certificate", ".pem,.crt") },
        ["Only trust certificates from an administrator you know.", overwrite],
      ),
      actions("trust-list", "List trusted certificates"),
      actions("trust-remove", "Remove certificate", { name: certificate }, remove),
    ],
  },
  {
    id: "receive",
    title: "Receive Files",
    tasks: [
      actions("receive", "Receive files", {
        source: { label: "From app", options: ["books", "chat", "draft", "habits", "inkling", "todo", "verses"] },
        output: output(),
      }),
    ],
  },
  {
    id: "sidekick",
    title: "Sidekick",
    read: true,
    tasks: [
      actions("pair-tailnet", "Pair over Tailscale", {}, "This pairs the reader with this computer."),
      actions("browse-on", "Enable Browse", {}, "Allow your paired Kobo to browse through this computer."),
      actions("browse-off", "Disable Browse", {}, "Your reader will stop using this computer to render web pages."),
      actions("keeper-status", "Check login settings"),
      actions("keeper-on", "Start Sidekick at login", {}, "Keep the helper running, maintain pairing and watch the send queue when you sign in."),
      actions("keeper-off", "Stop starting Sidekick at login", {}, "Stop the background keeper and remove its login item."),
      ...["codex", "claude"].map((id) =>
        actions(
          id,
          "Connect " + (id === "codex" ? "Codex" : "Claude"),
          {},
          "This changes the coding tool’s settings on this computer.",
        ),
      ),
    ],
  },
  {
    id: "frame",
    title: "Frame",
    read: true,
    tasks: [
      actions("frame-preview", "Preview album", { folder, output: output() }),
      actions("frame-restore", "Restore previous album", {}, "Replace the current album with the last backup."),
    ],
  },
  {
    id: "musicstand",
    title: "Music Stand",
    read: true,
    tasks: [
      actions("music-score", "Make score", {
        file: file("Recording or MIDI", ".wav,.mp3,.aif,.aiff,.m4a,.flac,.ogg,.aac,.caf,.mid,.midi"),
        title,
        band: { label: "Separate instruments", type: "checkbox" },
        part: { label: "Part (optional)" },
        tempo: { label: "Beats per minute (optional)", type: "number", min: 30, max: 300, step: "any" },
        output: output(),
      }),
    ],
  },
  {
    id: "vault",
    title: "Vault",
    read: true,
    tasks: [
      actions("vault-preview", "Preview note", { file: file("Note", ".md,.txt") }),
      actions("vault-ingest", "Read synced notes", { folder }),
    ],
  },
  {
    id: "stash",
    title: "Stash",
    tasks: [
      actions("stash-preview", "Preview sync", { folder }),
      actions("stash-sync", "Sync clippings", { folder },
        "Save read status and new tags to unchanged notes on this computer and replace the Stash list on the reader. Reopen Stash after syncing."),
      actions("stash-push", "Send only", { folder },
        "Replace the Stash list on the reader with this folder. Notes on this computer stay unchanged."),
    ],
  },
  {
    id: "flashcards",
    title: "Flashcards",
    tasks: [
      actions("cards-check", "Verify collection", { file: collection }),
      actions("cards-preview", "Preview cards", {
        file: collection,
        card: { label: "Card number (optional)", type: "number", min: 1, step: 1, placeholder: "1" },
        output: output("New .html file"),
      }),
      actions("cards-import", "Convert deck locally", {
        file: deck,
        output: output("New .cobfc file"),
      }),
      actions("cards-merge", "Merge deck into a copy", {
        file: deck,
        existing: collection,
        output: output("New .cobfc file"),
      }),
      actions("cards-replace", "Convert collection locally", {
        file: file("Anki collection", ".colpkg"),
        output: output("New .cobfc file"),
      }),
      actions(
        "cards-send",
        "Send collection",
        { file: collection },
        "The collection replaces the reader’s current cards.",
      ),
      actions(
        "cards-stage",
        "Stage over USB",
        { file: collection, volume: { label: "Mounted Kobo" } },
        "This replaces the staged collection on the selected USB volume.",
      ),
      actions("cards-reviews", "Save review log", {
        volume: { label: "Mounted Kobo" },
        output: output("New .ndjson file"),
      }),
      actions("cards-status", "Check importer"),
      actions("cards-formats", "Supported formats"),
    ],
  },
  {
    id: "birds",
    title: "Birds",
    read: true,
    tasks: [
      actions("bird-send", "Send saved sighting", {
        file: file("Snapshot", ".json"),
        photo: file("Picture", ".jpg,.jpeg,.png"),
      }),
    ],
  },
  { id: "paperterm", title: "Paperterm", read: true },
  {
    id: "mirror",
    local: true,
    title: "Mirror",
    tasks: [
      actions("mirror-on", "Turn on Mirror", {}, "This shows what is open on this computer on your paired Kobo while Mirror is open there."),
      actions("mirror-off", "Turn off Mirror"),
      actions("mirror-hold", "Keep this page"),
      actions("mirror-follow", "Follow the screen again"),
      actions("mirror-status", "Check Mirror"),
      actions("mirror-list", "List excluded apps"),
      actions("mirror-never", "Never show an app", application),
      actions("mirror-allow", "Allow an app again", application, "Windows of this app may appear on your Kobo when Mirror is on."),
      actions("mirror-page", "Show a web page", {
        address: { label: "Web address", placeholder: "https://" },
      }),
      actions("mirror-file", "Show a file", {
        file: file("Document, book or picture", ".epub,.pdf,.docx,.odt,.html,.htm,.md,.txt,.png,.jpg,.jpeg"),
      }),
      actions("mirror-clear", "Take the page away"),
      actions("mirror-ocr", "Check OCR model"),
      actions("mirror-ocr-get", "Download OCR model", {}, "Download 658 MB to read scanned pages, formulas and tables locally on this Mac."),
      actions("mirror-ocr-remove", "Remove OCR model", {}, "Delete the local model and use pictures for formulas and tables."),
    ],
  },
  {
    id: "sync",
    app: "syncthing",
    title: "Sync",
    read: true,
    tasks: [
      actions("sync-plan", "Review sync plan"),
      actions("publish-frame", "Publish Frame"),
      actions("publish-vault", "Publish Vault"),
    ],
  },
  {
    id: "fieldbook",
    title: "Fieldbook",
    tasks: [
      actions("pack-check", "Inspect pack", { file: pack }),
      actions("pack-folder-check", "Inspect pack folder", { folder }),
      actions("pack-folder-send", "Send pack with photos", { folder, replace }),
      actions("pack-list", "List on Kobo"),
      actions("pack-new", "Create pack", {
        file: file("Species list", ".csv"),
        title,
        region: { label: "Region (optional)" },
        output: output("New .json file"),
      }),
      actions("pack-photos", "Download photos", { file: pack, output: output() }),
      actions("pack-export", "Export checklist", { output: output("New .csv file") }),
      send("pack-send", { file: pack, replace }),
    ],
  },
  {
    id: "nonograms",
    title: "Nonograms",
    tasks: [
      actions("puzzle-preview", "Preview puzzles", { file: puzzle }),
      send("puzzle-send", {
        file: puzzle,
        name: { label: "Puzzle name", maxLength: 48 },
        size: { label: "Grid size", type: "number", min: 5, max: 25, value: 9 },
        replace,
      }),
    ],
  },
  {
    id: "needles",
    title: "Needles",
    tasks: [
      actions("pattern-check", "Preview pattern", pattern),
      actions("pattern-prepare", "Prepare pattern", { ...pattern, output: output("New .md file") }),
      send("pattern-send", { ...pattern, replace }),
      actions("converter-status", "Check converter"),
      actions(
        "converter-install",
        "Install converter",
        {},
        "Download and install the PDF converter on this computer.",
      ),
    ],
  },
  {
    id: "rss",
    title: "Feeds",
    tasks: [actions("feed-check", "Check subscriptions", { file: feeds }), send("feed-send", { file: feeds })],
  },
  {
    id: "panels",
    title: "Panels",
    tasks: [
      actions("comic-check", "Inspect comic", { file: comic }),
      actions("comic-preview", "Preview comic", { file: comic, output: output() }),
      send("comic-send", { file: comic, replace }),
    ],
  },
  {
    id: "parser",
    title: "Parser",
    tasks: [
      actions("story-check", "Inspect story", { file: story }),
      send("story-send", { file: story, replace }),
    ],
  },
];

// One selection, one CLI plan or push. The first line gives byte lengths
// for the bounded reader in companions.rs. The browser can stream File
// objects directly without reading the whole album into JavaScript.
export function selectionUpload(files, { app, reader, plan, replace, title, fit, message = interpolate }) {
  const frame = app === "frame";
  if (app === "wallpaper" && (!files.length || files.some(file => !/\.(png|jpe?g)$/i.test(file.name)))) {
    throw new Error(message("Choose JPEG or PNG wallpapers."));
  }
  if (!files.length) throw new Error(frame ? message("Choose JPEG, PNG, GIF or WebP photos.") : message("Choose PDFs or page images."));
  if (files.length > 512) throw new Error(message("Choose up to 512 files at once."));
  const names = new Set();
  for (const file of files) {
    if (!file.size) throw new Error(message("{0} is empty.", file.name));
    if (names.has(file.name)) throw new Error(message("More than one file is named {0}. Choose files with unique names.", file.name));
    names.add(file.name);
  }
  const header = new Blob([JSON.stringify(files.map(file => [file.name, file.size])), "\n"]);
  if (header.size > 65536) throw new Error(message("Choose fewer files or shorten their names."));
  const query = new URLSearchParams({ app, reader, batch: "1", plan: plan ? "1" : "0", replace: replace ? "1" : "0" });
  if (frame) {
    query.set("album", title.trim());
    query.set("fit", fit);
  } else if (app === "musicstand") query.set("score", title.trim() || message("Sheet music"));
  return { query, body: new Blob([header, ...files]) };
}

export function accountFields(account) {
  const fields = {};
  if (account.server) fields.server = { label: "Server", placeholder: account.example };
  if (account.client) {
    fields.client = { label: "Client ID" };
    fields.secret = { label: "Client secret", type: "password" };
  }
  if (account.username) fields.username = { label: "Username" };
  fields.token = { label: account.username ? "Password" : "Access token", type: "password" };
  return fields;
}

export function appTool(id, accounts) {
  const tool = panels.find((panel) => (panel.app || panel.id) === id);
  if (tool) return tool.id;
  if (accounts.some((account) => account.id === id)) return "accounts";
  return null;
}

// Use the service's host, not the browser's platform. Keep the complete
// registry immutable so reconnects cannot carry over a different set of actions.
export function tasksForComputer(tasks, computer) {
  const windows = computer.os === "windows";
  return tasks
    .filter((task) => {
      if (task.id === "convert-pdf") return computer.convert_pdf;
      if (task.id.startsWith("mirror-ocr")) return computer.mirror_ocr;
      if (task.id === "keeper-on" || task.id === "keeper-off") return !windows;
      return true;
    })
    .map((task) => {
      if (task.id.startsWith("pack-folder-")) {
        return { ...task, hint: "Choose the folder created by Download photos. It contains packs.v1, attribution.json and the accompanying pictures." };
      }
      if (task.id === "mirror-on") {
        const hint = {
          macos: "Use Cobalt for Mac. Allow Accessibility for text and Screen Recording for pictures in System Settings → Privacy & Security.",
          linux: "Mirror uses desktop accessibility. Restart browsers if prompted. On Wayland, choose from readable windows. Without systemd, keep kobo mirror watch running.",
          windows: "Mirror uses Windows UI Automation and starts at login. Open PDFs in Edge or Chrome to follow their text.",
        };
        return { ...task, hint: hint[computer.os] };
      }
      if (task.id === "mirror-file") {
        const hint = windows
          ? "For PDFs, open the file in Edge or Chrome and turn on Mirror, or send the original to Books."
          : computer.os === "linux"
            ? "PDFs need poppler-utils. Scans are shown as pictures."
            : "PDFs need Cobalt for Mac. The optional OCR model requires Apple silicon.";
        const file = task.fields.file;
        return { ...task, hint, fields: { file: windows ? { ...file, accept: file.accept.replace(".pdf,", "") } : file } };
      }
      if (task.id === "mirror-never" || task.id === "mirror-allow") {
        return { ...task, hint: "Enter one app name. Password managers and private browser windows stay excluded." };
      }
      return task;
    });
}

// File preparation and USB transfers do not need a saved network reader.
// The CLI still validates every input and the current mount before a write.
const offlineActions = new Set([
  "frame-preview", "music-score", "vault-preview", "feed-check", "story-check",
  "keeper-status", "keeper-on", "keeper-off", "browse-off", "codex", "claude", "sync-plan",
  "comic-check", "comic-preview", "puzzle-preview", "pattern-check", "pattern-prepare",
  "converter-status", "converter-install", "pack-check", "pack-folder-check",
  "pack-new", "pack-photos", "cards-check", "cards-preview", "cards-import",
  "cards-merge", "cards-replace", "cards-reviews", "cards-stage", "cards-status", "cards-formats",
]);

export function availableTasks(panel, reader) {
  if (reader || panel.local) return panel.tasks;
  return panel.tasks?.filter(task => offlineActions.has(task.id));
}

export function renderTasks(ui, definitions, account = false) {
  const tasks = account ? definitions : tasksForComputer(definitions, ui.computer);
  const { h, select, primary, change, run, reader, upload, feedback, desk, translated, formatMessage } = ui;
  const area = h("div");
  // Only actions using the very same source definition share a selection.
  // A new tool or reader gets a new map, and confirmations are never reused.
  const sources = new Map();
  const current = account ? desk.account : desk.tasks[desk.tool];
  const chosen = tasks.find((task) => task.id === current) || tasks[0];
  const picker = select(
    translated(account ? "App account" : "Action"),
    chosen.id,
    tasks.map((task) => [task.id, translated(task.label)]),
    (id) => {
      if (account) desk.account = id;
      else desk.tasks[desk.tool] = id;
      feedback("");
      draw(tasks.find((task) => task.id === id));
    },
  );
  const block = h(
    "div",
    { class: "workbench" },
    tasks.length > 1 && h("label", { class: "panel-field" }, translated(account ? "App account" : "Action"), picker),
    area,
  );
  function draw(task) {
    const inputs = {};
    const fields = Object.entries(task.fields).map(([key, { label: words, options, choices, ...attrs }]) => {
      const label = translated(words);
      if (attrs.placeholder) attrs.placeholder = translated(attrs.placeholder);
      const mounted = ui.volumes.map((r) => [r.volume, r.model + " · " + r.volume]);
      const source = task.fields[key];
      const input = sources.get(source) ?? (
        key === "volume"
          ? select(label, "", [["", translated("Choose a connected Kobo")], ...mounted])
          : options
            ? select(
                label,
                options[0],
                options.map((value) => [value, value]),
              )
            : h("input", {
                class: attrs.type === "checkbox" ? "check" : "field",
                "aria-label": label,
                autoComplete: "off",
                required: attrs.type !== "checkbox" && !words.includes("(optional)"),
                ...attrs,
              }));
      if (key === "volume") input.required = true;
      if (!account && (attrs.type === "file" || key === "folder" || key === "caption" || key === "section")) {
        sources.set(source, input);
      }
      inputs[key] = input;
      if (choices) input.setAttribute("list", "key-names");
      return h(
        "label",
        { class: attrs.type === "checkbox" ? "tick" : "panel-field" },
        attrs.type === "checkbox" ? [input, label] : [label, input],
        choices &&
          h(
            "datalist",
            { id: "key-names" },
            choices.map((value) => h("option", { value })),
          ),
      );
    });
    if (inputs.volume && !ui.volumes.length) {
      area.replaceChildren(h("p", { class: "quiet" }, translated("Connect your Kobo by USB and choose Connect on the reader. The mounted reader will appear here.")));
      return;
    }
    const clear = () => {
      for (const field of Object.values(inputs)) if (field.type === "password") field.value = "";
    };
    if (inputs.name && inputs.token) inputs.name.addEventListener("input", clear);
    const preview = h("div");
    const submit = () => {
      if (!Object.values(inputs).every((input) => input.reportValidity())) return;
      const warning =
        task.warning || (inputs.replace?.checked && "This will replace existing items on the reader.");
      const hostAction = task.id.startsWith("mirror-") || task.id.startsWith("keeper-");
      const target = !hostAction && (inputs.volume?.value || reader) || translated("this computer");
      if (warning && !confirm(translated(task.label) + " · " + target + "?\n" + [warning].flat().map(text => translated(text)).join(" "))) return;
      const data = { reader };
      const files = [];
      for (const [key, input] of Object.entries(inputs)) {
        if (input.type === "file") files.push(input.files[0]);
        else
          data[key] =
            input.type === "checkbox"
              ? input.checked
              : input.type === "number"
                ? input.valueAsNumber
                : input.value;
      }
      const downloaded = task.id === "pack-photos" ? () => {
        preview.replaceChildren(primary(translated("Review pack with photos"), () => {
          picker.value = "pack-folder-check";
          picker.dispatchEvent(new Event("change"));
          sources.get(folder).value = data.output;
        }));
      } : undefined;
      const madeScore = task.id === "music-score" && reader ? () => {
        preview.replaceChildren(h("div", { class: "actions" },
          primary(formatMessage("Send score to {0}", reader), () => run(() =>
            change("/api/app/push", { reader, app: "musicstand", generated: data.output }))),
        ));
      } : undefined;
      if (madeScore || downloaded) {
        preview.replaceChildren();
        area.oninput = () => preview.replaceChildren();
      }
      clear();
      run(async () => {
        if (account) return change("/api/apps/connect", { app: task.id, ...data });
        data.files = [];
        for (const file of files) {
          const result = await upload("/api/panels/file?name=" + encodeURIComponent(file.name), file, () =>
            feedback(formatMessage("Uploading {0}", file.name)),
          );
          data.files.push(result.upload);
        }
        const response = await change("/api/panels/run", { action: task.id, ...data });
        if (task.id !== "puzzle-preview") return response;
        const { sizes, grids } = response;
        const canvas = h("canvas", { class: "puzzle", role: "img", "aria-label": translated("Nonogram preview") });
        const drawGrid = (side) => {
          const cells = grids[sizes.indexOf(side)];
          const ctx = canvas.getContext("2d");
          canvas.width = canvas.height = side * 16;
          ctx.fillStyle = "#bdc6ce";
          ctx.fillRect(0, 0, canvas.width, canvas.height);
          cells.forEach((on, i) => {
            ctx.fillStyle = on ? "#172638" : "#fff";
            ctx.fillRect((i % side) * 16, Math.floor(i / side) * 16, 15, 15);
          });
        };
        const best = sizes.reduce((a, b) => (Math.abs(b - 9) < Math.abs(a - 9) ? b : a));
        const size = select(
          translated("Grid size"),
          best,
          sizes.map((n) => [n, n + " × " + n]),
          (v) => drawGrid(Number(v)),
        );
        const name = h("input", {
          class: "field",
          required: true,
          maxLength: 48,
          "aria-label": translated("Puzzle name"),
          placeholder: translated("Puzzle name"),
        });
        const source = files[0];
        inputs.file.onchange = () => preview.replaceChildren();
        const replace = h("input", { type: "checkbox" });
        preview.replaceChildren(
          canvas,
          h(
            "div",
            { class: "actions" },
            size,
            reader && name,
            reader && h("label", { class: "tick" }, replace, translated("Replace puzzles")),
            reader && primary(translated("Send puzzle"), () => {
              if (
                !name.reportValidity() ||
                (replace.checked && !confirm(formatMessage("Replace all photo puzzles on {0}?", reader)))
              )
                return;
              run(async () => {
                const { upload: id } = await upload(
                  "/api/panels/file?name=" + encodeURIComponent(source.name),
                  source,
                  () => {},
                );
                return change("/api/panels/run", {
                  action: "puzzle-send",
                  files: [id],
                  reader,
                  name: name.value,
                  size: Number(size.value),
                  replace: replace.checked,
                });
              }, true);
            }),
          ),
        );
        drawGrid(best);
        return { kept: true, said: reader ? translated("Choose a grid size to send this puzzle.") : translated("Choose a grid size to preview this puzzle.") };
      }, !["browse-on", "browse-off", "pair-tailnet"].includes(task.id), undefined, madeScore || downloaded);
    };
    const action = primary(account ? formatMessage("Connect to {0}", task.service) : translated(task.label), submit);
    area.replaceChildren(
      task.id === "music-score" && microphone(ui, inputs, action),
      h("div", { class: "panel-fields" }, fields),
      h(
        "div",
        { class: "quiet" },
        translated(task.hint || (inputs.output ? "Enter a new full path in a folder inside your home folder." : "")),
      ),
      h("div", { class: "actions" }, action),
      preview,
    );
  }
  draw(chosen);
  return block;
}

export function accountsPanel(ui, accounts) {
  return renderTasks(
    ui,
    accounts.map((account) => ({
      ...account,
      label: account.title + (account.service === account.title ? "" : " · " + account.service),
      fields: accountFields(account),
    })),
    true,
  );
}

export function ankiLink(query) {
  const page = "https://ankiweb.net/shared/decks";
  const search = query.trim();
  return search ? page + "?" + new URLSearchParams({ search }) : page;
}

export function isAnki(name) {
  return /\.(apkg|colpkg)$/i.test(name ?? "");
}

export function ankiSummary(text) {
  const lines = text.split(/\r?\n/);
  const last = (prefix) =>
    lines
      .findLast((line) => line.startsWith(prefix))
      ?.slice(prefix.length)
      .trim();
  return {
    summary: last("Flashcards: ") || "Flashcards updated on your Kobo.",
    study: last("Study note: "),
  };
}

// The command supplies the icon names. These are the matching monochrome
// drawings for the editor, picker and adaptive key grid.
export const deckIcons = {
  default: "M3 3h7v7H3zM14 3h7v7h-7zM3 14h7v7H3zM14 14h7v7h-7z",
  play: "M6 3v18l14-9z",
  pause: "M5 4h4v16H5zM15 4h4v16h-4z",
  next: "M4 4v16l12-8zM20 4v16",
  previous: "M20 4v16L8 12zM4 4v16",
  "volume-up": "M3 9h4l5-5v16l-5-5H3zM16 8q4 4 0 8m3-11q6 7 0 14",
  "volume-down": "M3 9h4l5-5v16l-5-5H3zM16 8q4 4 0 8",
  headphones: "M3 16v-4a9 9 0 0 1 18 0v4M3 13h5v7H5q-2 0-2-2zM21 13h-5v7h3q2 0 2-2z",
  music: "M8 17V5l12-2v12M8 9l12-2M8 17a3 3 0 1 1-6 0 3 3 0 0 1 6 0M20 15a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  timer: "M20 14a8 8 0 1 1-16 0 8 8 0 0 1 16 0M10 2h4m-2 0v4m0 8 4-4",
  power: "M12 2v10M6 5a9 9 0 1 0 12 0",
  lock: "M5 10h14v11H5zM8 10V7a4 4 0 0 1 8 0v3m-4 5v2",
  app: "M3 4h18v16H3zM3 9h18M6 6.5h.1M9 6.5h.1",
  web: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M3 12h18M12 3q-8 9 0 18 8-9 0-18",
  mail: "M2 5h20v14H2zM2 5l10 8 10-8",
  note: "M5 3h14v13l-5 5H5zM14 21v-5h5M8 8h8M8 12h6",
  calendar: "M3 5h18v16H3zM7 3v4m10-4v4M3 10h18m-13 5 3 3 5-5",
  folder: "M2 5h7l3 3h10v12H2zM2 11h20",
  terminal: "M3 4h18v16H3zM7 9l3 3-3 3m6 0h4",
  test: "M8 3h8M10 3v7L4 19q-1 2 2 2h12q3 0 2-2l-6-9V3m-7 12h10",
  check: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M8 12l3 3 5-6",
  keyboard: "M2 6h20v12H2zM6 10h.1m4 0h.1m4 0h.1m4 0h.1M8 14h8",
  build: "M2 7l10-5 10 5-10 5zM2 12l10 5 10-5M2 17l10 5 10-5",
  status: "M4 20V9h3v11zM11 20V4h3v16zM18 20v-7h3v7z",
  download: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0M12 7v10m-4-4 4 4 4-4",
  refresh: "M20 11a8 8 0 1 0-2 7M20 5v6h-6",
  light: "M9 17q0-2-2-4a7 7 0 1 1 10 0q-2 2-2 4zM10 21h4",
  book: "M12 6Q7 3 2 5v15q5-2 10 1 5-3 10-1V5q-5-2-10 1v15",
  photo: "M3 4h18v16H3zM3 18l6-6 4 4 3-3 5 5M17 9a1.5 1.5 0 1 1-3 0 1.5 1.5 0 1 1 3 0",
  settings: "M4 6h16M4 12h16M4 18h16M8 4v4m8 2v4m-6 2v4",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6",
  chat: "M3 4h18v13H9l-6 4zM7 9h10M7 13h6",
};

export const padColumns = (count) => (count <= 4 ? 2 : count <= 9 ? 3 : 4);

export function padAction(key) {
  if (!key) return { kind: "launch", target: "" };
  const command = key.run;
  // Only classify simple CLI-generated commands. Preserve compound commands verbatim.
  const mac = /^open -a (?:([\w.-]+)|'([^']+)')$/.exec(command);
  const linux = /^gtk-launch ([\w.-]+) \|\| \1$/.exec(command);
  const web = /^(?:open|xdg-open) '(https?:\/\/[^']+)'$/.exec(command);
  const win = /^start "" "([^"%!]+)"$/.exec(command);
  if (mac) return { kind: "launch", target: mac[1] || mac[2] };
  if (linux) return { kind: "launch", target: linux[1] };
  if (web) return { kind: "url", target: web[1] };
  if (win) return { kind: /^https?:\/\//.test(win[1]) ? "url" : "launch", target: win[1] };
  return { kind: "run", target: command };
}

export function deckPanel(ui, layout) {
  const { h, button, primary, select, reader, desk, change, run, feedback, openPanel, shape, translated, formatMessage } = ui;
  const { pages, version, icons, presets, max_pages } = layout;
  const box = h("div");
  const title = (id) => id.replaceAll("-", " ").replace(/\b\w/g, (c) => c.toUpperCase());
  const icon = (id) =>
    shape(
      "svg",
      {
        viewBox: "0 0 24 24",
        class: "key-icon",
        "aria-hidden": "true",
        fill: "none",
        stroke: "currentColor",
        "stroke-width": 1.8,
        "stroke-linecap": "round",
        "stroke-linejoin": "round",
      },
      shape("path", { d: deckIcons[id] || deckIcons.default }),
    );
  let index = Math.max(
    0,
    pages.findIndex((p) => p.name === desk.page),
  );
  let pad = desk.pad || 1;
  const save = (body) =>
    run(
      () => change("/api/deck", { ...body, version }),
      false,
      body.action === "preset" ? formatMessage("Added the {0} page.", title(body.preset)) : null,
    );
  const input = (label, props) =>
    h("input", { class: "field", "aria-label": label, autocomplete: "off", ...props });
  const entry = (label, field) => h("label", { class: "panel-field" }, label, field);
  function selectPage(next) {
    index = next;
    desk.page = pages[index]?.name;
    desk.pad = pad = 1;
    feedback("");
    draw();
  }
  const presetBox = () => {
    const full = pages.length >= max_pages;
    const folder = input(translated("Project folder"), {
      placeholder: translated("Full path to your project"),
      required: true,
      hidden: true,
    });
    const add = button(
      translated("Add preset"),
      () => {
        if (!preset.value || (preset.value === "build" && !folder.reportValidity())) return;
        desk.page = title(preset.value);
        desk.pad = 1;
        save({ action: "preset", preset: preset.value, folder: folder.value });
      },
      { disabled: true },
    );
    const preset = select(
      translated("Preset"),
      "",
      [
        ["", translated("Choose preset")],
        ...presets.map((id) => [id, translated({ build: "Build a project", home: "Home controls" }[id] || title(id))]),
      ],
      () => {
        add.disabled = !preset.value;
        folder.hidden = preset.value !== "build";
      },
    );
    for (const opt of preset.options) opt.disabled = pages.some((p) => p.name.toLowerCase() === opt.value);
    preset.disabled = full;
    return h("div", { class: "tabs" }, preset, folder, add);
  };
  function draw() {
    const page = pages[index] || { name: "", keys: [] };
    const count = page.keys.length;
    pad = Math.min(pad, count + 1, 15);
    const key = page.keys[pad - 1];
    const action = padAction(key);
    const name = input(translated("Page name"), { required: true, maxLength: 24, value: pages.length ? "" : translated("Home") });
    const label = input(translated("Label"), {
      class: "field pad-label",
      required: true,
      maxLength: 16,
      value: key?.label || "",
      placeholder: translated("Calendar"),
    });
    const detail = input(translated("Description"), { maxLength: 40, value: key?.detail || "", placeholder: translated("Optional") });
    const target = input(translated("Target"), { required: true, value: action.target, spellcheck: false });
    const reveal = button(translated("Show"), () => {
      target.type = target.type === "password" ? "text" : "password";
      reveal.textContent = target.type === "password" ? translated("Show") : translated("Hide");
    });
    const kind = select(
      translated("Pad action"),
      action.kind,
      [
        ["launch", translated("Open app")],
        ["url", translated("Open website")],
        ["run", translated("Run command")],
      ],
      () => {
        target.value = kind.value === action.kind ? action.target : "";
        update();
      },
    );
    function update() {
      target.type = kind.value === "url" ? "url" : key && kind.value === "run" ? "password" : "text";
      target.placeholder = {
        url: "https://example.com",
        launch: translated("Application name"),
        run: translated("Command on this computer"),
      }[kind.value];
      reveal.hidden = target.type !== "password";
      reveal.textContent = translated("Show");
    }
    update();
    const preview = h("span", { class: "icon-preview" }, icon(key?.icon));
    const chosen = select(
      translated("Icon"),
      key?.icon || "default",
      icons.map((id) => [id, translated(title(id))]),
      (id) => preview.replaceChildren(icon(id)),
    );
    const check = h("input", { type: "checkbox", checked: key?.confirm ?? true });
    const submit = () => {
      if ((!page.name && !name.reportValidity()) || !label.reportValidity() || !target.reportValidity()) return;
      if (kind.value === "url" && !/^https?:\/\//.test(target.value))
        return feedback(translated("Enter a web address that starts with http:// or https://."), true);
      desk.page = page.name || name.value.trim();
      desk.pad = pad;
      save({
        action: "set",
        page: desk.page,
        newPage: !page.name,
        pad,
        label: label.value,
        detail: detail.value,
        icon: chosen.value,
        kind: kind.value,
        target: target.value,
        confirm: check.checked,
      });
    };
    const pageChoices = pages.map((p, i) => [i, p.name]);
    if (!page.name) pageChoices.push([index, translated("New page")]);
    const pagePicker = select(translated("Page"), index, pageChoices, (value) => selectPage(Number(value)));
    const adding = () => {
      desk.pad = pad = count + 1;
      draw();
      box.querySelector(".pad-label").focus();
    };
    box.replaceChildren(
      h(
        "div",
        { class: "deck-top" },
        h(
          "div",
          { class: "tabs" },
          pagePicker,
          button(translated("New page"), () => selectPage(pages.length), {
            disabled: !page.name || pages.length >= max_pages,
          }),
        ),
        presetBox(),
      ),
      pages.length >= max_pages
        ? h("p", { class: "quiet" }, formatMessage("All {0} pages are in use.", max_pages))
        : h("span"),
      h(
        "div",
        { class: "pad-grid columns-" + padColumns(count) },
        page.keys.map((item, i) =>
          button(
            [
              h(
                "span",
                { class: "key-heading" },
                icon(item.icon),
                item.confirm && h("span", { class: "key-confirm" }, translated("Ask")),
                h("span", { class: "pad-number" }, String(i + 1).padStart(2, "0")),
              ),
              h("strong", null, item.label),
            ],
            () => {
              desk.pad = pad = i + 1;
              draw();
            },
            {
              class: "pad",
              title: item.detail || item.label,
              "aria-pressed": String(pad === i + 1),
              "aria-label": formatMessage("Pad {0}", i + 1) + ", " + item.label + (item.confirm ? translated(", confirmation required") : ""),
            },
          ),
        ),
      ),
      h(
        "div",
        { class: "deck-top" },
        h(
          "div",
          { class: "tabs" },
          count > 0 && count < 15 && button(translated("Add pad"), adding),
          h("span", { class: "quiet" }, formatMessage("{0} of 15 pads", count)),
        ),
        h(
          "div",
          { class: "tabs" },
          button(translated("Reload"), openPanel),
          reader &&
            pages.length > 0 &&
            button(translated("Send layout"), () => {
              if (confirm(formatMessage("Send the saved layout to {0}? Unsaved edits stay here.", reader)))
                run(() => change("/api/deck", { action: "push", reader }), true);
            }),
        ),
      ),
      h(
        "div",
        { class: "workbench" },
        h("h3", null, formatMessage(key ? "Edit pad {0}" : "Add pad {0}", pad)),
        h(
          "div",
          { class: "panel-fields" },
          !page.name && entry(translated("Page name"), name),
          entry(translated("Label"), label),
          entry(translated("Description"), detail),
          entry(translated("Icon"), h("span", { class: "row" }, preview, chosen)),
          entry(translated("Pad action"), kind),
        ),
        entry(translated("Target"), h("span", { class: "row" }, target, reveal)),
        h(
          "p",
          { class: "quiet deck-explain" },
          translated("A paired reader can trigger saved actions on this computer. Commands stay here."),
        ),
        h(
          "div",
          { class: "deck-top" },
          h("label", { class: "tick" }, check, translated("Ask before running")),
          h(
            "div",
            { class: "tabs" },
            button(translated("Cancel"), () => {
              if (!page.name && pages.length) return selectPage(0);
              pad = desk.pad = Math.min(pad, count || 1);
              feedback("");
              draw();
            }),
            primary(translated("Save pad"), submit),
          ),
        ),
      ),
      h(
        "div",
        { class: "actions" },
        button(translated("Pair or start Sidekick"), () => {
          desk.tool = "sidekick";
          openPanel();
        }),
      ),
    );
  }
  draw();
  return box;
}
