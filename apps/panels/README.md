# Panels

Read CBZ comics from your computer or your [Komga](https://komga.org/)
library.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/library.png" alt="The shelf, with covers and saved pages"><br>The shelf, with covers and saved pages</td>
<td width="50%" valign="top"><img width="300" src="screenshots/reader.png" alt="Reading a page"><br>Reading a page</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/import-guide.png" alt="The USB import guide"><br>The USB import guide</td>
<td width="50%" valign="top"><img width="300" src="screenshots/download-recovery.png" alt="A finished download, ready to add offline"><br>A finished download, ready to add offline</td>
</tr>
</table>

## Features

- Fit, zoom, pan, thumbnails, page jump, rotation, two-page spreads and
  right-to-left reading.
- A shelf of up to 64 comics shown by cover, each with your saved page, such
  as **Saved page 2 of 4**.
- Browse a Komga library by cover, search it, and download comics up to
  32 MiB. Turning past the last page goes on to the server's next results.
- Interrupted downloads can be continued or removed from **Download**.
- Tap the left or right third of a page to turn it, or the middle for the
  reading controls.
- **Try a sample comic** opens *A small garden*, a four-page comic made for
  Cobalt.

## Adding a comic from your computer

Set up the reader once over USB, if you have not already: `kobo setup`. Then:

```sh
kobo panels inspect COMIC.cbz                  # check the file
kobo panels push garden.cbz harbour.cbz        # send them to the reader
```

Each push adds to what you sent before, each comic under its own title, so a
second push never loses the first. The push ends by listing every comic
waiting. The next time you open Panels or come back to it, it adds them to its
shelf by itself, with the same check as **Add comic**. Once Panels has its own
copy, the sent file is deleted from the reader. **Add comic** lists what was
sent, marked **On your shelf** once added.

- `--replace` drops the other comics still waiting.
- Sending a comic again under the same title replaces the copy still waiting.
- Up to 16 comics can wait at once.
- Commands use the reader `kobo setup` saved. Add `--device IP` for another
  reader, or `--sim` to try a command on the simulator.

`kobo panels preview COMIC.cbz --out DIRECTORY` shows its pages on the
computer first.

### Over USB, without the command

1. Choose **Add comic** for the guide. When comics from your computer are
   waiting, choose **Over USB** on that list.
2. Connect the reader by USB and copy your comic to
   `.adds/cobalt/data/panels/volume.cbz`. The folder is hidden, and you may
   need to create `panels`.
3. Eject the drive, unplug the cable and reopen Panels.
4. Choose **Add comic**, check the title and size, then **Add to library**.

Panels keeps its own verified copy, so you can copy the next comic to
`volume.cbz` without losing the last one. The comic appears under **On this
reader** once the copy is saved.

## Connecting Komga

1. Choose **Browse** and enter your server's address. Paths such
   as `https://books.example/komga` work, and so does a server at home over
   plain http, such as `http://192.168.1.20:25600`.
2. Open **Account details** and enter your username and password.

Panels checks the address before saving it. Your account is stored by the
runtime for that server only. Changing servers means entering your details
again.

## Limits

- CBZ only. CBR and PDF comics are not supported, so convert CBR files to CBZ
  first.
- Continuing a download re-checks the part already saved, which uses some
  extra data.

## Permissions

- `network`: browses and downloads from your Komga server.

## Development

```sh
cargo test -p kobo-panels
python3 scripts/check-apps-sim.py panels
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`. `scripts/quality/check-comics-sim.py` checks importing, reading and save recovery. `scripts/quality/make-panels-sample.py` rebuilds the sample comic.

## Credits

Panels is unofficial and not affiliated with or endorsed by the Komga project.
CBZ files are read with the `zip` crate (MIT). The sample comic's art and text
are original. The comics in the pictures are *Little Nemo in Slumberland* and
*Dream of the Rarebit Fiend* by Winsor McCay, 1905 to 1910, in the public
domain, from Wikimedia Commons.
