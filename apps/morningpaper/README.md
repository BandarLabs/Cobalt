# Morning Paper

Makes one paper a day out of the feeds you choose. It has a front page,
sections, a reading time, and a last page.

The first time you open it after four in the morning it reads every feed you
ticked, picks as many stories as fit in the minutes you allow, and stops. When
you have turned the last page there is nothing more until tomorrow.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/front.png" alt="The front page"><br>The front page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/lead.png" alt="A story and its picture"><br>A story and its picture</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/inside.png" alt="Reading on"><br>Reading on</td>
<td width="50%" valign="top"><img width="300" src="screenshots/last-page.png" alt="The last page"><br>The last page</td>
</tr>
</table>

## Using it

1. Open the app and tick the feeds you want. Six are ticked to begin with.
2. Choose Make the paper. After this the paper is made when you open the app,
   once a day.
3. On the front page, a headline opens its story, the right side of the page
   starts at the first story, and the line at the foot opens the contents.
   Inside the paper, pages follow on from one story to the next.

Settings holds the longest paper (15, 30, 45 or 60 minutes), whether stories
have photographs, and whether the front page is the printed one or a list.
Changes count from the next paper.

The paper from the day before stays until the new one is whole. If there is no
Wi-Fi, the app says so and the last paper is still there. Eight papers are
kept, then the oldest is removed.

### Your own feeds

Export your feeds as an OPML file from a feed reader, then on a computer:

    kobo send FILE --to morningpaper

They are added, ticked, the next time the app is opened. Up to 60 are kept.
Addresses have to begin with https.

## How a paper is made

- Every feed is asked once. Each one gets a story in the paper before any gets
  a second, and a different feed goes first each day.
- Stories from the last four days come first. Older ones, up to thirty days,
  are used only to fill the space that is left. A story is never printed twice.
- Reading time is worked out at 230 words a minute.
- The lead is the newest long story that has a photograph.
- A feed that sends only a summary goes under In brief, a few lines each.
- Feeds that did not answer are named on the last page.

## How it differs from Daily Brief and Feeds

Daily Brief shows the headline list of one site and fetches it again whenever
you ask. Feeds follows everything you subscribe to, shows what is unread, and
is for keeping up. Morning Paper does neither: it takes a fixed number of
minutes from all your feeds at once, prints them as one dated issue, has no
unread count, and cannot be refreshed for more. What did not fit is not
listed anywhere.

## Where the stories come from

The app contains no articles. It holds the addresses of sixteen public feeds,
and the reader fetches them from their publishers. Each was checked on 25
December 2026: it answered over HTTPS and carried its stories whole.

| Section | Feeds |
| --- | --- |
| World | Global Voices, The Conversation |
| Reporting | ProPublica, The 19th |
| Science | MIT News, The Conversation, health |
| Environment | Grist, The Conversation, environment |
| Technology | IEEE Spectrum, Electronic Frontier Foundation, The Register, The Conversation, technology |
| Arts and ideas | JSTOR Daily, Literary Hub, Open Culture, The Conversation, arts |

What they publish belongs to them. Every story is printed with its source, and
its author when the feed gives one. `tools/check-feeds.py` asks all sixteen
again and says which no longer qualify.

The paper in `fixtures/kept` is for tests. Its stories, places and people were
made up for this project, and `tools/make-fixture.py` writes it.

## Limits

- The paper is made when the app is opened, not overnight: an app cannot wake
  a sleeping reader. It takes as long as the slowest feed.
- Only JPEG and PNG photographs can be printed. Some feeds send only WebP, and
  their stories have none.
- The printed front page can set only the Latin alphabet. A paper in
  another script opens on the contents instead, and is read the same way.
- The printed front page stays white when the screen is set to dark. The list
  and the stories follow the setting.
- A feed over 4 MB cannot be read.
