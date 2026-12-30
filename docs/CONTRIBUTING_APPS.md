# Contributing applications

A Store contribution has only two hand-authored parts: app source and one
concise manifest. The contributor command generates website files as ordinary
reviewable outputs. Contributors do not hand-edit release catalogs,
minimum-platform tables, package lists, signing configuration, GitHub
releases, or Stable promotion inputs.

## Screenshots for publication

Use a fresh simulator profile with sample data or public works. Check each
screen at full size, including the status bar and keyboard suggestions.
Keep network scans, paired device names, addresses, account details, codes
and private files out of the README and site. Check image metadata too.

When replacing a screenshot, check the app README, the gallery under
`docs/media/site/apps/`, its captions and any guides using the image.
Refresh the thumbnails, the site and the companion app listing in order.

```sh
node tools/encode-app-thumbs.mjs
node tools/generate-app-pages.mjs
node tools/store-listing.mjs
```

## Add an app

Create `apps/<app-id>/` with:

- `cobalt-app.json`, copied from `templates/app/cobalt-app.json`;
- a `Cargo.toml` like an existing app's (`apps/morse/Cargo.toml` is a small
  one), with the package named `kobo-<app-id>`;
- `src/main.rs`, where the runtime identity passed to `kobo_sdk::run` is
  `<app-id>`. `kobo new` writes a starting point;
