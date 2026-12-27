# Featured Article

Reads the one article Wikipedia puts on its front page each day, set as a
chapter: a title page with its picture, then the text from beginning to end.

Links, reference marks, side boxes and navigation are left out. The headings,
paragraphs, quotations, lists, and up to eleven pictures with their captions
are kept.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/title.png" alt="The day's article"><br>The day's article</td>
<td width="50%" valign="top"><img width="300" src="screenshots/second-page.png" alt="A page of it"><br>A page of it</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/day.png" alt="Another day's article"><br>Another day's article</td>
<td width="50%" valign="top"><img width="300" src="screenshots/kept.png" alt="Articles kept on the reader"><br>Articles kept on the reader</td>
</tr>
</table>

## Using it

Opening the app fetches the day's article and keeps it on the reader. The
title page says how long it takes to read. Tap Read, and turn pages.

The clock at the top right lists the articles on the reader. Choose a day
opens any day since 1 January 2016 by its year, month and date. Marked days
are already on the reader and open without Wi-Fi.

An article left half read opens at the same page next time, even if a new one
has come. The new one is fetched behind it and is offered on the title page.

Forty articles are kept. After that the ones from the earliest days go first.

## Sources and licences

Articles come from English Wikipedia through Wikimedia's featured feed and its
page service. Neither needs a key or an account. Text is by Wikipedia's
contributors, under
[CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/). Each article
ends with its address, the version that was read, the licence, and what was
left out.

Every picture has terms of its own, which the app asks for before it fetches
the picture. It shows pictures that are in the public domain, CC0, CC BY or
CC BY-SA, with the maker's name and the licence beside each, and passes over
all others.

The app contains no articles. The one in `fixtures` was made up for tests, and
`tools/make-fixture.py` writes it. `tools/check-feed.py` asks Wikipedia the
app's four questions and says whether the answers can still be read.

## Limits

- English only. On 20 December 2026 the feed also named a featured article in
  Bengali, Chinese, Greek, Hebrew, Japanese and Vietnamese. The typeface books
  are set in does not have those letters, so they are not offered.
- Tables are left out, and the page says where one was.
- Formulas are printed as they are typed, not as they are drawn.
- Sound and film are left out.
- The day's article is fetched when the app is opened, not overnight.
