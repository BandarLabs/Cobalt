<p align="center">
  <img src="docs/logo.svg" width="220" alt="Cobalt">
</p>

<p align="center"><strong>Apps and an SDK for Kobo e-readers.</strong></p>

<p align="center">
  <a href="https://github.com/BandarLabs/Cobalt/actions/workflows/ci.yml"><img src="https://github.com/BandarLabs/Cobalt/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/BandarLabs/Cobalt/actions/workflows/apps.yml"><img src="https://github.com/BandarLabs/Cobalt/actions/workflows/apps.yml/badge.svg?branch=main" alt="Publish apps"></a>
  <a href="https://github.com/BandarLabs/Cobalt/releases/latest"><img src="https://img.shields.io/github/v/release/BandarLabs/Cobalt?color=brightgreen" alt="Latest release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/github/license/BandarLabs/Cobalt?color=brightgreen" alt="License"></a>
</p>

Cobalt adds apps to Kobo e-readers. It includes a launcher, an app store, a
Rust SDK, a runtime that runs each app in its own restricted process, and a
simulator for building apps without a device.

Install Cobalt once over USB. After that, apps install, update and uninstall
over Wi-Fi, and your Kobo's own reader stays as it was.

<p align="center">
  <a href="https://bandarlabs.github.io/Cobalt/">Website</a> ·
  <a href="https://bandarlabs.github.io/Cobalt/install/">Install</a> ·
  <a href="https://bandarlabs.github.io/Cobalt/#apps">Apps</a> ·
  <a href="#dynamic-wallpapers">Wallpapers</a> ·
  <a href="https://bandarlabs.github.io/Cobalt/sdk.html">SDK</a> ·
  <a href="https://www.reddit.com/r/CobaltForKobo/">Community</a>
</p>

<p align="center">
  <img src="docs/media/site/apps/launcher.png" width="31%" alt="The launcher with three updates beside App Store">
  <img src="docs/media/site/apps/launcher/books.png" width="31%" alt="Resume Pride and Prejudice from Books">
  <img src="docs/media/site/apps/settings/storage.png" width="31%" alt="Storage use by app, largest first"><br>
  <sub>Apps, Books and Storage in the Clara BW simulator. <a href="docs/cobalt-tour.mp4">Watch the tour recorded on a Clara BW with Cobalt 0.3.35.</a></sub>
</p>