- `words.tsv`, if the app is to be shown in more than English. See
  [Translate an app](#translate-an-app).

Then add `"apps/<app-id>"` to `members` in the root `Cargo.toml`.

The only Store metadata file is `apps/<app-id>/cobalt-app.json`:

```json
{
  "id": "example",
  "display_name": "Example",
  "short_label": "Example",
  "summary": "Describe what the app lets a Kobo owner do.",
  "version": "1.0.0",
  "release_notes": "Initial release with the app's primary reader workflow.",
  "glyph": "app",
  "capabilities": []
}
```

`package` is derived as `kobo-<id>` and cannot be supplied. `Cargo.toml`
inherits the workspace version with `version.workspace = true`; the app's own
version is the manifest's `version` and nothing else. The contributor check and
the Node test suite refuse a Cargo manifest that repeats a version of its own,
which is how thirty-one of them came to disagree with their manifests.
`minimum_cobalt_version` is normally derived from the current SDK protocol and
capability policy in `tools/protocol-minimums.json`. An app may supply a newer
version as an explicit compatibility floor; it can never lower the derived
minimum.

`glyph` names the mark the launcher and the Store draw for the app, such as
`book`, `dice` or `map`. The names that can be published are the glyphs
runtimes up to 0.3.33 draw and the marks listed in `MARKS` in
`crates/kobo-app-store/src/model.rs`, each beside the glyph it stands in as.
Pick a mark no other app wears: two apps with the same picture look like one
app on the launcher.

Runtimes up to 0.3.33 refuse a whole catalog over a glyph name they do not
know, so every channel publishes two signed catalogs. Runtimes from 0.3.34
read `cobalt-app-catalog-v2.json`, which names the mark. Older runtimes read
`cobalt-app-catalog.json`, where the same entry wears the stand-in. Because
those runtimes check a bundle against its entry byte for byte, an app may only
wear a mark when its `minimum_cobalt_version` is 0.3.34 or later, and the
publisher refuses the catalog otherwise. A new mark needs a stand-in in
`MARKS`, a name in `crates/kobod/src/app_store.rs`, and a wire fallback below
the protocol that added it.

Optional `opens_links` names the web pages the app opens when somebody taps a
link to one in Browse or in any other app:

```json
"opens_links": {
  "since": "1.2.0",
  "links": [
    { "hosts": ["stories.example"], "paths": ["/works/{number}"] }
  ]
}
```

`since` is the first version of the app that implements `on_open_url`. Hosts
are whole names, so a subdomain is listed on its own. In a path, `{number}`
stands for digits and `{name}` for one piece made of letters, digits, `-`, `_`
and `.`; everything else is matched exactly. Declare only pages the app shows
better than a browser would, and no more of a site than that. Two apps cannot
declare the same page.

A link opens the app when it is `https`, somebody tapped it, and `since` or a
later version is installed. Everything else opens in Browse as before:
redirects, forms, links to a place within a page, and links tapped in the app
that declares them. Treat the address as untrusted input, check it again in
`on_open_url`, and do nothing lasting until the owner asks. Leave Back to the
runtime on the first screen, which returns to where the link was tapped, and
offer the page itself with `open_url`.

The runtime carries these declarations in its own build. A new or changed one
takes effect with the next Cobalt release, not with the app's update.

Optional `setup.steps` may describe account or self-hosting prerequisites.
Use one to six short steps. Links must be absolute HTTPS URLs without embedded
credentials. Setup text is website-only and never enters the signed package.

The effective registry is assembled from Cobalt's built-in base entries and every
source-adjacent `apps/*/cobalt-app.json` and
`examples/*/cobalt-app.json`; duplicate IDs or packages fail closed.

## Translate an app

The owner picks a language in Settings, and an app brings its own
translations. Write the app in English as usual and put the other languages in
`apps/<app-id>/words.tsv`, with tabs between the columns:

```text
en	de	fr
New game	Neues Spiel	Nouvelle partie
Remove {0}?	{0} entfernen?	Supprimer {0} ?
{#0} rows left	Noch {0} Reihen	Encore {0} rangs
```

The first line names the languages, starting with `en`. The tags are the first
column of `locales/interface.tsv`. Bring the ones you have: in any other
language the whole app is shown in English, its shared buttons too, so that no
screen is in two languages. A table with only `en` in it is a fair start, and
is what `kobo new` writes.

Carry the table in `main`, before the app runs:

```rust
fn main() {
    kobo_sdk::language::carry(kobo_sdk::words!("../words.tsv"));
    let _ = kobo_sdk::run("example", Example::default());
}
```

Nothing changes in the code that draws. The app sends its screens in English,
and the runtime looks each message up before it measures the page.

- `{0}` stands for any value, such as a title or a name. It is never
  translated.
- `{#0}` stands for a number and nothing else. Use it when little text is
  left around the value, or `{0} rows` would also take "Count the rows".
- A message has to match whole. Text the table lacks stays in English.
- Common buttons such as Cancel, Save and Try again need no row. A row of
  your own stands before the shared one.
- Text the app paints into a picture or breaks into pages itself never passes
  the runtime as a message. Ask `kobo_sdk::language::say` for it.

`node tools/app-words.mjs --check` says what is wrong with a table and on which
line. The Node test suite runs the same check. See an app in a language with
`COBALT_LANGUAGE=de kobo dev`.

The table travels inside the program. Cobalt releases that know nothing of it
run the app as before, in English, so a table does not raise the app's minimum
version. The name and summary in the Store come from Cobalt's own tables.

The apps that were here before this have their translations in Cobalt's
tables, which stay for the versions people already have. To move one, run
`node tools/app-words.mjs --take <app-id>`, carry the result, and give the app
a new version. From then on its new wording goes in its own table.

## Update an existing app

Edit its source and the same `cobalt-app.json`; there is no update form or
second manifest.

- If anything in the app's own directory that is built into it changed (its
  source, `Cargo.toml` beyond version lines, or `cobalt-app.json`), set a
  strictly newer numeric version and add `release_notes` describing the
  user-visible result.
- If only tests outside the app, setup instructions, the README and its
  `screenshots/`, drive scripts, or the platform under the app (shared
  crates, `Cargo.lock`, the toolchain) changed, leave the version alone and
  omit release notes. The app keeps its published build until its next
  version.

CI derives this decision from the last published Beta transaction. Placeholder
notes such as “Update” or “Bug fixes” are rejected with the changed fields
listed. Unaffected apps neither bump versions nor rebuild.

## Run the one contributor check

From the repository root:

```sh
node tools/app-contribute.mjs \
  --manifest apps/<app-id>/cobalt-app.json \
  --dry-run
```

That one command:

1. validates the directory, Cargo package, manifest, capabilities, and
   generated registry;
2. downloads the current Beta provenance and determines whether this app
   actually needs a version/release-note change;
