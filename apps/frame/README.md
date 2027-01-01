# Frame

Turn a Kobo into a low-power photo frame.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/frame.png" alt="A photo filling the screen"><br>A photo filling the screen</td>
<td width="50%" valign="top"><img width="300" src="screenshots/companion-preview.png" alt="Comparing crop and pad on the computer"><br>Comparing crop and pad on the computer</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/settings.png" alt="Choose a slideshow mode and interval"><br>Choose a slideshow mode and interval</td>
<td width="50%" valign="top"><img width="300" src="screenshots/details.png" alt="Check the album and transfer status"><br>Check the album and transfer status</td>
</tr>
</table>

## Features

- Two modes:
  - **Frame mode** changes photo every 30 seconds, every 1, 2, 3, 5 or 15
    minutes, or every hour while Frame is open, and keeps the reader awake.
  - **Slow slideshow** wakes the reader every 1, 6 or 24 hours to change the
    photo, and lets it sleep in between.
- The photo fills the screen inside a narrow white mat, with nothing over it.
- Shuffle or date order. Tap the top edge for the bar, then the gear for
  **Settings**: the mode, the interval and the order. Settings and the current
  position are remembered.
- Tap either side to move between photos. Tap the centre for the photo's file,
  album, date and transfer state. Choose **Use on Home** here, then select
  **Home → ••• → Add display → Frame** to pin this photo. The preview stays on
  that photo as the slideshow advances. Choose **Clear preview** on the
  same photo to stop sharing it.
- New photos appear on their own: Frame looks at its shelf again whenever it
  changes photo, wakes, or you come back to it.
- Every photo is checked against the digest recorded when it was sent.
  Changed or damaged photos are skipped without stopping the slideshow, and
  the centre tap says so.
- Changes are seamless: the next photo is read while this one is up, and the
  change is one grey refresh from photo to photo, with no loading page in
  between. About every eighth change the panel is cleaned with a full
  refresh.

Frame does not replace the Kobo's own sleep screen.

## Setup

1. Set up the reader once over USB, if you have not already: `kobo setup`.
2. Send photos:

```sh
kobo frame push ~/Pictures/family
kobo frame push portrait.jpg --fit pad
kobo frame ls
kobo frame rm photo-0123456789abcdef
```

Commands use the reader `kobo setup` saved. Add `--device IP` for another
reader, or `--sim` to try a command on the simulator.

- JPEG, PNG, GIF and WebP are accepted, and camera orientation is applied.
- On a Clara Colour or Libra Colour, photos keep their colour. On other
  readers they are reduced to grey on the computer before they are sent.
- Photos are cropped to fill the mat by default. `--fit pad` keeps the whole
  photo, and the mat widens on its short sides.
- Each push adds to the frame. `--album NAME` names the album; otherwise the
  folder name is used. Photos already on the reader are not sent again.
- `--replace` makes the frame hold only this push, and removes every other
  photo.
- A push ends by listing what is now on the reader, album by album.

### Preview and plan

```sh
kobo frame preview ~/Pictures/family --out ./frame-preview
kobo frame plan ~/Pictures/family --album "Summer holiday"
```

`preview` writes an `index.html` comparing crop and pad for each photo, for
the Clara BW or another reader with `--profile`. `plan` lists what a push
would add, keep and remove without changing anything. Run it with `--replace`
before a replacement.

### Undo

```sh
kobo frame restore
```

Before any change to a non-empty album, Frame saves a copy of it. `restore`
brings back the album as it was before the last push or removal. It keeps one
step of history, not an archive, and needs up to 300 MB of free space.
Keep your originals on your computer.

A push reports `Frame transfer verified` only after reading the album back
from the reader and checking every photo.

## Limits

- Up to 500 photos and 150 MB of prepared images.
- Source files up to 32 MB and 50 million pixels.
- HEIC and HEIF are not supported. Convert them to JPEG first.
- In Frame mode the reader stays awake while Frame is on screen. Cobalt asks
  before Frame turns auto-sleep off. The power button still puts the reader to
  sleep, and leaving Frame or opening another app lets it sleep on its own
  again. Below 15% battery the reader is allowed to sleep unless it is
  charging.
- Staying awake costs battery even though the panel holds the photo without
  power: the processor and Wi-Fi stay on. Keep the reader on its charger for a
  frame that runs for days.
- Cobalt cannot yet wake the reader for the slow slideshow, and Frame says so
  in **Settings**.

## Permissions

- `keep-awake`: keeps the screen on in Frame mode.
- `scheduled-wake`: wakes the reader to change photos in Slow slideshow.

## Development

```sh
cargo test -p kobo-frame
python3 scripts/check-apps-sim.py frame
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`.

## Credits

Images are prepared and decoded with the `image` crate (MIT or Apache-2.0).
The sample photograph is [Blue Marble](https://svs.gsfc.nasa.gov/30613) by the
NASA Johnson Space Center Earth Science and Remote Sensing Unit. The screenshots
show Ansel Adams's The Tetons and the Snake River (1942), a public-domain
photograph from the U.S. National Archives.
