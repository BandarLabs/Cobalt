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
const collection = file("Collection", ".cobfc");
const feeds = file("Subscriptions", ".opml,.xml");
const key = {
  label: "Name",
  choices: ["openai", "anthropic", "gemini", "exa", "elevenlabs", "lichess", "ravelry"],
};
const token = { label: "API key", type: "password" };
const certificate = { label: "Certificate name" };
const overwrite = "This replaces any existing value with the same name.";
const remove = "Apps using it may stop connecting.";

export const panels = [
  { id: "deck", title: "Deck", local: true },
  { id: "accounts", title: "App accounts" },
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
        "Only trust certificates from an administrator you know. " + overwrite,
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
      actions("browse-off", "Disable Browse"),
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
        file: file("Recording", ".wav,.mp3,.aif,.aiff,.m4a,.flac,.ogg"),
        title,
        band: { label: "Separate instruments", type: "checkbox" },
        part: { label: "Part (optional)" },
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
    id: "flashcards",
    title: "Flashcards",
    tasks: [
      actions("cards-check", "Verify collection", { file: collection }),
      actions("cards-preview", "Preview cards", { file: collection, output: output("New .html file") }),
      actions("cards-import", "Import deck", {
        file: file("Anki deck", ".apkg"),
        output: output("New .cobfc file"),
      }),
      actions("cards-replace", "Import collection", {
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

export function renderTasks(ui, tasks, account = false) {
  const { h, select, primary, change, run, reader, upload, feedback, desk } = ui;
  const area = h("div");
  const current = account ? desk.account : desk.tasks[desk.tool];
  const chosen = tasks.find((task) => task.id === current) || tasks[0];
  const picker = select(
    account ? "App account" : "Action",
    chosen.id,
    tasks.map((task) => [task.id, task.label]),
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
    tasks.length > 1 && h("label", { class: "panel-field" }, account ? "App account" : "Action", picker),
    area,
  );
  function draw(task) {
    const inputs = {};
    const fields = Object.entries(task.fields).map(([key, { label, options, choices, ...attrs }]) => {
      const mounted = ui.volumes.map((r) => [r.volume, r.model + " · " + r.volume]);
      const input =
        key === "volume"
          ? select(label, "", [["", "Choose a connected Kobo"], ...mounted])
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
                required: attrs.type !== "checkbox" && !label.includes("(optional)"),
                ...attrs,
              });
      if (key === "volume") input.required = true;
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
    const clear = () => {
      for (const field of Object.values(inputs)) if (field.type === "password") field.value = "";
    };
    if (inputs.name && inputs.token) inputs.name.addEventListener("input", clear);
    const preview = h("div");
    const submit = () => {
      if (!Object.values(inputs).every((input) => input.reportValidity())) return;
      const warning =
        task.warning || (inputs.replace?.checked && "This will replace existing items on the reader.");
      if (warning && !confirm(task.label + " · " + (inputs.volume?.value || reader) + "?\n" + warning)) return;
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
      clear();
      run(async () => {
        if (account) return change("/api/apps/connect", { app: task.id, ...data });
        data.files = [];
        for (const file of files) {
          const result = await upload("/api/panels/file?name=" + encodeURIComponent(file.name), file, () =>
            feedback("Uploading " + file.name),
          );
          data.files.push(result.upload);
        }
        const response = await change("/api/panels/run", { action: task.id, ...data });
        if (task.id !== "puzzle-preview") return response;
        const { sizes, grids } = response;
        const canvas = h("canvas", { class: "puzzle", role: "img", "aria-label": "Nonogram preview" });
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
          "Grid size",
          best,
          sizes.map((n) => [n, n + " × " + n]),
          (v) => drawGrid(Number(v)),
        );
        const name = h("input", {
          class: "field",
          required: true,
          maxLength: 48,
          "aria-label": "Puzzle name",
          placeholder: "Puzzle name",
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
            name,
            h("label", { class: "tick" }, replace, "Replace puzzles"),
            primary("Send puzzle", () => {
              if (
                !name.reportValidity() ||
                (replace.checked && !confirm("Replace all photo puzzles on " + reader + "?"))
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
        return { kept: true, said: "Choose a grid size to send this puzzle." };
      }, true);
    };
    area.replaceChildren(
      h("div", { class: "panel-fields" }, fields),
      h(
        "div",
        { class: "quiet" },
        task.hint || (inputs.output ? "Enter a new full path in a folder inside your home folder." : ""),
      ),
      h("div", { class: "actions" }, primary(account ? "Connect to " + task.service : task.label, submit)),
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

// The Kobo draws three rows of five. Only the next free slot is assignable.
export function padSlots(page) {
  return Array.from({ length: 15 }, (_, index) => ({
    pad: index + 1,
    key: page.keys[index],
    available: index <= page.keys.length,
  }));
}

export function deckPanel(ui, layout) {
  const { h, button, primary, select, reader, desk, change, run, feedback, openPanel } = ui;
  const { pages, version } = layout;
  const box = h("div");
  let index = Math.max(
    0,
    pages.findIndex((p) => p.name === desk.page),
  );
  let pad = desk.pad || 1;
  const save = (body) => run(() => change("/api/deck", { ...body, version }));
  const tab = (name, selected, click) => button(name, click, { "aria-pressed": String(selected) });
  function draw() {
    const page = pages[index] || { name: "", keys: [] };
    pad = Math.min(pad, page.keys.length + 1, 15);
    const key = page.keys[pad - 1];
    const input = (label, props) =>
      h("input", { class: "field", "aria-label": label, autoComplete: "off", ...props });
    const entry = (label, field) => h("label", { class: "panel-field" }, label, field);
    const name = input("Page name", { maxLength: 24, required: true, value: pages.length ? "" : "Home" });
    const label = input("Label", {
      maxLength: 16,
      required: true,
      value: key?.label || "",
      placeholder: "Calendar",
    });
    const detail = input("Detail", { maxLength: 40, value: key?.detail || "", placeholder: "Optional" });
    const target = input("Target", { required: true, value: key?.run || "", spellcheck: false });
    const privateCommand = button("Show", () => {
      target.type = target.type === "password" ? "text" : "password";
      privateCommand.textContent = target.type === "password" ? "Show" : "Hide";
    });
    const kind = select(
      "Pad action",
      key ? "run" : "url",
      [
        ["url", "Open website"],
        ["launch", "Launch app"],
        ["run", "Run command"],
      ],
      () => {
        target.value = kind.value === "run" ? key?.run || "" : "";
        update();
      },
    );
    function update() {
      target.type = kind.value === "url" ? "url" : key && kind.value === "run" ? "password" : "text";
      target.placeholder = {
        url: "https://example.com",
        launch: "Application name",
        run: "Command on this computer",
      }[kind.value];
      privateCommand.hidden = target.type !== "password";
      privateCommand.textContent = "Show";
    }
    update();
    const confirmRun = h("input", { type: "checkbox", checked: key?.confirm ?? true });
    const project = input("Project folder", { placeholder: "Full project folder path" });
    const submit = () => {
      if ((!page.name && !name.reportValidity()) || !label.reportValidity() || !target.reportValidity()) return;
      desk.page = page.name || name.value.trim();
      desk.pad = pad;
      save({
        action: "set",
        page: desk.page,
        newPage: !page.name,
        pad,
        label: label.value,
        detail: detail.value,
        kind: kind.value,
        target: target.value,
        confirm: confirmRun.checked,
      });
    };
    function selectPage(next) {
      feedback("");
      index = next;
      pad = 1;
      draw();
    }
    box.replaceChildren(
      h(
        "div",
        { class: "deck-top" },
        h(
          "div",
          { class: "tabs" },
          pages.map((p, i) => tab(p.name, index === i, () => selectPage(i))),
          pages.length > 0 &&
            pages.length < 6 &&
            tab("+ Page", index === pages.length, () => selectPage(pages.length)),
        ),
        h(
          "div",
          { class: "tabs" },
          button("Reload", openPanel),
          reader &&
            pages.length > 0 &&
            primary("Send layout", () => {
              if (confirm("Send the saved layout to " + reader + "? Unsaved edits stay here.")) {
                run(() => change("/api/deck", { action: "push", reader }), true);
              }
            }),
        ),
      ),
      h(
        "div",
        { class: "pad-grid" },
        padSlots(page).map((slot) =>
          button(
            [
              h("span", { class: "pad-number" }, String(slot.pad).padStart(2, "0"), slot.key?.confirm && " · Ask"),
              h("strong", null, slot.key?.label || (slot.available ? "+ Add" : "")),
              slot.key?.detail && h("small", null, slot.key.detail),
            ],
            () => {
              pad = slot.pad;
              draw();
            },
            { class: "pad", disabled: !slot.available, "aria-pressed": String(pad === slot.pad) },
          ),
        ),
      ),
      h(
        "div",
        { class: "workbench" },
        h("h3", null, (key ? "Edit pad " : "Add pad ") + pad),
        h(
          "div",
          { class: "panel-fields" },
          !page.name && entry("Page name", name),
          entry("Label", label),
          entry("Detail", detail),
          entry("Pad action", kind),
          entry("Target", h("span", { class: "row" }, target, privateCommand)),
        ),
        h(
          "div",
          { class: "quiet" },
          "Anyone with a paired reader can trigger this action on your computer. Only the layout goes to your Kobo.",
        ),
        h(
          "div",
          { class: "deck-top" },
          h("label", { class: "tick" }, confirmRun, "Ask before running"),
          primary("Save pad", submit),
        ),
      ),
      h(
        "div",
        { class: "actions" },
        button("Pair or start Sidekick", () => {
          desk.tool = "sidekick";
          openPanel();
        }),
      ),
    );
    if (!pages.length)
      box.prepend(
        h(
          "details",
          { class: "presets" },
          h("summary", null, "Start with a preset"),
          h(
            "div",
            { class: "actions" },
            button("Home preset", () => save({ action: "preset", preset: "home" })),
            project,
            button("Build preset", () => save({ action: "preset", preset: "build", folder: project.value })),
          ),
        ),
      );
  }
  draw();
  return box;
}
