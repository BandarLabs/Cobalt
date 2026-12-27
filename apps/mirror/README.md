# Mirror

Read what is open on your computer, on your Kobo.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/mirror.png" alt="A NASA Science story from a web page, with its headline, picture and first lines set as a page"><br>A web page from the computer, set as a page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/desktop.png" alt="A picture of the computer's desktop with two browser windows, and a list of the two pages under it"><br>The desktop, with two pages to choose from</td>
</tr>
</table>

## Features

- An article, a document or a PDF becomes pages in the reader's own type,
  with its pictures, headings, lists, tables and formulas.
- Change tabs on the computer and the page changes. Go back to a tab and the
  page opens where you left it.
- With several things on the screen the reader shows the desktop. Tap one, or
  click in it on the computer, to open it.
- Tap a link to open it on the computer and read it here. **Back** returns to the
  page it was in.
- **Save** in the page menu puts a copy in My Books, to read away from the
  computer.
- **Keep this page** in the bar keeps a page while you do something else on
  the computer.
- Type size, search, the dictionary and the front light work as they do in
  Books. Pages come and go with the screen, so they cannot be bookmarked or
  highlighted. A saved one can, in Books.
- A page that has no words in it, such as a photo or a map, is shown as a
  picture.

Mirror works with a Mac, Linux and Windows. What each can do is in
[docs/mirror.md](../../docs/mirror.md).

## Setup

1. Set up the reader once over USB, if you have not already:

   ```sh
   kobo setup
   ```

2. Pair the reader with this computer:

   ```sh
   kobo sidekick init
   ```

   This is the pairing [Sidekick](../../examples/sidekick/) and
   [Deck](../deck/) use. If it cannot reach the reader, open Mirror, tap
   **Enter the address** and type the address and code it prints.

3. Turn Mirror on and open it on the reader:

   ```sh
   kobo mirror on
   ```

   On a Mac it is the same switch as the one on Mirror's page in Cobalt for
   Mac. macOS asks for Accessibility, to read the words in a window, and for
   Screen Recording, for the picture of the desktop. On Linux it may ask you
   to close your browser and open it again, once.

To show one page or file without following the screen:

```sh
kobo mirror show https://en.wikipedia.org/wiki/Common_kingfisher
kobo mirror show notes.md
```

## What is read

Mirror asks for pages while it is on the reader's screen. The computer must
be unlocked. When the last reader leaves Mirror or sleeps, the computer stops
reading the screen about 40 seconds after the last request.

Pages go from the computer to the reader over your
network or Tailscale, encrypted. Password managers, system settings and private
browser windows are always left out, and `kobo mirror never APP` leaves out another
app.

On a Mac, scanned pages, formulas and tables in PDFs are read by a model that
is downloaded separately. On Linux they are shown as pictures, and on Windows
they are left out. [docs/mirror.md](../../docs/mirror.md) has the details, and
the commands for programs.

## Limits

- Video and pages that change all the time stay a picture.
- A site that draws its words instead of writing them, as some online books
  do, is read by looking at it. That takes about a second longer.
- Of word processors, TextEdit, WordPad and LibreOffice Writer have been tried.
  Microsoft Word has not.
- On Windows, a PDF is read when it is open in a browser. In a program of its
  own it is shown as a picture of the desktop.

The picture in the screenshot is from
[NASA Science](https://science.nasa.gov/missions/hubble/hubble-learns-galactic-history-from-stars/),
credit NASA and ESA/Hubble.