3. derives the protocol and minimum compatible Cobalt release;
4. regenerates the website pages from every manifest;
5. runs workspace formatting plus the app's tests and strict clippy;
6. cross-builds and verifies the static ARMv7 hard-float executable; and
7. builds a deterministic pathless `.cobalt-app` and signed Beta-shaped
   catalog using the public test-only fixture key, and writes hashes and
   derived values under `target/app-contribute/<app-id>/`.

Commit the generated changes it makes to `docs/apps/<app-id>/`,
`docs/sitemap.xml`, `docs/index.html` and the app table in `README.md`. They are automation output, not additional metadata to design
or maintain.

The preview exercises the same bundle/catalog commands as publishing, but its
key and `example.invalid` URL make it impossible to mistake for a release.
There is intentionally no local publish mode.

If the ARM compiler is missing, install `gcc-arm-linux-gnueabihf` on Debian,
or `brew install messense/macos-cross-toolchains/armv7-unknown-linux-musleabihf`
on macOS. Every failure
names the failed command and the next corrective action.

For interactive layout work:

```sh
cd apps/<app-id>
cargo run --manifest-path ../../crates/kobo-cli/Cargo.toml -- dev
```

Tests should validate screens with `CLARA_BW_METRICS`, including tappability
and stable layout after state changes.

## Licensing

An app links `kobo-sdk`, which is AGPL-3.0-only with no linking exception, so
the app is AGPL-3.0 as well, whether it lives here or in a checkout of its own.
Content an app bundles, such as puzzles, texts, fonts or images, needs a
licence that allows redistribution on those terms; name it in the app's README
and in [THIRD-PARTY.md](../THIRD-PARTY.md). The SDK crates are not on
crates.io, so an app is built from this repository.

## Pull request and Beta publication

Open the app pull-request template against `beta`. Human review is for product
policy: purpose, licensing, capabilities, setup requirements, and whether the
public/demo evidence is appropriate. Mechanical release work is automated.

Pull-request CI has read-only repository permissions and runs:

- formatting, Node policy tests, and the Rust tests and strict clippy for
  every package the change reaches, including the packages built on it;
- generated registry/page freshness;
- targeted ARM build/static verification only for affected apps; and
- published-version/protocol compatibility gates.

The plan job's summary lists what a run checked and why. Before a change
reaches `beta`, the merge queue runs the whole suite on it; while `beta` has
no merge queue, pull requests into it run the whole suite themselves.

After merge to `beta`, `Publish apps`:

1. selects only affected apps and reuses unchanged verified binaries;
2. builds each selected ARM app on an isolated runner;
3. downloads immutable binaries onto a separate signing runner;
4. creates deterministic signed packages and the complete signed Beta catalog;
5. records source commit, workflow run/attempt, and catalog SHA-256;
6. archives versioned catalog/signature/provenance transaction assets for
   rollback; and
7. moves the fixed Beta catalog pointer only after every referenced package is
   present.

The signing seed exists only in the publish job. Fork pull requests, build
jobs, tests, and contributors never receive it. Build jobs have read-only
permissions; only the final publish job receives `contents: write`.

Run the documented `kobo beta-store-smoke` local fixture and attended device
proof after publication. Automation retains exact catalog/package identities,
functional evidence, and mandatory public-route marketing artifacts. Physical
hardware is never assumed by ordinary CI.

## Stable promotion

Merge the tested Beta commit to `main`, then dispatch **Promote tested beta
apps** from `main` with three inputs: the full 40-character tested commit, the
SHA-256 of the tested Beta `cobalt-app-catalog.json`, and the confirmation
`promote-apps-` followed by the commit's first 12 characters. No signature,
seed or release upload is handled by hand.

Promotion checks that the current Beta catalog has that digest and that its
provenance names the tested commit, downloads every package the catalog names,
and compares exact size and SHA-256. Stable package assets are copied byte for
byte and never rebuilt. Only the signed Stable catalog is regenerated, to
replace Beta asset URLs with Stable ones; its provenance records the tested
Beta commit and source catalog digest, and a copy of it is archived per
workflow run and attempt.

Human approval is for merging policy-sensitive app changes and for promotion.
Formatting, tests, builds, signing, publication, provenance checks and byte
copying are automated.
