# Mirror

Mirror shows on a Kobo what is open on a computer. An article, a document or a
PDF becomes pages in the reader's own type. When there are several things on
the screen the reader shows the desktop, and tapping one of them, or clicking
in it on the computer, opens it.

## Following the screen

```sh
kobo sidekick init
kobo mirror on
```

`kobo sidekick init` pairs the reader once. `kobo mirror on` stays on, and
starts again whenever you log in. Mirror asks for pages while it is on the
reader's screen. Switching apps, closing Mirror or putting the reader to sleep
stops those requests. The computer stops reading the screen 40 seconds after
the last request if no other reader is following it.

Pages go from the computer to the reader over your own network
or Tailscale, encrypted, and are not written to disk by the helper that hands
them over.

Password managers, system settings and private browser windows are never read
and are not in the picture of the desktop. `kobo mirror never APP` leaves out
another app.

A window that is dark on the computer is drawn light in the picture of the
desktop. The photographs in it are left as they are.

### On a Mac

`kobo mirror on` is the same switch as the one on Mirror's page in Cobalt for
Mac. macOS asks for two permissions the first time:

| Permission | Used for |
| --- | --- |
| Accessibility | Reading the words in the window in front |
| Screen Recording | The picture of the desktop |

### On Linux

Mirror reads windows through the desktop's accessibility support, and turns it
on if it is off. Chrome and other browsers made from it look for that only
when they start, so `kobo mirror on` names the ones to close and open again.
`kobo mirror off` turns it back off if Mirror turned it on.

PDFs are read with pdftohtml and pdftoppm. On Debian and Ubuntu they are in
the poppler-utils package.

On X11 the reader shows a picture of the desktop, and a click in a window
chooses it. Wayland gives neither to programs, so there the reader shows a list
of the windows that can be read, and follows the one in use.

A systemd user unit, `cobalt-mirror.service`, keeps it running. Without
systemd, keep `kobo mirror watch` running.

### On Windows

Mirror reads windows through UI Automation, which needs nothing turned on.
Browsers on Windows do not say where the pictures in a page are from, so
Mirror gets the page's code from its address, without your sign-in, and finds
them there. Pictures in a page that needs a sign-in may be missing.

A PDF is read when it is open in a browser: its words and headings, without
its pictures, formulas and tables. Chrome and Edge give all of it, and Firefox
only the pages near the one on the screen. In a program of its own a PDF is
shown as a picture of the desktop.

A LibreOffice document is read from its file, so what was written since it was
last saved is missing until it is saved again.

`kobo mirror on` adds Mirror to the programs Windows starts when you log in,
and `kobo mirror off` takes it out.

## Links

Tap a link to see where it goes, then **Open on computer**. The computer opens
it in a new tab of the browser the page is in, without bringing the browser in
front of what somebody is doing there, and the reader follows. **Back** returns to
the page the link was in, on both. The tab that was opened stays open.

Only a web address that is a link in a page Mirror has just shown is opened.

## Saving a page

**Save** in the page menu puts a copy in My Books, with its pictures, to read
away from the computer. It is sent the way
[`kobo clip`](companion-cli.md#sending-a-web-article) sends an article, so it is in the Articles
folder, Books lists it, and it is deleted like any other book. One that cannot
be sent waits on the computer with
[whatever else is waiting](companion-cli.md#what-is-waiting-for-the-reader).

A saved page goes only to a reader that has been set up with this computer.

Links and Save are for pages that follow the screen. A page put up with
`kobo mirror show` has neither.

## PDFs

A PDF opens with the text that is in the file. On a Mac, a clean scan is read
as it is. On Linux, a scan is shown as a picture. Neither gives formulas and tables, which are shown as pictures until
the OCR model is on the Mac:

```sh
kobo mirror ocr get
```

It is a download of 658 MB, needs a Mac with Apple silicon, and is the same as
Download on Mirror's page in Cobalt for Mac. A download that was stopped goes
on from there. The page you are on is read first and the rest after it, all of
it on the Mac. `kobo mirror ocr remove` deletes the model.

The download is a page-reading model and the program that runs it, each from
the people who make it. Their addresses are in
`crates/kobo-cli/src/mirror/ocr.rs` with a digest for each, and a file that
does not match its digest is deleted unopened.

## Showing one thing

This works on macOS, Linux and Windows, with web addresses and with EPUB, PDF,
Word, OpenDocument, HTML, Markdown, text, PNG and JPEG files. PDF files need
Cobalt for Mac, or poppler-utils on Linux.

```sh
kobo mirror show https://en.wikipedia.org/wiki/Common_kingfisher
kobo mirror show notes.md
kobo mirror clear
```

## For programs

`kobo mirror feed` reads one JSON object on each line of its input and writes
one on each line of its output.

| Object | What it does |
| --- | --- |
| `{"do":"page","kind":"book",...}` | Shows a page of text |
| `{"do":"page","kind":"desktop","file":PATH,"sections":[...]}` | Shows a picture with parts that can be tapped |
| `{"do":"page","kind":"picture","file":PATH}` | Shows a picture |
| `{"do":"place","key":KEY,"place":WORDS}` | Turns to the page these words are on |
| `{"do":"say","word":WORDS}` | Says something at the foot of the page on the reader |
| `{"do":"clear"}` | Takes the page away |

A page also takes:

| Field | Meaning |
| --- | --- |
| `key` | Names what is being read, so coming back to it opens where it was left |
| `title`, `source` | What it is called, and where it is from |
| `html` or `markdown` | The text |
| `address` | The web address it came from, which its pictures are fetched from |
| `folder` | A folder its pictures are files in |
| `file` | A finished EPUB, or the picture |
| `place` | Words near the top of what is in view |

A section has an `id`, a `title`, a `source`, and `left`, `top`, `width` and
`height` in ten-thousandths of the picture.

What it writes:

| Object | When |
| --- | --- |
| `{"say":"watching","watching":true}` | Mirror was opened or closed on the reader |
| `{"say":"shown","title":...,"whole":...,"ms":...}` | A page was handed over |
| `{"say":"chosen","section":ID}` | A section was tapped on the reader |
| `{"say":"visit","key":KEY,"address":URL}` | A link in the page with this key is to be opened |
| `{"say":"return","key":KEY}` | The reader went back to the page with this key |
| `{"say":"unreadable","why":...}` | There was nothing to read in a page |
| `{"say":"trouble","why":...}` | Something else went wrong |
