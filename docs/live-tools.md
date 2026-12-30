# Live tools

On the reader, turn on **Settings → About → Live tools**. If the USB cable
is already connected, unplug it and plug it back in.

## Connect to a computer

Connect a USB data cable while Cobalt is open. The computer lists the reader
by model, for example **Cobalt on Clara BW**. Keyboard and MIDI share a
connection, so macOS may show Keyboard Setup Assistant before you choose a
mode. You can close it to use MIDI.

In **Computer connected**, choose how to use the reader. These options
need no pairing or Cobalt app on the computer.

- **Transfer files** takes you back to Kobo. Choose **Return to Kobo**.
  Cobalt asks your apps to save and closes. Some readers restart.
  When the Kobo home screen appears, tap **Connect**. If there’s no prompt,
  unplug the cable and plug it back in. The computer can read and change
  everything on the book volume, including Cobalt files. Eject the drive
  before unplugging. Reopen Cobalt from the Kobo menu.
- **USB keyboard** sends each key you tap to the active app on the computer.
  The labels follow a US keyboard. The computer applies its own layout.
  Tap Shift for one capital letter or **#+=** for symbols. Only a tap on
  the reader can send a key.
- **USB MIDI** opens the organ. Select the reader as the input in a MIDI
  app on the computer to hear it.
- **Keep reading** closes the prompt. You can still use your books.

On supported readers, including the Clara BW, the keyboard and MIDI
controller share the cable. Turn the Kobo sideways with its right edge at
the top for either tool. A wall charger won’t bring up the prompt.

## Play USB MIDI

The reader sends notes over the cable. The computer plays them through a
software instrument. No pairing or network connection is required.

### Cobalt Keys on Mac

Leave Cobalt open on the Mac and choose **USB MIDI** on the reader.
**Cobalt Keys** opens on that choice, or on the first note from an older
reader. You can also open it from **Reader → Cobalt Keys**. The reader
highlights keys and chord pads as you play. On the Mac the keys move and
the meter shows the instrument’s output.

If MIDI Studio remembers the reader as **Kobo reader**, Cobalt updates
that default name to the model advertised over USB, such as **Cobalt on
Clara BW**. Custom names are preserved.

Choose an instrument and a drum kit. **Drum Pads** plays the kit from the
keys. The sequencer uses the kit with any instrument. Try **Electronic**
or **TR-808**. **All notes off** stops lingering notes. To use another
MIDI app alone, turn off **Open on USB MIDI** and close Cobalt Keys.
If each tap also makes a warning sound, turn off Test MIDI Setup in
Audio MIDI Setup’s MIDI Studio window.

### Linux and Windows

Start the player in a terminal and keep it running. Connect one reader,
select **USB MIDI** and play. Use Ctrl+C to stop. After disconnecting,
start the command again.

```
kobo live midi
```

For electronic drums on both the keys and the sequencer, run
`kobo live midi --instrument drums --kit electronic`. Choose one of
`piano`, `organ`, `bass`, `bell` or `drums` and one of `standard`, `electronic`
or `808`. The default is piano with the standard kit. This player synthesizes
the sound locally. Its voices differ from the Mac’s sample bank.

Linux needs access to the ALSA raw MIDI port and `aplay` from `alsa-utils`.
Close other players if they hold the port. On 64-bit Windows the command
uses Windows PowerShell to load a WinMM adapter. If local policy blocks
Add-Type, use a MIDI instrument app that can open the reader directly.

## Connect from a Mac

To type in the other direction, share a display or play the organ over
Wi-Fi, install matching versions of Cobalt on the reader and Mac, including
the `kobo` command. Run `kobo setup` if the Mac has no saved reader.

1. Connect the USB cable and choose **Keep reading**, or put both devices
   on the same Wi-Fi network.
2. On the Mac, open **Reader → Live Tools** (⌥⌘K). Choose your reader,
   connection and tool, then click **Start**.

## Type on the Kobo

Open the app you want to type in on the reader. Click the typing area on the
Mac. Letters, arrows, editing keys and shortcuts go through Cobalt's
keyboard handling. The Mac only forwards typing in that area. **Paste text**
takes a single line of up to 120 characters. Secret fields close the
keyboard link. The app on the reader decides what a key does.

## Play the organ

The first row switches between keys, chord pads and a four-lane, 16-step
drum sequencer.
Tap a drum cell to toggle it, then press Play. Switching layouts stops
playback and keeps the pattern until you close the organ.

On supported readers, including Clara BW, USB MIDI and the normal Cobalt
cable connection share the same port. Select the reader in a MIDI app or use
**Organ** with **Play sound on this Mac**. On Wi-Fi, the companion publishes
**Cobalt Organ** as a MIDI source. Turn off the Mac sound option when
another app is already playing the notes. The keys and chords use channel 1
and drums use channel 10.

## Share a window or extend the desktop

Display sharing requires macOS 14 or later and Screen Recording permission
for Cobalt. **Window → Find Windows** lists visible windows. Pick one and
start sharing. **Extend Desktop** creates a separate display named **Cobalt
· Kobo**. Arrange it in System Settings → Displays and move the window you
want there. Everything on that display is shared.

Extended mode is experimental. The Mac app uses the private macOS virtual
display interface. It may be unavailable or scaled on some systems. The USB
cable carries images using Cobalt's data connection. Plugging it in alone
won't create a monitor. Use Window if the Mac can't create the display.
Neither mode is intended for video.

Use **Freeze and save** on the reader or **Freeze and Go** on the Mac. Wait
for the saved message before disconnecting. Each capture is a single-page
comic in the reader's `Frozen` folder, without the controls. Resume sharing
while connected or close the view to return to Cobalt. Disconnecting ends
the Mac virtual display.

## Connection details

The companion uses `kobo live usb` or `kobo live network`, optionally
followed by `--reader NAME`. Both carry one interactive session over the
existing paired SSH connection. Only one session can be active at a time. No
new network port or developer mode is required. Disable Live tools on the
reader to stop accepting sessions. Reconnect the cable to remove the USB
keyboard and MIDI ports.
