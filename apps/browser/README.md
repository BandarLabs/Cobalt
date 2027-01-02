# Browser

Read web pages the way you read a book: laid out in pages, turned with a tap.

Browse is still new. Some sites may look wrong or stop working. Use your phone
or computer for banking and payments.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/article.png" alt="The Wikipedia article on Earthrise, NASA’s 1968 photograph"><br>The Wikipedia article on Earthrise, NASA’s 1968 photograph</td>
<td width="50%" valign="top"><img width="300" src="screenshots/section.png" alt="A web page, turned a screen at a time. Text from Wikipedia, CC BY-SA 4.0"><br>A web page, turned a screen at a time. Text from Wikipedia, CC BY-SA 4.0</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/reader.png" alt="The same article in Reader mode"><br>The same article in Reader mode</td>
<td width="50%" valign="top"><img width="300" src="screenshots/links.png" alt="Every link on a page, in a list"><br>Every link on a page, in a list</td>
</tr>
</table>

## Reading and navigation

Browse opens DuckDuckGo by default, on its plain page without scripts. Choose Bing, Google or Kagi under **Settings → Start page**, or **Set as home** on any other page. Words typed in the address bar are searched on the site chosen in Settings. Open **More → Page tools** for Bookmarks, History and Downloads.

Install **Browse** from the App Store on Cobalt 0.3.75 or later. Open it
from Cobalt or follow an HTTP or HTTPS link from an app that
uses Cobalt’s link handler. Tap the address bar to search or edit a URL. Home,
End and the arrow keys move the insertion point. The bottom row holds Back,
Forward, Reload, Zoom and More. Reload becomes Stop while loading.

Use **More → Page tools** for Reader, Page view, sections and links.
Reader paginates text and uses native controls. Page view preserves supported
styles and images. Tap a link on the page or choose it from Links. Tap or
drag the thin scrollbar at the right edge to jump within a document.
The display refreshes when you lift your finger. On older runtimes, the page
arrows still work. Use Zoom to increase, decrease or reset the size.
Browse uses the page’s own form actions, links and submit buttons.
URL-encoded POST forms show the destination before sending over HTTPS.
Browse sends the form once and keeps the response out of the GET cache.
Immediate HTML refreshes can follow a site’s no-script fallback. Pages that
require JavaScript can still refuse a search or ask for verification.

Page view uses two panel pixels per CSS pixel at 100%. It draws text at panel
resolution and sends only the visible page. Colour screens and link-heavy
indexes can open directly in Page view for pages up to 128 KiB. Larger
pages start in Reader so the first screen can appear while pagination continues.
On long pages, Reader lays out up to 32 screens ahead. The scrollbar uses
your approximate position in the text until pagination finishes. On a link
index with a single search box, open
**More → Forms** to search. Other forms, saved copies, fragment links
and truncated documents use Reader. Browse also switches to Reader
when the first layout has no readable detail or text overlaps.

The app and runtime use protocol 19 for the compact bar, address field and
picture links. A picture can carry up to 128 visible link rectangles. Earlier
plain picture frames keep their original encoding.

### Diagrams and long images

Reader draws bounded inline SVG diagrams, MathML and a subset of TeX
without a JavaScript engine. It can include one same-origin HTTPS image in
a diagram. Unsupported formulas may remain as text. Very tall static PNGs
open in strips that follow the normal reading order. Reader decodes the
image a row at a time, keeps the strips in 16 shades of grey and releases
the displayed pixels on a page turn.

For the repeatable desktop comparison with Chrome, see the
[Web Platform Tests runner](tests/wpt/README.md). It checks the native
Page painter. Reader deliberately reflows text to fit the panel.

## Ads and tracking

**Settings → Block ads and trackers** is on by default. Turn it off if a page
breaks. Browse remembers the choice across restarts. The switch controls
which page requests go out and which ad spaces are hidden. It does not
change the separate cookie rules.

Browse and Smalt share the same local data. No list service sees the URLs
you visit. The [domain rules](data/left-out.txt) cover subdomains.
The [AdAway snapshot](data/adaway.txt) matches exact host names. YouTube
rules cover separate ad requests and sponsored cards. They leave the player
and media streams alone, so ads inside a stream can still play.

