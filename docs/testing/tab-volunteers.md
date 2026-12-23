# Volunteer checks on 5.x and 6.x

Use the read-only check for community volunteers. Reserve the native
diagnostic for a maintainer with a backed-up spare. Neither flow has been
tested with a physical reader.

| Reader | Prefix | Product | Eligible builds |
| --- | --- | --- | --- |
| Clara BW | N365 | 391 | 5.18.270971, 6.0.279225, 6.1.286258 |
| Clara Colour | N367 | 393 | 5.18.270971, 6.0.279225, 6.1.286258 |
| Libra Colour | N428 | 390 | 5.18.270971, 6.0.279225, 6.1.286258 |

Do not update or downgrade a Kobo to join. P365 and Tolino are outside
the pilot. On other builds, stop after the model check.

## Read-only check for volunteers

Share the stock.html link from the unlisted pilot directly. It contains
no installer or native program. It reads the version record and checks
for known pending updates and previous test files. It never requests
write permission. No extra file, restart or cleanup is required.

1. Open the link in desktop Chrome or Edge. Connect the reader by USB,
   tap **Connect** and select the whole **KOBOeReader** drive.
2. Follow the instructions to eject and unplug. Use a book already on the
   Kobo to check page turns and text clarity. Try sleep and wake, plus
   the page buttons on Libra Colour. Record the answers on the computer.
3. Reconnect and choose the drive again, or skip this step. Copy the
   **Stock1** line and send it to the person who shared the link.

A match means the same version record was read twice. It cannot confirm a
physical disconnect. The other answers are owner observations of Kobo's
software. The summary excludes the serial. Do not count this as a CT1
report, a launch prerequisite or evidence that Cobalt runs on the device.
The browser cannot reach the live kernel, framebuffer, input devices or
system services through USB storage.

Build both Pages files with the [legacy procedure](legacy-volunteers.md).
After installing the browser test dependency, run this from the source root.

```sh
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/stock.test.cjs
```

Add `--live` after deploying to verify the served bytes and repeat the
browser tests with simulated drive handles.

## Assisted native diagnostic

Start with a maintainer's spare. This test changes system files. Do not
use an everyday reader.

The organizer should stay with the owner through cleanup. Charge the
reader, back up books and annotations, and check that USB, Home and a
known book work. Confirm the owner understands how to recover the device.
The temporary tab runs inside Kobo's own reader application. A failure
before the plugin removes itself can cause a boot loop that USB cleanup
cannot fix. A [factory reset](https://help.kobo.com/hc/en-us/articles/360017605114-Reset-your-Kobo-eReader)
can erase local books and annotations. Stop if you are unsure.

## On the computer and reader

1. Open the check page in desktop Chrome or Edge. Connect the Kobo by USB,
   tap **Connect** and choose the whole **KOBOeReader** drive. You may stop
   here with no changes.
2. With your organizer present, expand **Run the diagnostic with your
   organizer**. Select **Cobalt-diagnostic.cobalt-check** from the computer.
   Never copy it to the reader. Wait for **Diagnostic verified**. Read the
   warning, confirm the backup and type the phrase shown on screen.
3. Choose **Set up diagnostic**. Allow drive changes. At **Let the reader
   restart**, safely eject the Kobo, unplug and let the update finish.
   Do not interrupt the update.
4. On Home, wait up to 45 seconds. Tap **Cobalt** once. Wait for **Saved**.
   Restart normally. Check that Cobalt is gone, the reader works and your
   book opens. If the tab is missing before the test, remains after restart,
   or the reader hangs or shows an error, stop and contact the organizer.
5. Reconnect and choose the same drive. Choose **Save report on computer**
   and select a new file outside the Kobo. The page verifies the saved
   copy before allowing removal. Confirm the restart and select **Remove
   diagnostic files**. At **USB cleanup complete**, safely eject.
6. Share only the short CT1 line. Keep the raw JSON private for review.
   Check normal USB, Wi-Fi, sleep, wake, navigation and another restart.
   Record these observations separately. The report alone does not prove
   correct touch, refresh, recovery, isolation or app compatibility.

If the page closes, reopen the same version and select the drive again.
Before an unapplied update, **Cancel diagnostic install** removes only a
matching package and its files. With no report, verify normal operation
with the organizer before cleanup. A conflicting update, altered report,
unknown folder or changed firmware requires manual review. Keep the reader
connected and avoid further writes until the organizer has checked it.

## Organizer and build notes

The public page carries the expected hashes. Keep the diagnostic file
separate and give it only to an attended tester. It is a distribution
precaution, not authentication. Keep a copy of the matching offline HTML
for recovery. Neither the Qt 6 trial nor NickelMenu is used for this path.

The script repackages the pinned [diagnostic build from PR 712](https://github.com/BandarLabs/Cobalt/tree/2ac0ff9b271c2171bea6433479f5060b03771b29/tools/cobalt-tab),
including its notices. It refuses other ZIPs. From the combined page
source, after building the offline page and installing the browser test
dependency as in the [legacy procedure](legacy-volunteers.md), run

```sh
python3 tools/legacy/pack-tab.py /path/to/cobalt-tab-5x-6x-diagnostic.zip
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/check.test.cjs --site --tab
```

The selected file must match SHA-256
`06e8f277257c74e7a647dcdcd37f9a8a063cb0d955ea7159f4e6cfda108ac3be`.
The browser verifies the package and both components. It checks the reader
again before publishing the single-member update at `.kobo/Kobo.tgz`.
It holds an 8 MiB temporary file through staging as a space check. Browser
file APIs cannot guarantee the native installer's exclusive rename. Keep
other tools closed, stay connected during writes and stop on any error.

During startup, the plugin tries to unlink itself before attaching the
tab. It runs the pinned doctor only after a tap. The page cannot verify
system partition removal. It recognizes its USB files by the marker in
`.adds/cobalt-tab/web-check.txt`, verifies the mode, doctor, any remaining
space check and update, and checks report identity before export. It
leaves CLI-created directories and unknown files alone. The simulation
tests use temporary browser storage and synthetic reports. They cannot
simulate the reader's updater, real USB or a stock boot.