> [!IMPORTANT]
> Tested on the Kobo Clara BW (N365 and the 2025 P365), Clara Colour, Clara HD,
> Clara 2E, Elipsa 2E, Libra 2, Libra Colour, Libra H2O and Nia, at the firmware
> listed in the
> [device support matrix](docs/DEVICES.md#device-support-matrix). Other Kobos
> can run it too: Cobalt lists what has not been tested and asks once before
> it starts. Kobo firmware 5.x is not supported. Cobalt is not affiliated with
> Rakuten Kobo.

## Install

The easiest way is the [browser installer](https://bandarlabs.github.io/Cobalt/install/),
in Chrome, Edge or Opera. Plug in your Kobo and follow the steps.

Or, on macOS or Linux:

```sh
curl -fsSL https://bandarlabs.github.io/Cobalt/install.sh | sh
```

On Mac, Cobalt opens and guides you through setup. On Linux, follow the
prompts in the terminal. After setup, run `kobo ui` to open the Mac app or
[manage your Kobo in a browser](#browser-companion) on Linux or Windows.

Then restart the reader, wait a minute, and open **Cobalt** from the Kobo menu.
If you already use NickelMenu, Cobalt is added to it and your other entries
are kept.

The script also turns on the reader's SSH server, with a key only this
computer holds as the way in, and saves the reader when it comes back on
Wi-Fi. Apps that take files or accounts from your computer, such as Frame,
Music Stand and Vault, then work with commands like
`kobo frame push ~/Pictures/family` and nothing else to set up. If you used
the browser installer, run the script above once with the reader plugged in
when an app first needs your computer; it keeps everything already on the
reader. `kobo setup --no-ssh` leaves SSH off.

Everything the script downloads is checked against the signed release
manifest. To verify `install.sh` itself first, follow the
[signed-bootstrap procedure](docs/INSTALL.md#signed-bootstrap).
[docs/INSTALL.md](docs/INSTALL.md) covers updates, recovery, uninstalling and
building from source.

### Updates

- **Cobalt** updates from **Settings** on the reader. Settings also switches
  between the Stable and Beta channels, keeping your apps and data.
- **Apps** update from **App Store**.
- **The `kobo` command** on your computer updates with `kobo update`, or
  `kobo update --channel beta`. This never changes the reader.

## Apps

Install and remove apps from **App Store** on the reader, or from an app's
page on the website: tap **Link a browser** in App Store to link a phone or
computer, then use **Install** on any
[app page](https://bandarlabs.github.io/Cobalt/#apps). The launcher, App
Store, Settings and Terminal come with Cobalt and cannot be removed.

Screenshots are from a Kobo Clara BW or its simulator.

<!-- store-apps:start -->
<table>
<tr>
<td width="33%" valign="top"><a href="examples/audiobook/README.md"><img width="230" src="docs/media/site/apps/audiobook.png" alt="An audiobook player with cover art and playback controls on a Kobo"></a><br><b><a href="examples/audiobook/README.md">Audiobooks</a></b><br>Play the audiobooks on your Kobo, with chapters, speed, a sleep timer and your place kept. Or make one from a topic.</td>
<td width="33%" valign="top"><a href="apps/backgammon/README.md"><img width="230" src="docs/media/site/apps/backgammon.png" alt="Backgammon on a Kobo in the middle of a game against the computer, with its last move marked on the board and described below it."></a><br><b><a href="apps/backgammon/README.md">Backgammon</a></b><br>Play complete solo or pass-and-play backgammon on one Kobo.</td>
<td width="33%" valign="top"><a href="apps/birds/README.md"><img width="230" src="docs/media/site/apps/birds.png" alt="A labelled collage of public-domain bird plates filling a Kobo screen."></a><br><b><a href="apps/birds/README.md">Birds</a></b><br>Show the birds heard by BirdNET-Go on your Mac or Linux computer. Needs your computer.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/bookclock/README.md"><img width="230" src="docs/media/site/apps/bookclock.png" alt="Book Clock on a Kobo. A line from a novel that names the minute."></a><br><b><a href="apps/bookclock/README.md">Book Clock</a></b><br>Tell the time with lines from novels that name the minute.</td>
<td width="33%" valign="top"><a href="apps/browser/README.md"><img width="230" src="docs/media/site/apps/browser.png" alt="Browse showing the Wikipedia article on Earthrise, with its photograph and navigation controls below."></a><br><b><a href="apps/browser/README.md">Browse</a></b><br>Read web pages as pages you turn.</td>
<td width="33%" valign="top"><a href="apps/calendar/README.md"><img width="230" src="docs/media/site/apps/calendar.png" alt="Calendar on a Kobo. A week on one page."></a><br><b><a href="apps/calendar/README.md">Calendar</a></b><br>Show your calendars by day, week and month from their private links, and keep a school or work timetable beside them.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/characters/README.md"><img width="230" src="docs/media/site/apps/characters.png" alt="Characters on a Kobo. The first page, with famous novels."></a><br><b><a href="apps/characters/README.md">Characters</a></b><br>Who is who in a novel, shown only as far as you have read.</td>
<td width="33%" valign="top"><a href="examples/chat/README.md"><img width="230" src="docs/media/site/apps/chat.png" alt="An answer displayed for touch-friendly reading on a Kobo"></a><br><b><a href="examples/chat/README.md">Chat</a></b><br>Ask a question, then read and navigate the answer with touch controls. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/chessbooks/README.md"><img width="230" src="docs/media/site/apps/chessbooks.png" alt="Chess Books on a Kobo. A game in a book, with its moves to tap."></a><br><b><a href="apps/chessbooks/README.md">Chess Books</a></b><br>Play through annotated games and PGN files on a full-size board.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/chessclock/README.md"><img width="230" src="docs/media/site/apps/chessclock.png" alt="Chess Clock on a Kobo. The clock while it runs."></a><br><b><a href="apps/chessclock/README.md">Chess Clock</a></b><br>A clock for two at one board: chess and Go times, increments, delays, byo-yomi, and clocks of your own.</td>
<td width="33%" valign="top"><a href="examples/gallery/README.md"><img width="230" src="docs/media/site/apps/components.png" alt="Cobalt typography and interface components on a Kobo"></a><br><b><a href="examples/gallery/README.md">Components</a></b><br>See every Cobalt UI component on the device in one reference app.</td>
<td width="33%" valign="top"><a href="apps/cratepusher/README.md"><img width="230" src="docs/media/site/apps/cratepusher.png" alt="Crate Pusher on a Kobo. A level."></a><br><b><a href="apps/cratepusher/README.md">Crate Pusher</a></b><br>314 warehouse levels to solve offline by pushing every crate onto its mark.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/crossstitch/README.md"><img width="230" src="docs/media/site/apps/crossstitch.png" alt="Cross Stitch on a Kobo. Ten squares by ten, with their symbols."></a><br><b><a href="apps/crossstitch/README.md">Cross Stitch</a></b><br>Work through a cross stitch chart and mark what is done.</td>
<td width="33%" valign="top"><a href="apps/crossword/README.md"><img width="230" src="docs/media/site/apps/crossword.png" alt="Crossword grid on a Kobo with an answer filled in, the current clue above it and every clue below it."></a><br><b><a href="apps/crossword/README.md">Crossword</a></b><br>Sixty-one offline crosswords with clue navigation and saved progress.</td>
<td width="33%" valign="top"><a href="apps/cryptograms/README.md"><img width="230" src="docs/media/site/apps/cryptograms.png" alt="Cryptograms on a Kobo. A quotation partly worked out."></a><br><b><a href="apps/cryptograms/README.md">Cryptograms</a></b><br>Work out a quotation written in a letter for letter code. 309 of them, from easier to harder, offline.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="examples/brief/README.md"><img width="230" src="docs/media/site/apps/brief.png" alt="A numbered daily news brief on a Kobo"></a><br><b><a href="examples/brief/README.md">Daily Brief</a></b><br>A daily news brief from the sites and feeds you choose, with every story kept for offline reading.</td>
<td width="33%" valign="top"><a href="apps/dailyoffice/README.md"><img width="230" src="docs/media/site/apps/dailyoffice.png" alt="Daily Office on a Kobo. The day, with its psalms and readings."></a><br><b><a href="apps/dailyoffice/README.md">Daily Office</a></b><br>Morning and evening prayer for the day, with its psalms and readings.</td>
<td width="33%" valign="top"><a href="apps/dayboard/README.md"><img width="230" src="docs/media/site/apps/dayboard.png" alt="Day Board on a Kobo. The day, the time and notes from family."></a><br><b><a href="apps/dayboard/README.md">Day Board</a></b><br>Show the day, the date and notes from family in large type.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/deck/README.md"><img width="230" src="docs/media/site/apps/deck.png" alt="Deck paired with a computer, showing twelve pads such as Play or pause, Timer, Mail and Desk lamp."></a><br><b><a href="apps/deck/README.md">Deck</a></b><br>Turn your Kobo into a remote control for your computer. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/rss-miniflux/README.md"><img width="230" src="docs/media/site/apps/rss-miniflux.png" alt="An essay from Walden open in Digest on a Kobo, under an engraving of Thoreau's house."></a><br><b><a href="apps/rss-miniflux/README.md">Digest</a></b><br>Read your Miniflux feeds anywhere. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/draft/README.md"><img width="230" src="docs/media/site/apps/draft.png" alt="A page of a draft on a Kobo, the paragraph being written in black and the ones before it in grey."></a><br><b><a href="apps/draft/README.md">Draft</a></b><br>Write on a quiet page with a Bluetooth keyboard or the keys on the panel.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/euclid/README.md"><img width="230" src="docs/media/site/apps/euclid.png" alt="Euclid on a Kobo. A step of the proof beside its figure."></a><br><b><a href="apps/euclid/README.md">Euclid</a></b><br>Work through the propositions of Euclid with the figure always in view.</td>
<td width="33%" valign="top"><a href="apps/fanshelf/README.md"><img width="230" src="docs/media/site/apps/fanshelf.png" alt="A followed work in Fanshelf with actions to read it or download new chapters."></a><br><b><a href="apps/fanshelf/README.md">Fanshelf</a></b><br>Save public AO3 works to a shelf made for offline reading.</td>
<td width="33%" valign="top"><a href="apps/featured/README.md"><img width="230" src="docs/media/site/apps/featured.png" alt="Featured Article on a Kobo. The day's article."></a><br><b><a href="apps/featured/README.md">Featured Article</a></b><br>Read Wikipedia's featured article for the day.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="examples/rss/README.md"><img width="230" src="docs/media/site/apps/feeds.png" alt="Unread articles from The Public Domain Review in the Feeds app on a Kobo"></a><br><b><a href="examples/rss/README.md">Feeds</a></b><br>Follow feeds, search saved articles and read offline with images.</td>
<td width="33%" valign="top"><a href="apps/fieldbook/README.md"><img width="230" src="docs/media/site/apps/fieldbook.png" alt="Fieldbook during an outing at Lake Merced, listing the birds logged so far with a Finish outing button."></a><br><b><a href="apps/fieldbook/README.md">Fieldbook</a></b><br>Log bird sightings anywhere and build your life list.</td>
<td width="33%" valign="top"><a href="apps/diary/README.md"><img width="230" src="docs/media/site/apps/diary.png" alt="Five-Year Diary on a Kobo. The same day in two years."></a><br><b><a href="apps/diary/README.md">Five-Year Diary</a></b><br>Write a few lines a day, beside the same day in other years.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/flashcards/README.md"><img width="230" src="docs/media/site/apps/flashcards.png" alt="A Flashcards review showing the revealed answer with Again, Hard, Good and Easy rating buttons."></a><br><b><a href="apps/flashcards/README.md">Flashcards</a></b><br>Review flashcards anywhere, even without Wi-Fi.</td>
<td width="33%" valign="top"><a href="apps/frame/README.md"><img width="230" src="docs/media/site/apps/frame.png" alt="Ansel Adams's The Tetons and the Snake River filling the Frame screen on a Kobo Clara BW."></a><br><b><a href="apps/frame/README.md">Frame</a></b><br>Show photos from your computer as a slideshow, with the screen on or waking on a schedule. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/go/README.md"><img width="230" src="docs/media/site/apps/go.png" alt="Go on a Kobo. An old game, near its end."></a><br><b><a href="apps/go/README.md">Go</a></b><br>Play Go on 9, 13 or 19 lines, against the computer or another person. With a course in the rules, 1,222 problems and 26 old games to go through.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/grimoire/README.md"><img width="230" src="docs/media/site/apps/grimoire.png" alt="Grimoire initiative order showing the active combatant and round counter on a Kobo."></a><br><b><a href="apps/grimoire/README.md">Grimoire</a></b><br>Browse offline SRD references and manage tabletop combat.</td>
<td width="33%" valign="top"><a href="examples/gutenbird/README.md"><img width="230" src="docs/media/site/apps/gutenbird.png" alt="Popular Project Gutenberg books with their covers in Gutenbird on a Kobo"></a><br><b><a href="examples/gutenbird/README.md">Gutenbird</a></b><br>Download free books from Project Gutenberg and other libraries, and read them offline.</td>
<td width="33%" valign="top"><a href="apps/habits/README.md"><img width="230" src="docs/media/site/apps/habits.png" alt="Habits today screen on a Kobo Clara BW, with Read 20 pages checked off and two more habits due."></a><br><b><a href="apps/habits/README.md">Habits</a></b><br>Track daily and weekday habits with local streaks.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="examples/hn/README.md"><img width="230" src="docs/media/site/apps/hackernews.png" alt="A ranked list of Show HN stories on a Kobo"></a><br><b><a href="examples/hn/README.md">Hacker News</a></b><br>Read Top, New, Ask, and Show stories with complete comment threads.</td>
<td width="33%" valign="top"><a href="apps/homepanel/README.md"><img width="230" src="docs/media/site/apps/homepanel.png" alt="Home Panel tile grid on a Kobo showing eight Home Assistant tiles with the last refresh time."></a><br><b><a href="apps/homepanel/README.md">Home Panel</a></b><br>Control saved Home Assistant tiles from a low-power panel. Needs an account. Home Assistant must be on HTTPS.</td>
<td width="33%" valign="top"><a href="apps/inkling/README.md"><img width="230" src="docs/media/site/apps/inkling.png" alt="A solved Inkling puzzle in three guesses, with right-spot letters in black squares."></a><br><b><a href="apps/inkling/README.md">Inkling</a></b><br>Solve a fresh five-letter puzzle each day.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/instalments/README.md"><img width="230" src="docs/media/site/apps/instalments.png" alt="Instalments on a Kobo. The first page, with the novel of the week."></a><br><b><a href="apps/instalments/README.md">Instalments</a></b><br>Read a novel in dated parts of ten, twenty or thirty minutes. Hundreds are chosen for you, nearly 17,000 more can be found, and you can send your own.</td>
<td width="33%" valign="top"><a href="apps/japanesereader/README.md"><img width="230" src="docs/media/site/apps/japanesereader.png" alt="Japanese Reader on a Kobo. A story with its readings."></a><br><b><a href="apps/japanesereader/README.md">Japanese Reader</a></b><br>Read ten Japanese stories, look up their words, and learn the thousand commonest kanji.</td>
<td width="33%" valign="top"><a href="apps/kitchencard/README.md"><img width="230" src="docs/media/site/apps/kitchencard.png" alt="Kitchen Card showing a large cooking instruction with Steps and Ingredients tabs."></a><br><b><a href="apps/kitchencard/README.md">Kitchen Card</a></b><br>Keep Mealie recipes handy in a counter-friendly cooking view. Needs an account.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/knownwords/README.md"><img width="230" src="docs/media/site/apps/knownwords.png" alt="Known Words on a Kobo. A page, with dots under the new words."></a><br><b><a href="apps/knownwords/README.md">Known Words</a></b><br>Read in another language and mark the words you know.</td>
<td width="33%" valign="top"><a href="apps/calibre-web/README.md"><img width="230" src="docs/media/site/apps/calibre-web.png" alt="Six books from a home library in Library on a Kobo, each shown by its cover."></a><br><b><a href="apps/calibre-web/README.md">Library</a></b><br>Browse and read books from your calibre-web library. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/lichess/README.md"><img width="230" src="docs/media/site/apps/lichess.png" alt="Lichess on Kobo with Play the computer first, then Play online, Your games, Puzzles and How to play."></a><br><b><a href="apps/lichess/README.md">Lichess</a></b><br>Play Lichess games, challenge players, solve puzzles, or play offline.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/linkwarden/README.md"><img width="230" src="docs/media/site/apps/linkwarden/inbox.png" alt="Linkwarden inbox on a Kobo listing saved articles with their site, collection and tags."></a><br><b><a href="apps/linkwarden/README.md">Linkwarden</a></b><br>Read and search the links you saved in Linkwarden. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/logicpack/README.md"><img width="230" src="docs/media/site/apps/logicpack.png" alt="A solved Hashi puzzle in Logic Pack, with sixteen islands joined by single and double bridges."></a><br><b><a href="apps/logicpack/README.md">Logic Pack</a></b><br>Play four familiar logic games offline.</td>
<td width="33%" valign="top"><a href="examples/magnet/README.md"><img width="230" src="docs/media/site/apps/magnet.png" alt="The Kobo hall sensor responding to a magnet"></a><br><b><a href="examples/magnet/README.md">Magnet</a></b><br>Find the hall sensor behind the bezel and watch it respond to a magnet.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/mahjong/README.md"><img width="230" src="docs/media/site/apps/mahjong.png" alt="Mahjong Solitaire on a Kobo. A layout under way."></a><br><b><a href="apps/mahjong/README.md">Mahjong Solitaire</a></b><br>Clear six layouts of mahjong tiles by matching free pairs, in numbered deals that can all be won.</td>
<td width="33%" valign="top"><a href="apps/mirror/README.md"><img width="230" src="docs/media/site/apps/mirror.png" alt="A NASA Science story from a web page on the computer, set as a page on a Kobo."></a><br><b><a href="apps/mirror/README.md">Mirror</a></b><br>Read what is open on your computer, set for the page. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/morningpaper/README.md"><img width="230" src="docs/media/site/apps/morningpaper.png" alt="Morning Paper on a Kobo. The front page."></a><br><b><a href="apps/morningpaper/README.md">Morning Paper</a></b><br>Turn the feeds you choose into one issue a day, with a last page.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/morse/README.md"><img width="230" src="docs/media/site/apps/morse.png" alt="A letter filling the Kobo screen while the front light sends Morse code"></a><br><b><a href="apps/morse/README.md">Morse</a></b><br>Type a message and send it in Morse code with the front light.</td>
<td width="33%" valign="top"><a href="apps/musicstand/README.md"><img width="230" src="docs/media/site/apps/musicstand.png" alt="Music Stand showing the opening of the Prelude from Bach's Cello Suite No. 1 at reading size."></a><br><b><a href="apps/musicstand/README.md">Music Stand</a></b><br>Read music scores and chord sheets with setlists and half-page turns. Your music comes from your computer.</td>
<td width="33%" valign="top"><a href="apps/needles/README.md"><img width="230" src="docs/media/site/apps/needles.png" alt="Needles showing the row count in large figures, with the pattern and section above it and +1 row and Undo below."></a><br><b><a href="apps/needles/README.md">Needles</a></b><br>Count rows, read knitting patterns offline, and browse your Ravelry collections.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/nonograms/README.md"><img width="230" src="docs/media/site/apps/nonograms.png" alt="A Nonograms puzzle with the selected square and its row and column clues highlighted."></a><br><b><a href="apps/nonograms/README.md">Nonograms</a></b><br>Solve 78 picture and pattern puzzles, or make your own from photos.</td>
<td width="33%" valign="top"><a href="apps/oldnews/README.md"><img width="230" src="docs/media/site/apps/oldnews.png" alt="Old Newspapers on a Kobo. A page from this date long ago."></a><br><b><a href="apps/oldnews/README.md">Old Newspapers</a></b><br>Read an American newspaper page from this date long ago.</td>
<td width="33%" valign="top"><a href="apps/openpapers/README.md"><img width="230" src="docs/media/site/apps/openpapers.png" alt="Open Papers on a Kobo. The first page of a paper."></a><br><b><a href="apps/openpapers/README.md">Open Papers</a></b><br>Search open-access papers in medicine and biology, and read them as pages with their figures, tables and references.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/panels/README.md"><img width="230" src="docs/media/site/apps/panels.png" alt="The Panels shelf on a Kobo with five Winsor McCay comics shown by cover, two of them partly read."></a><br><b><a href="apps/panels/README.md">Panels</a></b><br>Read comics added from your computer or Komga library.</td>
<td width="33%" valign="top"><a href="apps/paperterm/README.md"><img width="230" src="docs/media/site/apps/paperterm.png" alt="Paperterm showing a laptop terminal session in portrait, with the keyboard open."></a><br><b><a href="apps/paperterm/README.md">Paperterm</a></b><br>Pair with a computer to mirror a terminal session on e-ink. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/parlor/README.md"><img width="230" src="docs/media/site/apps/parlor.png" alt="Reversi against the computer on a Kobo, on a ruled board with the computer's last disc marked and the legal moves shown as grey dots."></a><br><b><a href="apps/parlor/README.md">Parlor</a></b><br>Play Reversi, Draughts, Nine Men's Morris and Kalah on one Kobo.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/parser/README.md"><img width="230" src="docs/media/site/apps/parser.png" alt="Parser opening Lamplight, with every word of the story tappable, a run of verbs such as Look and Take, and a row of compass directions."></a><br><b><a href="apps/parser/README.md">Parser</a></b><br>Play an original interactive story without Wi-Fi.</td>
<td width="33%" valign="top"><a href="apps/pictureschedule/README.md"><img width="230" src="docs/media/site/apps/pictureschedule.png" alt="Picture Schedule on a Kobo. What is now and what is next."></a><br><b><a href="apps/pictureschedule/README.md">Picture Schedule</a></b><br>Show what is now and what is next in pictures, one step at a time.</td>
<td width="33%" valign="top"><a href="apps/plays/README.md"><img width="230" src="docs/media/site/apps/plays.png" alt="Plays on a Kobo. The first page."></a><br><b><a href="apps/plays/README.md">Plays</a></b><br>346 plays to read by part and learn lines from, with scenes for two and long speeches to work on.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/post/README.md"><img width="230" src="docs/media/site/apps/post.png" alt="Post inbox listing Hermes letters newest first, with Newer and Older paging."></a><br><b><a href="apps/post/README.md">Post</a></b><br>Read and reply to letters from Hermes. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/arxiv/README.md"><img width="230" src="docs/media/site/apps/arxiv.png" alt="Fields in Preprints with subject counts and a button to search arXiv"></a><br><b><a href="apps/arxiv/README.md">Preprints</a></b><br>Browse every arXiv category, keep preprints with their figures, and read them offline on your Kobo.</td>
<td width="33%" valign="top"><a href="apps/pubquiz/README.md"><img width="230" src="docs/media/site/apps/pubquiz.png" alt="Pub Quiz pass-around question on Ada's turn, with four numbered answer choices."></a><br><b><a href="apps/pubquiz/README.md">Pub Quiz</a></b><br>Play offline solo or pass-around trivia rounds.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/readlater/README.md"><img width="230" src="docs/media/site/apps/readlater.png" alt="Read Later's unread queue of synced Wallabag articles with reading times."></a><br><b><a href="apps/readlater/README.md">Read Later</a></b><br>Read your Wallabag articles anywhere. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/readeck/README.md"><img width="230" src="docs/media/site/apps/readeck/inbox.png" alt="Readeck inbox on a Kobo listing seven public-domain essays with their reading times."></a><br><b><a href="apps/readeck/README.md">Readeck</a></b><br>Read and search your saved Readeck articles. Needs an account.</td>
<td width="33%" valign="top"><a href="apps/readinglog/README.md"><img width="230" src="docs/media/site/apps/readinglog.png" alt="Reading Log on a Kobo. A year of books."></a><br><b><a href="apps/readinglog/README.md">Reading Log</a></b><br>Keep the paper books you have read, are reading and want to read.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/recipebox/README.md"><img width="230" src="docs/media/site/apps/recipebox.png" alt="Recipe Box on a Kobo. A step while cooking."></a><br><b><a href="apps/recipebox/README.md">Recipe Box</a></b><br>Keep recipes from Paprika, Cooklang and web pages, and cook a step at a time.</td>
<td width="33%" valign="top"><a href="apps/reference/README.md"><img width="230" src="docs/media/site/apps/reference.png" alt="Reference on a Kobo. An article."></a><br><b><a href="apps/reference/README.md">Reference</a></b><br>Read offline Wikipedia, Wikivoyage and other libraries, and the manuals of the tools you use. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/rfcs/README.md"><img width="230" src="docs/media/site/apps/rfcs.png" alt="RFCs on a Kobo. An RFC as a book."></a><br><b><a href="apps/rfcs/README.md">RFCs</a></b><br>Read internet standards as books, with diagrams and tables kept in shape and references that open the RFC they name.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/honeycomb/README.md"><img width="230" src="docs/media/site/apps/honeycomb.png" alt="Seven Letters on a Kobo. Words made from seven letters."></a><br><b><a href="apps/honeycomb/README.md">Seven Letters</a></b><br>Make words from seven letters in two ways: always with the middle letter, or with each letter once. 490 puzzles, offline and with no timer.</td>
<td width="33%" valign="top"><a href="apps/shortstories/README.md"><img width="230" src="docs/media/site/apps/shortstories.png" alt="Short Stories on a Kobo. The first page, with a story for the day."></a><br><b><a href="apps/shortstories/README.md">Short Stories</a></b><br>1,371 classic short stories by 127 writers, found by the minutes you have, by kind or by author, with a new one on the front page every day.</td>
<td width="33%" valign="top"><a href="examples/sidekick/README.md"><img width="230" src="docs/media/site/apps/sidekick.png" alt="Sidekick showing several coding-agent sessions and their pending approvals."></a><br><b><a href="examples/sidekick/README.md">Sidekick</a></b><br>Answer coding-agent permission prompts from your Kobo. Needs your computer.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/slidingblocks/README.md"><img width="230" src="docs/media/site/apps/slidingblocks.png" alt="Sliding Blocks on a Kobo. A puzzle."></a><br><b><a href="apps/slidingblocks/README.md">Sliding Blocks</a></b><br>300 puzzles in a wooden box: slide the blocks apart until the black one can leave.</td>
<td width="33%" valign="top"><a href="apps/solitaire/README.md"><img width="230" src="docs/media/site/apps/solitaire.png" alt="Solitaire on a Kobo. Klondike."></a><br><b><a href="apps/solitaire/README.md">Solitaire</a></b><br>Play Klondike, FreeCell and Spider with full court cards, numbered deals and undo back to the first move.</td>
<td width="33%" valign="top"><a href="apps/zotero-reader/README.md"><img width="230" src="docs/media/site/apps/zotero-reader.png" alt="The opening of a PLOS Biology paper, How Many Species Are There on Earth and in the Ocean?, read from a Zotero library on a Kobo"></a><br><b><a href="apps/zotero-reader/README.md">Stacks</a></b><br>Browse Zotero collections, read metadata and indexed paper text, and keep papers available offline. Needs an account.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/starbattle/README.md"><img width="230" src="docs/media/site/apps/starbattle.png" alt="Star Battle on a Kobo. A puzzle under way."></a><br><b><a href="apps/starbattle/README.md">Star Battle</a></b><br>160 Star Battle puzzles: stars in every row, column and region, and no two touching.</td>
<td width="33%" valign="top"><a href="apps/starchart/README.md"><img width="230" src="docs/media/site/apps/starchart.png" alt="Star Chart on a Kobo. The sky, turned to face east."></a><br><b><a href="apps/starchart/README.md">Star Chart</a></b><br>See the stars, planets and Moon over any town at any date and hour.</td>
<td width="33%" valign="top"><a href="apps/stash/README.md"><img width="230" src="docs/media/site/apps/stash.png" alt="Stash on a Kobo listing four unread Web Clipper articles by published date, with sort and filter buttons in the bar."></a><br><b><a href="apps/stash/README.md">Stash</a></b><br>Read and tag Web Clipper articles. Sync changes from your computer.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/sudoku/README.md"><img width="230" src="docs/media/site/apps/sudoku.png" alt="An original Sudoku puzzle with pencil notes, an answer entered in grey and the selected square's row, column and box shaded"></a><br><b><a href="apps/sudoku/README.md">Sudoku</a></b><br>Play 600 original Sudoku puzzles and 120 Killer Sudoku puzzles, with pencil notes, undo and saved games.</td>
<td width="33%" valign="top"><a href="apps/syncthing/README.md"><img width="230" src="docs/media/site/apps/syncthing.png" alt="Sync folders: notes for Vault, photos for Frame and books come from the computer, and out goes back to it."></a><br><b><a href="apps/syncthing/README.md">Sync</a></b><br>Sync folders between your computer and your Kobo with Syncthing. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/tailscale/README.md"><img width="230" src="docs/media/site/apps/tailscale.png" alt="Tailscale connected on a Kobo, with the reader's tailnet name and address"></a><br><b><a href="apps/tailscale/README.md">Tailscale</a></b><br>Put your Kobo on your tailnet, so your computer reaches it from any network.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="examples/tictactoe/README.md"><img width="230" src="docs/media/site/apps/tictactoe.png" alt="A completed game of tic-tac-toe on a Kobo"></a><br><b><a href="examples/tictactoe/README.md">Tic-tac-toe</a></b><br>Play tic-tac-toe together on one Kobo.</td>
<td width="33%" valign="top"><a href="examples/todo/README.md"><img width="230" src="docs/media/site/apps/todo.png" alt="A to-do list with four open items and one done on a Kobo."></a><br><b><a href="examples/todo/README.md">Todo</a></b><br>Keep a simple to-do list that stays on your Kobo.</td>
<td width="33%" valign="top"><a href="apps/parallel/README.md"><img width="230" src="docs/media/site/apps/parallel.png" alt="Two Languages on a Kobo. Two languages, one under the other."></a><br><b><a href="apps/parallel/README.md">Two Languages</a></b><br>Read a book in two languages, paragraph beside paragraph.</td>
</tr>
<tr>
<td width="33%" valign="top"><a href="apps/vault/README.md"><img width="230" src="docs/media/site/apps/vault.png" alt="Vault home on a Kobo with eight notes and Browse, Tags, Recent and Search rows."></a><br><b><a href="apps/vault/README.md">Vault</a></b><br>Browse your notes by folder, tag, link, and backlink. Needs your computer.</td>
<td width="33%" valign="top"><a href="apps/verses/README.md"><img width="230" src="docs/media/site/apps/verses.png" alt="William Blake's The Tiger in Verses, set in a spacious Kobo reading layout."></a><br><b><a href="apps/verses/README.md">Verses</a></b><br>Read a public-domain poem each day.</td>
<td width="33%" valign="top"><a href="apps/wordsearch/README.md"><img width="230" src="docs/media/site/apps/wordsearch.png" alt="Word Search on a Kobo. A grid under way."></a><br><b><a href="apps/wordsearch/README.md">Word Search</a></b><br>Find the listed words in a grid of letters. 96 puzzles on real subjects, offline.</td>
</tr>
</table>
<!-- store-apps:end -->

Want an app that is not here? Add it to the
[app request thread](https://github.com/BandarLabs/Cobalt/issues/41).

## Desktop app

Use the native Mac app to install Cobalt over USB, then manage your Kobo
over Wi-Fi. Open **Reader** to check the battery, change the sleep wallpaper,
choose stable or beta updates, or make a backup.

Run the installer in Terminal to add Cobalt to Applications and install
the `kobo` command.

```sh
curl -fsSL https://bandarlabs.github.io/Cobalt/install.sh | sh
```

<p align="center">
  <img src="docs/media/desktop/mac-reader.webp" width="860" alt="Clara BW connected over Wi-Fi, with an 82% battery and shortcuts to reader settings">
</p>

In **Apps**, browse the catalog and install updates. In **Send to Kobo**,
drop in a book or paste an article link. If your Kobo is asleep, Cobalt
holds the transfer until it reconnects.

<p align="center">
  <img src="docs/media/desktop/mac-send.webp" width="860" alt="Send to Kobo with a file drop area, an article link field and three items waiting for the reader">
</p>

The sidebar shows tools for the apps on your Kobo. Send sheet music to
**Music Stand**, answer permission requests with **Sidekick**, or set up
**Deck** to control your Mac from the reader.

<p align="center">
  <img src="docs/media/desktop/mac-deck.webp" width="860" alt="Deck in dark mode with Play, Pause and Next assigned to the first three pads"><br>
  <sub>Cobalt for Mac in light and dark mode, using sample data.</sub>
</p>

Open Cobalt from Applications or run `kobo ui` on a Mac.

### Browser companion

On Linux and Windows, run `kobo ui` to open Cobalt in your browser.
On a Mac, use `kobo ui --browser`. The page and service come with the
CLI. Use **Reader** to check your Kobo, **Apps** to manage apps over
Wi-Fi, and **Settings** to change the wallpaper or make a backup.
In [**Reader tools**](docs/companion-cli.md#deck-flashcards-and-app-accounts),
choose **Deck** to add a preset page or change a pad icon. Choose **Flashcards**
to import Anki decks, then select which decks to review together on your Kobo. Cobalt needs no account. Use **App accounts**
for apps that need a sign-in.

Close the terminal and the browser when you’re done. Cobalt keeps
delivering queued files in the background. Open **Service** to start
Cobalt at login or quit it. See the [companion guide](docs/companion-cli.md#browser-service)
for the commands and [Windows support](docs/WINDOWS.md#the-windows-build-is-not-signed)
for first installation and signing limits.

## Dynamic wallpapers

A sleeping Kobo can show the weather by the door, the next meeting on your
desk or the phases of the moon. In **Settings → Battery & sleep**, turn on
**Stay in Cobalt when asleep**, then choose **Sleep wallpaper → Dynamic**. Choose
**Static** for a picture that stays put until you wake the reader.

Each panel shows a desk mockup on the left, a greyscale preview in the
centre and a colour preview on the right. The previews use sample data.
[See Clara BW captures, setup and refresh times](docs/desk-wallpapers.md).

**Weather window** pairs a photograph of the sky or landscape with your
city’s forecast, the day’s high and low, and when to expect rain.

![Weather window with mountain and cloud photographs above the Bengaluru forecast](docs/media/wallpapers/weather.webp)

<details>
<summary><strong>Moon calendars, daylight and the night sky</strong></summary>

**Moons, paper** circles today on a light calendar. The ring moves at
local midnight and the calendar turns the page at the end of the month.

![Moons on paper with January on the stand and December in both previews](docs/media/wallpapers/moons-paper.webp)

**Moons, night** shows the same calendar against a dark sky.

![The January and December moon phases on a dark background](docs/media/wallpapers/moons-night.webp)

**Daylight** traces the sun’s path above a mountain landscape, with
local sunrise, sunset and hours of daylight.

![The sun above a forested ridge with sunset at 17:56](docs/media/wallpapers/daylight.webp)

**Tonight’s sky** maps the stars and planets above your city at 9 pm.

![A circular star chart for Bengaluru with north at the top](docs/media/wallpapers/sky.webp)

**Year in dots** marks each passing day, one dot at a time.

![Twelve monthly grids showing how much of the year has passed](docs/media/wallpapers/year.webp)

</details>

<details>
<summary><strong>Art, plants and postcards</strong></summary>

**The daily print** brings a different work from The Met to the screen each day: mostly old engravings, etchings and woodcuts, with a painting every fourth day.

![Van Gogh’s flowering orchard on the stand and Hokusai’s Great Wave in both previews](docs/media/wallpapers/museum.webp)

**Botanical almanac** pairs a plant study with its botanical name and flowering season.

![Roses and orchard blossom with botanical captions](docs/media/wallpapers/botanical.webp)

**Postcards** sends you somewhere new each day, with a landscape and a dated postmark.

![Painted landscapes of Provence and Toledo with circular date stamps](docs/media/wallpapers/postcards.webp)

</details>

<details>
<summary><strong>Earth, space and NASA News</strong></summary>

**Earth from space** shows the latest available view from NASA’s EPIC
camera, dated when the photograph was taken.

![The sunlit face of Earth photographed by DSCOVR](docs/media/wallpapers/earth.webp)

**Space archive** features NASA’s Image of the Day, with a collection
of photographs to draw from offline.

![The curve of Earth from Apollo 7 and the launch of Apollo 11](docs/media/wallpapers/space.webp)

**Astronomy** pairs a photograph from NASA’s collection with a short caption.

![The Orion Nebula and the Small Magellanic Cloud](docs/media/wallpapers/astronomy.webp)

**NASA News** puts three headlines below a lead photograph.

![A sample NASA News edition with an image of the Orion Nebula](docs/media/wallpapers/paper.webp)

</details>

<details>
<summary><strong>The Cobalt Times and On this day</strong></summary>

**The Cobalt Times** is a newspaper’s front page: one lead story, up to four
more and a picture. Without Wi-Fi it prints an almanac of the moon, the sun
and the month. Choose one of ten English editions and up to three sections.
[Set up an edition](docs/desk-wallpapers.md#choose-a-newspaper).

![The Cobalt Times on the stand with its moon, calendar and sunrise page, beside a sample front page in grey and in colour](docs/media/wallpapers/newspaper.webp)

**On this day** tells a short story from history for today’s date.

![A portrait of Jane Austen above a note about her birth on 16 December 1775](docs/media/wallpapers/history.webp)

</details>

<details>
<summary><strong>Your day, photos and books</strong></summary>

Anyone who can see the sleeping reader can see these three wallpapers.

**The day ahead** shows up to three appointments, a strip of the week
and the forecast when available.

![A painted header and three appointments for Wednesday, 16 December](docs/media/wallpapers/agenda.webp)

**Family frame** rotates through the photos you send to Frame.

![Ansel Adams’s photograph of the Tetons and the Snake River in a white mount](docs/media/wallpapers/family.webp)

**Reading life** shows your book, progress, reading streak and a line
you’ve chosen.

![Pride and Prejudice at 37 percent with an eight-day reading streak](docs/media/wallpapers/reading.webp)

</details>

<details>
<summary><strong>Through the day and Random</strong></summary>

The stand shows the picker preview. The two larger screens show examples
from different points in the rotation.

**Through the day** follows a schedule from moon phases to morning weather,
daytime art, sunset and the evening sky.

![Through the day with morning weather and an evening star chart](docs/media/wallpapers/schedule.webp)

**Random** shuffles offline designs every two hours on desk power or
every four hours on battery or in Battery saver. It skips your photos, calendar and books.

![Random with a dark moon calendar and a botanical print of irises](docs/media/wallpapers/random.webp)

</details>

## Features

- Signed app installs, updates and removal over Wi-Fi.
- App pages on the website that install to a linked Kobo by QR code or pairing
  code.
- Every app runs in its own unprivileged process, and must declare the
  services it uses, such as network, storage, audio or the front light.
- Cobalt updates are separate from app updates.
- A declarative e-ink interface toolkit, with full and partial refreshes
  planned for each supported screen.
- A browser simulator for building and testing apps without a device.
- Static ARMv7 binaries, with nothing to install on the reader beyond Cobalt.
- Interrupted installs and updates leave the working version in place.
- Folder sync with your computer through Syncthing.

## How it compares

Menu add-ons put actions in the Kobo's menu, and alternative readers replace
the book reader. Cobalt is a platform for building and installing many kinds
of apps. It handles the screen, touch input, e-ink refreshes, app lifecycle,
device access, isolation and signed installs, so app authors do not have to.
The [FAQ](https://bandarlabs.github.io/Cobalt/faq.html) has more.

## Build an app

```sh
git clone https://github.com/BandarLabs/Cobalt && cd Cobalt
cargo install --path crates/kobo-cli
kobo new my-app
cd my-app
kobo dev
```

`kobo dev` runs the app in the Clara BW simulator in your browser. Set
`KOBO_SIM_PROFILE=libra-2-388` or `KOBO_SIM_PROFILE=elipsa-2e-389` to try the
larger screens, or `KOBO_SIM_PROFILE=clara-colour-393` to see the app as a
colour reader draws it.

| Area | What the SDK provides |
|---|---|
| App model | Plain Rust programs with declarative screens, named actions, lifecycle callbacks and Back navigation |
| E-ink UI | Measured text, rows, tiles, pictures, dialogs, keyboards, terminal views, pagination and refresh planning |
| Network and credentials | HTTPS requests, ranged downloads, size limits, and named secrets that the app never sees |
| State and background work | Per-app storage, cancellable tasks, background and foreground events, and scheduled wake |
| Device and media | Battery, cover sensor, front light, Wi-Fi, Bluetooth and audio, each behind a declared capability |
| Tooling | Scaffolding, simulators, layout checks, failure scenarios, packaging and device deployment |

Apps ask the runtime for services instead of opening devices themselves. A
request can be refused because it was not declared, the battery is too low or
the device does not support it, and the app receives the refusal as a value it
can handle.

Start with the [SDK reference](https://bandarlabs.github.io/Cobalt/sdk.html).
The full guide is [SDK.md](SDK.md), and
[docs/companion-cli.md](docs/companion-cli.md) covers the `kobo` command.

## Contributing

Contributions are welcome: apps, fixes, documentation and device testing. See
[CONTRIBUTING.md](CONTRIBUTING.md). Pull requests go to the `beta` branch.

To add an app:

1. Add it as a workspace package under `apps/<app-id>/`, with its Store
   metadata in `apps/<app-id>/cobalt-app.json`.
2. Add unit tests and layout checks for each supported screen.
3. Run it in the simulators, then on a supported Kobo, and attach a photo,
   GIF or video to the pull request.
4. Include a screenshot for the app's README and website page.

Once merged, the app is signed and published to the Beta catalog. It reaches
Stable when that commit is promoted. See
[docs/CONTRIBUTING_APPS.md](docs/CONTRIBUTING_APPS.md) and
[docs/RELEASE-TRAIN.md](docs/RELEASE-TRAIN.md).

**Own a Kobo that is not tested yet?** You can help without writing code.
[Open or join a device thread](https://github.com/BandarLabs/Cobalt/issues)
with your model, firmware and whether you can run attended tests. See
[device testing](CONTRIBUTING.md#device-testing).

## Browser engine

Develop the browser on `beta`. [Kobo Browse](apps/browser/README.md),
[Smalt for macOS](desktop/browse-macos/README.md),
[Smalt for Linux](desktop/browse-linux/README.md) and
[embedded Rust hosts](crates/kobo-page/README.md) use the same local engine
crates. Send shared fixes in one pull request to `beta`.
[Check engine dependencies and run benchmarks](tools/browser-benchmark/README.md#verify-the-shared-engine-in-browse-and-smalt).

## Repository layout

| Path | Purpose |
|---|---|
| `apps/` | Store apps and the app registry |
| `examples/` | Built-in apps and SDK examples |
| `crates/kobo-sdk` | The application SDK |
| `crates/kobod` | The runtime on the reader |
| `crates/kobo-ui` | Layout and e-ink rendering |
| [`crates/kobo-page`](crates/kobo-page/README.md) | Embed the Browse and Smalt engine and render HTML to a buffer |
| `crates/kobo-sim` | The simulator |
| `crates/kobo-app-store` | Signed package and catalog formats |
| `crates/kobo-cli` | The `kobo` command: setup, build, simulation, packaging and release |
| `docs/` | Guides, indexed in [docs/README.md](docs/README.md) |

## Development

```sh
cargo test --workspace --all-features
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all --check
cargo run -p kobo-cli -- run --sim --app sudoku
```

See [docs/DEVELOPING.md](docs/DEVELOPING.md),
[docs/DEVICES.md](docs/DEVICES.md) and the [roadmap](ROADMAP.md).

## Safety

Cobalt does not replace the Kobo's boot chain, and a restart always returns to
the stock reader. Installing it adds files to the reader's user storage. It is
provided without warranty. Report security issues as described in
[SECURITY.md](SECURITY.md).

## License

GNU Affero General Public License v3.0. See [LICENSE](LICENSE) and
[THIRD-PARTY.md](THIRD-PARTY.md).

An application links `kobo-sdk`, which is AGPL-3.0-only with no linking
exception, so an application built with it is AGPL-3.0 as well. The SDK crates
are not published to crates.io: Store applications live in this repository and
are built from a checkout of it.

Bluetooth, Wi-Fi and Kobo are trademarks of their owners. See
[TRADEMARKS.md](TRADEMARKS.md).