The [AdAway default blocklist](https://github.com/AdAway/adaway.github.io/blob/40757f166b5d1534e67400b5b93f5c822ae84319/hosts.txt)
by Kicelo, Dominik Schuermann and [AdAway contributors](https://github.com/AdAway/adaway.github.io/commits/master/hosts.txt)
is used under [CC BY 3.0](https://creativecommons.org/licenses/by/3.0/).
We removed comments, addresses and localhost, sorted the hosts in byte
order and removed duplicates. The snapshot keeps its own license.

## Location for this page

On an HTTPS page with scripts, open **Settings → Location for this page**.
Enter latitude, longitude and optionally an accuracy radius in metres.
For example, `51.5, -0.12, 5000` gives the page a point with a 5 km radius.
The default radius is 10 km. Choose a point near the centre of town if you
only want to share a town. The site receives the coordinates exactly as
entered, even with a large radius.

Sharing starts off. The permission applies to this document only. After
sharing, try the site's location button again. Use **Stop sharing** to
revoke access. The site may keep data it has already read. Embedded frames
and offline copies cannot request a position.

With the field empty, **Saved city** uses the weather city or, if unset,
the city selected in Time Zone. It works offline on runtimes that supply
a city when Browse starts. Restart Browse after changing that setting.
Check the point before sharing, especially if the time-zone city is far away.

Choosing the IP option contacts [ipaddress.you](https://ipaddress.you/api).
That service sees your public IP. Browse sends no site address, page cookies
or history. Both suggestions round to a tenth of a degree and use at least
a 25 km radius. Neither is shared with the page until you tap **Share**.
If the lookup fails, use the saved city or enter coordinates yourself.

This product includes GeoLite Data created by MaxMind, available from
https://www.maxmind.com.

## Pages without JavaScript

Pages run their scripts on the reader. When a page is slow or misbehaves,
open **…** and choose **Render without JavaScript**. The page loads again as
it came, with what its site made for browsers that run no scripts. The choice
is about this page only and stays until you choose **Render with JavaScript**
in the same place.

## Export to Reader

Open an article, tap **…** at the bottom and choose **Export to Reader**.
Browse uses the same article extraction and EPUB writer as Send to Kobo.
Choose **Open in Reader** to start reading or **Done** to keep browsing.
The copy is available offline in Books and in Browse’s Downloads.

When Browse is paired with a computer for JavaScript rendering, the
computer makes the book: it loads the page in Chrome when it needs
scripts, and holds pages too large for the reader. If the computer does
not answer within a minute, or has no book for the page, export runs on
the Kobo as below, with no extra message.

Export on the Kobo uses the same article in Page view and Reader, even
when the text view shows only part of a long page. It includes available
cached pictures and never resubmits a form. If the page is still loading,
go back to the page, wait for it to finish and choose **Export to Reader**
again. If Browse could not keep the complete source or find an article,
it explains why the page was not saved.

## Downloads

Tap a link to a file, or a button that makes one, and Browse keeps it at
once. The page stays where it is. A line over the bar says **Saved** with the
file's name and **Open** beside it, and the next touch puts the line away.
Nobody is asked whether they meant it. A page gets one file for each touch:
what it sends without one, or after the first, is not kept.

This is the same for a link the page marks as a download, a file the page
makes itself, and a file a server sends to be kept. The browser checks the
name and contents before publishing a file. A file of a kind Browse cannot
keep is refused in the same line. A second file of a name gets a number and
never replaces the first. If more files are asked for while one is on its
way, Browse queues up to eight and keeps them one after another. Open
**Downloads** on the start screen, or under **More** and **Page tools**, to
see saved files.

| Format | Limit | How it opens |
| --- | ---: | --- |
| EPUB or UTF-8 TXT | 4 MiB | Cobalt reader, and listed in Books |
| JPEG or PNG | 2 MiB | One-page EPUB in Books |
| PDF | 32 MiB | A link to a PDF opens it when it is here. One marked as a download is kept for later. Both are in Books. |
| JSON, CSV, XML or log text | 4 MiB | Plain text, from Downloads only |
| Markdown or HTML | 4 MiB | Cobalt reader, and listed in Books |

The PDF check looks for the header and a final end marker. EPUB checks cover the
mimetype and package entries. These checks cannot guarantee that a book is
well formed. The runtime can report insufficient storage during a write.

## Limits and verification

Pages are read up to 2 MiB. Relative links and forms use the final address
after redirects unless the page supplies a base. Older runtimes can only
report the requested address. Page view accepts a bounded set of
CSS rules and images. External images use HTTPS, with up to 16 sources, 1 MiB
per body and 4 MiB of retained compressed bytes. Unsupported images may
appear as text. Interactive sites, logins and complex layouts can fail.

Run `python3 scripts/check-apps-sim.py --all-routes browser` from the repository
root. The routes exercise the address field, forms, menus, zoom, links, page
turns and navigation history. The browser unit tests also cover cropped and
zoomed link targets on monochrome and colour profiles.

### Native colour coverage, November 24, 2026

<img width="360" src="screenshots/native-colour-blocks.png" alt="Native Colour page with red and blue headings, nested coloured quotes, a coloured table, preformatted text and a form control">
<img width="360" src="screenshots/native-colour-controls.png" alt="Native Colour form with red search label, blue select label, green checkbox label and purple authored submit label">

These are actual Clara Colour simulator captures, ideal RGB rather than
calibrated physical-panel appearance. The page and the form remain native
controls. These captures came from an earlier development build.

- Text colour is tied to the same parsed DOM source, not matched by words.
- Native headings, quotes and table cells retain inline bold/slant treatments;
  these are synthetic treatments on installed type, not arbitrary CSS families.
- Preformatted text keeps spaces and blank lines in the embedded monospaced
  face. Inline code in native prose also uses that face. Code inside headings,
  quotes and table cells retains the block face.
- Control colours apply to the actual authored title source. Generated labels
  and details stay neutral. Nested multicolour labels, per-option and editable
  value styling are not complete authored-control styling.
- More than 256 native colour spans are simplified with a visible note, keeping
  text. Heavy heading/quote/table fragmentation can use plain text to preserve
  the tail and following content within the layout budget.

Physical colour quality, device RSS/latency, complete font/CSS fidelity and
unsupported formats remain unverified or unsupported. These captures do not
close the Nickel-equivalence or hardware-readiness gates.
