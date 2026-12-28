# Draft

Write on a quiet page with a Bluetooth keyboard or the keys on the panel.

<table>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/page.png" alt="A page of a draft, the paragraph being written in black and the ones before it in grey"><br>The paragraph being written is in full ink</td>
<td width="50%" valign="top"><img width="300" src="screenshots/keys.png" alt="The same page with the keys drawn at the foot of the panel"><br>The keys on the panel, when there is no keyboard</td>
</tr>
<tr>
<td width="50%" valign="top"><img width="300" src="screenshots/menu.png" alt="The page's menu: turn sideways, text size, Bluetooth keyboard, copy to computer, delete"><br>The menu, under the bar at the top of the page</td>
<td width="50%" valign="top"><img width="300" src="screenshots/drafts.png" alt="The list of drafts, each named by its first words"><br>Drafts, named by their first words</td>
</tr>
<tr>
<td colspan="2" valign="top"><img width="620" src="screenshots/sideways.png" alt="A draft on a reader turned on its side"><br>Sideways, for a reader standing behind a keyboard</td>
</tr>
</table>

## Features

- The page is the whole screen. The bar, with Back and the menu, appears when
  you touch the top of the page.
- The paragraph you are writing is black and the ones before it are grey.
- A draft is written forwards: you add to the end and rub out from the end.
  There is no cursor to move back into a sentence.
- When a page fills, the next word starts a new one. Tap the left or right of
  the page, or press an arrow key, to read back. The next key you
  type returns to the page being written.
- The word count at the foot of the page updates as you type and erase.
- A draft is named by its first words, so there is nothing to name or save.
  **Rename** in a draft's menu on the list gives it a name of your own,
  which stays when the first line changes.
- Words are saved at the end of each word, and when the cover closes. If the
  battery dies mid-word, that word is what is lost.
- Draft opens on the draft you left open.
- The page, the list and the keys are set for a reader upright or on its
  side. A reader that can tell which way up it is turns them by being
  turned, and lying flat on a table changes nothing. On a reader that cannot
  tell, **Turn sideways** in the menu does it, and once sideways **Turn the
  other way** lays the page on its other side, for a stand or case that holds
  the reader that way. Draft remembers both. The switches are in the menu
  only, so nothing about them is on the page while you write, and they leave
  the menu once the reader has shown it can turn the page itself.
- **Larger text** and **Smaller text** set the size of the page without
  changing the rest of Cobalt.
- **Hide keys** puts the drawn keys away. The first key from a connected
  keyboard does the same. **Show keys** brings them back.

## Keyboards

Open **Bluetooth keyboard** in the menu. Put the keyboard in pairing mode,
turn Bluetooth on and tap the keyboard’s name. If Bluetooth is already on,
tap **Rescan** and give the reader a few seconds to find it.

Follow the prompt on the reader. If it asks you to type a code, type every
digit on the keyboard, including any leading zeros, then press Return. If
it asks you to confirm, check the device name and any code on the other
device before tapping **Pair**. Some keyboards connect without a code.

Wait for **Connected** before returning to the page. If the keyboard goes
to sleep, wake it and tap its name on the same screen to reconnect.

| Key | What it does |
| --- | --- |
| Enter | Ends the paragraph |
| Backspace | Rubs out one character |
| Control, Alt or Command with Backspace | Rubs out one word |
| Left, Right, Up, Down | Reads back and forward a page |
| Page Up, Page Down | The same |
| Escape | Leaves the page for the list of drafts |

Alt or Command with Tab moves between open apps and Command with H goes to
the home screen, as they do everywhere in Cobalt.

Holding a key does not repeat it, except Backspace: the panel draws a few
letters a second and a held key sends thirty.

Keys are read as an American keyboard is laid out. Other layouts type the
character an American keyboard has in that position.

On readers whose Bluetooth shares its chip with Wi-Fi, Bluetooth has to be
turned on once from the reader's own home screen after the reader starts, and
the reader restarts when you leave Cobalt after using Bluetooth in it. The
keyboard screen says so when it applies.

## Copy a draft to your computer

**Copy to computer**, in the page's menu and in each draft's menu on the
list, saves a plain text copy. With Cobalt 0.3.56 or later the copy is also
put in the `Cobalt/Draft` folder on the reader, so it is there when you
connect the reader to a computer by USB. A paired computer can also receive
it over Wi-Fi:

```sh
kobo export --app draft --device reader.local --out "$HOME/Documents"
```

The file is named after the draft and has a blank line between paragraphs.
A copy never replaces an earlier one with different words; it takes the
next name, such as `Letter 2.txt`. The draft stays on the reader.

## Limits

- One draft holds as much as you care to write. The reader as a whole holds
  about four million characters of drafts; past that, **New** asks you to
  copy some to your computer and delete them.
- Text is plain. There is no bold, italic or heading.
- A run of letters with no space or hyphen in it that is longer than a line,
  such as a long web address, is cut off at the edge of the page. It is whole
  in the draft and in the copy for your computer.

## Permissions

- `bluetooth-control`: turns Bluetooth on, finds keyboards, pairs and
  connects them.

## Development

```sh
cargo test -p kobo-draft
python3 scripts/check-apps-sim.py draft --all-routes
```

The simulator check builds the app, opens it in a fresh simulator and plays
`drive.kobo`, `drive-sideways.kobo` and `drive-turned.kobo`. The screenshots above are the shots
those routes take, with `--ideal`; the sideways one is turned upright.

To type into the simulator with your computer's keyboard, tick **Type with
this computer's keyboard** in the inspector.
