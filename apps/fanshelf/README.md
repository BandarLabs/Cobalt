# Fanshelf

Fanshelf is an **unofficial reader** for [Archive of Our Own (AO3)](https://archiveofourown.org/).
Save public works to your Kobo and read them offline.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/shelf.png" alt="The shelf, with an unread update"><br>The shelf, with an unread update</td>
<td width="50%" valign="top"><img width="300" src="screenshots/work.png" alt="A work with new chapters found"><br>A work with new chapters found</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/updates.png" alt="Each work with its update status"><br>Each work with its update status</td>
<td width="50%" valign="top"><img width="300" src="screenshots/fandom-filter.png" alt="The shelf filtered to one fandom"><br>The shelf filtered to one fandom</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/manage.png" alt="Choose downloads to remove"><br>Choose downloads to remove</td>
<td width="50%" valign="top"><img width="300" src="screenshots/reading.png" alt="Reading Old Friends and New Fancies, a 1913 sequel to Jane Austen"><br>Reading Old Friends and New Fancies, a 1913 sequel to Jane Austen</td>
</tr>
</table>

## Features

- Enter a public work number or link to preview the rating, archive warnings
  and summary. Choose **Save for later** to keep a local entry, or
  **Download & read** to open the EPUB. Back leaves a preview unsaved.
- Open **Summary & tags** for longer summaries, word counts, relationships
  and other tags when available. Fanshelf keeps up to 16 KiB of summary text.
- **Continue reading** opens the last book you read at the saved place. Reading
  places, highlights and notes survive a new download.
- **Filter** shows offline, unread, complete or ongoing works. Crossovers
  appear under each fandom. Check an older work for updates to refresh its
  fandoms and summary.
- Tap a title in **Updates** to open its details. **Update all** checks works
  in progress and downloads new chapters for works you keep offline. An
  unopened update stays marked until you open the book.
- **Manage** lists downloads in the current view. Select copies to remove,
  then confirm. Saved works and reading places stay on the shelf.
- Store up to 96 works and follow up to 24 public AO3 tags. The tag feed
  shows which works you have already saved.
- Adult content needs an explicit confirmation. Works restricted to logged-in
  users cannot be downloaded, and the app says so.

## How it uses AO3

Fanshelf is a personal reading tool, not a crawler.

- Every request follows something you did: opening a work, downloading it,
  opening a tag or checking for updates. Update all checks your works in
  progress one at a time and downloads only the ones that changed. There is
  no background checking, prefetching, search scraping or mirroring.
- One request at a time, at least one second apart, identified as
  `kobo-fanshelf/0.2.0 (+https://github.com/BandarLabs/Cobalt)`.
- When AO3 asks it to slow down, it waits as long as AO3 says, up to an hour.
- Downloads over 4 MiB are refused. A new copy replaces the old one only after
  it has fully downloaded, and only if it is the work: when AO3 sends a web
  page instead, the old copy stays.
- AO3 currently offers HTML files and no EPUBs. Fanshelf turns the HTML into an
  EPUB on the reader, with a contents list of its chapters. When AO3 offers an
  EPUB again, Fanshelf takes that instead.
- The HTML holds the addresses of a work's pictures and not the pictures, so
  Fanshelf fetches them from the sites their author put them on and saves them
  with the work. Those sites see your reader ask, as they would a browser.

If the Organization for Transformative Works asks for this behaviour to change
or stop, it will.

## Limits

- AO3 has no public API, so work details come from its public web pages and
  may break when AO3 changes them.
- No sign-in, so locked works, bookmarks, subscriptions, kudos, comments and
  Marked for Later are not available.
- A work keeps up to 32 JPEG and PNG pictures of 2 MB each, and 8 MB in all.
  Other formats, larger pictures and ones their site no longer has are left
  out.
- No free-text search, recommendations or automatic update checks.
- Tested on a Kobo Clara BW only.

## Permissions

- `network`: fetches works, feeds and downloads from AO3.
- `frontlight-control`: the light button on a reading page.

## Development

```sh
cargo test -p kobo-fanshelf
python3 scripts/check-apps-sim.py fanshelf
```

To capture the screenshots with made-up data:

```sh
cd apps/fanshelf
FANSHELF_DEMO=1 cargo run -p kobo-cli -- dev 127.0.0.1:8787
cd ../..
cargo run -p kobo-cli -- drive --ideal \
  --script apps/fanshelf/drive.kobo \
  --shots apps/fanshelf/screenshots
```

`scripts/quality/check-fanshelf-epub-sim.py` covers downloading and reading
against a local test server. Without `FANSHELF_DEMO`, the simulator makes real
requests to AO3.

## Credits

Fanshelf is unofficial and not affiliated with the Organization for
Transformative Works. Works belong to their authors and Fanshelf never
republishes them.
