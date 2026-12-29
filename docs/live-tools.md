# Live Tools

Use a paired Mac to type on the reader, play an instrument or put a window
on the e-ink panel. Install matching builds of Cobalt on the reader and Mac,
including the `kobo` command. Run `kobo setup` first if this Mac has no
saved reader.

1. On the reader, open **Settings → About → Live tools** and turn it on.
2. For USB, plug in a data cable while Cobalt is running. Reconnect if the
   cable was already attached. For Wi-Fi, keep the reader and Mac on the
   same network.
3. On the Mac, open **Reader → Live Tools** (⌥⌘K), choose the connection and
   tool, then click **Start**. If you have several readers, select the one you
   want to use.

When the reader detects a computer, it asks how you want to connect. **Keep
reading** dismisses the choice. **Type from your Mac** and **Use as a
display** show the steps to follow on the Mac. **Play USB MIDI** opens the
organ on supported readers. Your books stay available while the cable is
connected. A wall charger won’t bring up the prompt.

## Type on the Kobo

Open the app you want to type in on the reader. Click the typing area on the
Mac. Letters, arrows, editing keys and shortcuts go through Cobalt's
keyboard handling. The Mac only forwards typing in that area. **Paste text**
takes a single line of up to 120 characters. Secret fields close the
keyboard link. The app on the reader decides what a key does.

## Play the organ

Turn the Kobo sideways with its right edge at the top. The first row
switches between keys, chord pads and a four-lane, 16-step drum sequencer.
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
reader to stop accepting sessions. Reconnect the cable to remove the MIDI
port.
