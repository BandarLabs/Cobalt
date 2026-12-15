# Optional JavaScript rendering for Browse

The reader can ask a paired computer to open a public page in an installed
Chrome or Chromium. JavaScript runs only on the computer. Browse receives
a snapshot, then the computer closes the tab. Ordinary links, page turns,
history and supported native forms work on the reader. A map, media player
or calculator in a snapshot cannot respond to JavaScript events.

Use a Browse build with companion support and matching builds of the CLI
and Sidekick helper. On the computer install Node.js 20 or later and Chrome
or Chromium. Cobalt bundles neither. If automatic detection misses them,
set KOBO_NODE and KOBO_CHROMIUM to the executable paths before starting the
helper.

1. Run `kobo sidekick init --browser` with the reader connected. The usual
   Sidekick setup also pairs the other companion apps. Add `--tailnet` to
   use only the Tailscale name or `--sim` to pair the simulator.
2. Follow any certificate restart instructions, then run `kobo sidekick run`.
3. Open Browse. Eligible pages use Chromium first. If the helper is absent,
   busy, slow, or returns an unusable page, Browse requests it directly.
   A page that also fails directly follows the usual offline and retry rules.
4. To pause sharing for this session, choose More → Page tools → Use Kobo only.
   This changes subsequent requests. Reload to fetch the current page again.
   Use computer restores paired rendering for eligible requests.
5. To stop sharing page addresses persistently, run `kobo sidekick init --no-browser`
   for that reader and reopen Browse.

The reader sends the HTTPS page URL over paired TLS. Paths can include
private information. Pages with queries, local names, IP literals or
nonstandard ports stay on the reader. Fragments are stripped before sharing.
The helper uses a separate random token, one temporary browser profile per request,
a public IPv4 HTTPS proxy,
one render at a time and a 512 KiB snapshot limit. A redirect to another
origin falls back to direct browsing. The helper never receives the
reader's cookies, credentials or POST bodies. Like native pages, a returned
snapshot may be cached by the reader.

## What the reader displays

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
