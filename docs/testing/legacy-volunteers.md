# Cobalt Check for older Kobos

Start with two backed-up spare readers, an original Aura H2O (N250, 370)
and a Glo HD (N437, 371). Have a maintainer present for the first run on
each family. This is a private pilot. A pass covers one small program.
Full Cobalt installation stays blocked.

## Community invitation

> Have a spare original Kobo Aura H2O or Glo HD? We're checking whether
> older Kobos can run Cobalt apps. The first step is a USB model check on
> your computer. It makes no changes. You can stop there and send us just
> your model name and three-digit model number.
>
> We're also looking for volunteers with a backup who can try a short test
> with us present. No previous modifications needed. On eligible stock
> readers we'll help you install a temporary menu, run the check and
> remove the menu. This changes system files and could freeze the reader,
> cause data loss or leave the menu installed. Please skip the test on
> your everyday reader. Never post your serial number or a settings photo.

## Volunteer walkthrough

1. Open **Cobalt-Check.html** from the organizer in desktop Chrome or Edge.
   Connect the Kobo by USB, tap **Connect**, click **Choose Kobo drive**
   and select the whole **KOBOeReader** drive.
2. The model check makes no changes. You can
   [safely eject](https://help.kobo.com/hc/en-us/articles/360017765933-Eject-your-Kobo-eReader-when-connected-to-a-computer)
   and stop here. Only continue with a backup and your organizer present.
   If the option is missing, skip the test. Don't update the reader for it.

### If your reader has no custom menu

3. Open **Try the test on this stock Kobo**. Download the linked
   [NickelMenu release](https://github.com/pgaskin/NickelMenu/releases/tag/v0.6.0)
   to your **computer**. Don't unpack it or drag it to the Kobo. Select
   **KoboRoot.tgz** in the page and wait for **NickelMenu verified**.
   Read the warning and confirm **Install temporary menu and check**.
4. Wait for **Let the Kobo restart**. Safely eject, unplug and let the
   update finish. Don't turn off the reader during the update. Wait another
   minute on Home. Open NickelMenu, tap **Cobalt Check** once and close the
   message. If the item is missing, continue to removal anyway.
5. Reconnect by USB. Tap **Connect** and **Choose drive again**. Choose
   **Start cleanup** even if there's no result. If the update is still
   pending, choose **Cancel temporary install** and stop once cancelled.
6. At **Restart to remove NickelMenu**, safely eject, unplug and power
   the reader completely off and on. Sleep won't work. Wait a minute on
   Home. Check that NickelMenu has disappeared.
7. Reconnect and choose the drive again. If the menu is gone and you see
   **Finish cleanup**, confirm and choose **Remove remaining test files**.
   At **USB cleanup complete**, safely eject. You may delete the downloaded
   archive on your computer. Share just the short result if you wish,
   for example `CC1 370 PASS`. Nothing is submitted automatically.

### If you already use NickelMenu

Choose **Add temporary check**. Safely eject, unplug, tap **Cobalt Check**
in NickelMenu and reconnect. Choose the drive again and click **Remove
temporary check**, even if there's no result. Safely eject after **Check
removed**. This path leaves the existing menu installed.

If you close the page, reopen the same file and choose the drive again.
If the reader freezes, the menu remains after a full restart, or the page
flags a conflict, stop and ask the organizer. If connected, keep it connected
until the organizer checks for pending updates. Don't factory reset.

## What cleanup can verify

The page uses the [browser directory picker](https://developer.mozilla.org/en-US/docs/Web/API/Window/showDirectoryPicker).
The stock option requires one of the eight model pairs, firmware
4.38.23684 (the build inspected for both families), no existing
`.adds/nm` directory and no detected pending update. A reader without that
folder could still have a modified system partition. Ask the owner to
confirm the reader is unmodified. Use the existing-menu path only when
the owner already uses it.

The kit contains no third-party installer or firmware. The volunteer
selects the original NickelMenu v0.6.0 archive. The page verifies the same
SHA-256 digest as the [CLI](../../crates/kobo-cli/src/menu.rs), writes it
last, and checks the bytes on the drive. The archive contains the
documentation and the system plugin. Only tapping the menu item runs
the diagnostic. Never install over another pending update.

The page uses [NickelMenu's uninstall mechanism](https://pgaskin.net/NickelMenu/)
only for the stock workflow with a matching receipt and documentation.
It stops on unexpected menu files or mismatched content. A pending flag
doesn't count as success. After the restart the page requires the flag
to be gone and the owner to confirm the menu has disappeared. It removes
the remaining USB files and checks the test paths again. It preserves an
existing `.adds` directory and unrelated files. USB cannot verify deletion
of the system plugin, restore a byte-for-byte system image or rule out
temporary files after a crash. Require physical validation before wider use.

If interrupted, check these paths with the owner. Preserve unknown files.

| Path on KOBOeReader | Purpose |
| --- | --- |
| `.kobo/KoboRoot.tgz` | Original verified update, cancellable while still staged |
| `.adds/nm/cobalt-check-1` | Single test menu item with a nine-second timeout |
| `.adds/nm/doc` | Verified release documentation on a newly installed menu |
| `.adds/nm/uninstall` | Request for NickelMenu to remove itself on restart |
| `.adds/cobalt-check-1/stock.txt` | Model, firmware, release and whether the kit created `.adds` |
| `.adds/cobalt-check-1/removing.txt` | Records that removal was requested |
| `.adds/cobalt-check-1/probe` | Stripped ARM executable |
| `.adds/cobalt-check-1/result.txt` | Kit version, product number and outcome |

The menu invokes the diagnostic only on a tap. The diagnostic creates a
private directory under `/tmp`, launches its own child through the legacy
supervisor, then removes that directory on normal return. A hard timeout
or power loss may leave temporary files. The test uses no network traffic.
The child checks dropped credentials, group and process limits, the
parent-death signal, filesystem isolation, entropy, blocked UDP and
unapproved socket access, and a successful runtime socket connection.

| Result | What to record |
| --- | --- |
| PASS | This supervised child completed. Keep display, input, full apps and package verification unqualified. |
| KERNEL or USER | Unexpected kernel or insufficient privileges. Stop here. |
| ROOT, COPY or IPC | Temporary filesystem, executable or local socket failure. |
| LAUNCH, TIMEOUT, TRACE, WAIT or CHILD | The supervised launch or one of the child checks failed. |
| CLEANUP | Temporary directory removal failed. Stop the pilot on that reader. |
| No result | Unknown outcome. Check USB removal first. A missing menu, execution failure or timeout can all look like this. |

## Reproduce the checks

From the repository root, use the ARM toolchain and test kernels in
[the legacy test procedure](legacy-kobo.md). Build `kobo-doctor` and
`legacy-isolation` first as described there. The packaging step prints
SHA-256 digests and writes the offline page and probe to `target/legacy-vm/`.

```sh
python3 tools/legacy/build-check.py
mkdir -p target/legacy-vm/verify-menu
curl -fL https://github.com/pgaskin/NickelMenu/releases/download/v0.6.0/KoboRoot.tgz -o target/legacy-vm/verify-menu/KoboRoot.tgz
npm install --prefix target/legacy-vm/kit-browser --no-audit --no-fund playwright-core@1.66.1
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/check.test.cjs
```

Add `--pilot target/legacy-vm/legacy-check` to each of the four control
kernel commands. Each guest uses eight synthetic version files, repeats
the run to verify that an earlier report survives, checks temporary
cleanup and refuses an out-of-scope revision.

The browser test opens the packaged file, compares the payload byte for
byte and runs the workflow in Chrome's private filesystem on an intercepted
local origin. The local test fixture is checked against the CLI's pinned digest and two
archive member names before reading the documentation. The browser test
simulates the picker, permissions, update installation, report and uninstall
flag consumption. It never executes the third-party plugin. Real
drive selection, USB behavior, NickelMenu execution and stock Kobo kernels
still need physical checks. No Kobo firmware is in the kit.
