# Optional JavaScript rendering for Browse

The reader can ask a paired computer to open a public page in an installed
Chrome or Chromium. Browse loads pages locally by default, even after pairing.
JavaScript runs only on the computer when you request it. With snapshot
pairing the computer closes the tab after returning a snapshot. Ordinary
links, page turns, history and supported native forms work on the reader. A map, media player
or calculator in a snapshot cannot respond to JavaScript events.

Use a Browse build with companion support and matching builds of the CLI
and Sidekick helper. On the computer install Node.js 20 or later and Chrome
or Chromium. Cobalt bundles neither. If automatic detection misses them,
set KOBO_NODE and KOBO_CHROMIUM to the executable paths before starting the
helper.

1. Run `kobo sidekick init --browser` for snapshots or
   `kobo sidekick init --browser-live` to also allow interactive tabs.
   Interactive tabs share taps and entered text with the computer. The usual
   Sidekick setup also pairs the other companion apps. Add `--tailnet` to
   use only the Tailscale name or `--sim` to pair the simulator.
2. Follow any certificate restart instructions, then run `kobo sidekick run`.
3. Open a page in Browse and choose **More → Render with JavaScript**.
   Without pairing, the menu shows setup instructions. If Sidekick is
   unavailable, start it and choose **Try again** or dismiss the dialog.
   Reloading an ordinary page or opening another link stays local.
4. To remove the pairing, run `kobo sidekick init --no-browser` for that
   reader using the same saved name or device address. Reopen Browse.
   If the reader is lost, run `kobo sidekick revoke-browser` on the computer.
   This revokes every Browse credential on that computer without contacting a reader.

Restart Sidekick after updating it. Old shared pairings allow snapshots only.
The first explicit Browse pairing change retires the shared credential for
all readers. Pair each reader again to give it a separate credential.
Pairing again with the same reader name or address replaces its previous grant.

The reader sends the whole HTTPS page URL, query and port included, over
paired TLS to the computer it was paired with. Local names and IP literals
stay on the reader. Fragments are stripped before sharing. The helper's
browser connects only to public addresses, on any port, so a page's scripts
cannot reach the computer's home network.
The helper uses a separate random token, one temporary browser profile per request,
a public IPv4 HTTPS proxy,
one render at a time and a 512 KiB snapshot limit. A redirect to another
origin falls back to direct browsing. The helper never receives the
reader's cookies, credentials or POST bodies. Like native pages, a returned
snapshot may be cached by the reader.

## Export to Reader through the computer

With any Browse pairing, **Export to Reader** asks the computer for the
book first, at `POST /browser/export` on the same listener, with the same
token and the same address rule. The helper runs `kobo clip`, which
downloads the page and loads it in Chrome when the download is not enough,
then makes the book with the clipper `kobo clip` and the send queue use.
The book, at most 4 MiB, comes back in the answer and Browse saves it as
it saves its own. Every Browse grant allows it; `kobo sidekick browser off`
revokes the grant and with it this route.

Browse waits up to a minute over both addresses, trying the second only
when the first does not answer. When the computer is off, answers without
a book, or runs out of time, Browse makes the book on the reader as before
and says nothing about the computer. The helper makes one book at a time,
gives each 45 seconds, and refuses a page whose name resolves to a private
address before the download starts. Pictures in the page are fetched by
the clipper, as with any `kobo clip`.

## Interactive tabs

For Google Maps, open `https://www.google.com/maps` and choose
**More → Render with JavaScript**. Use live pairing for interactive search.
Choose **More → Read on Kobo** to return to the original page.
Existing snapshot pairings stay read-only. Use matching builds of Browse,
the Cobalt runtime (which reports the tap position), and Sidekick.

Tap a text field to open the Kobo keyboard. Browse shows your edits in
the page when the field fits. A separate editor handles small, clipped
or multiline fields. Keystrokes stay on the reader until you choose
**Set**, **Enter** or **Search**. Set replaces the value. Enter and Search
also press Enter. To discard the edit, tap Back, the top × or the page
outside the field.

More offers scrolling, zoom and Pan to point. Choose a point on the map to move it towards the centre.
Reload updates the frame without repeating the last click or submission.

On readers that report two contacts, spread two fingers to zoom in or
pinch them together to zoom out. Lift both fingers to see one zoom step.
Maps zooms around the initial midpoint. Reader mode uses the nearest
available type size for each zoom step and keeps the current passage.
Other live pages reflow in Chrome and may move
as their layout changes. The toolbar still works on single-touch readers.

Sidekick uses Chrome's debugging pipe and a fresh profile. It does not use
your normal browser session. The visible address and browsing session stay
on the original origin. A new origin, a disconnected helper or an invalid
reply ends the tab. Live frames use 16 shades of grey, including on colour
devices. They update after actions, so animation, video and continuous
dragging are unsuitable. The tab expires after two minutes idle or fifteen
minutes total.

Direct same-origin EPUB, PDF, TXT, PNG and JPEG links open Browse’s
confirmation dialog. The reader downloads approved files without Chrome
cookies. Use local Browse for files on another origin.

Avoid private information in interactive tabs. Password fields and controls
marked for card data or one-time codes do not offer the remote keyboard.

Browse keeps the original document for local reading. It never retries an
input action or saves a live frame to history. A disconnected tab cannot
preserve JavaScript state. Google Maps itself requires JavaScript, so the
local page cannot draw a map.

## What the reader displays in snapshot mode

For monochrome screens Browse requests the measured content area in panel
pixels. The helper can send HTML plus 16-level grayscale screens and a map
of ordinary links. The reader accepts a matching viewport, up to ten screens,
16 megapixels total, 512 link rectangles and a 512 KiB response. It checks
the decoded size of each screen before drawing. The HTML supplies Reader,
form navigation and the list of permitted destinations. A small index can
be kept in memory for Back. Reload always requests a new copy.

Colour readers and fragment jumps use HTML. The helper also prefers HTML for
visible input fields, oversized pages and layouts that move during capture.
A failed paired request falls back to the reader. A connection timeout backs
off for 30 seconds. Switching modes never submits a form.

See the [100-page benchmark](../../tools/browser-benchmark/README.md) for
repeatable checks with and without the helper.

## PDF previews

With live pairing, **Preview PDF with computer** opens an eligible public
PDF link in Chrome. It uses the original URL and never sends a local file.
Use **More → Scroll down** to read further. Back returns to the download
prompt. Saving is a separate action and keeps the original PDF in Books.
Preview requires a connection and a Chrome installation with PDF viewing
enabled. After saving, Books and Browse can open the PDF offline.
