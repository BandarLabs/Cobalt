# Cobalt Check for older Kobos

For a Clara BW, Clara Colour or Libra Colour on 5.x or 6.x, use the
[separate assisted hardware diagnostic](tab-volunteers.md) on the same page.

Start with two backed-up spare readers, an original Aura H2O (N250, 370)
and a Glo HD (N437, 371). Have a maintainer present for the first run on
each family. This is an unlisted pilot. Anyone with the address can open it. A pass covers one small program.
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

1. Open the page or offline file from the organizer in desktop Chrome or
   Edge. Connect the Kobo by USB, tap **Connect** and choose the whole
   **KOBOeReader** drive in the browser.
2. The model check makes no changes. You can
   [safely eject](https://help.kobo.com/hc/en-us/articles/360017765933-Eject-your-Kobo-eReader-when-connected-to-a-computer)
   and stop here. Only continue with a backup and your organizer present.
   If the option is missing, skip the test. Don't update the reader for it.

### If your reader has no custom menu

3. Read the warning, confirm you have a backup and choose **Set up
   temporary check**. Allow drive changes when asked. Everything needed
   is included in the page.
4. At **Let the Kobo restart**, safely eject and unplug. Do not turn off
   the reader during the update. Wait a minute on Home. Open NickelMenu
   and tap **Cobalt Check** once.
5. If the message says **Turn off and on**, dismiss it, power the Kobo
   completely off and on, then wait a minute. Sleep won't work. Check that
   NickelMenu has disappeared from Home.
6. Reconnect by USB, tap **Connect**, choose **Menu is gone — finish
   cleanup** on the computer and select the drive. At **USB cleanup
   complete**, safely eject and share only the result line if you wish,
   for example `CC1 370 PASS · firmware 4.38.23684 · stock`. Nothing is submitted automatically.

If there is no restart instruction, reconnect and use **Check status or
recover**. You may need **Start cleanup**, a full restart and one more
reconnection. If the original update is still pending, select **Cancel
temporary install**. If the menu remains after a full restart, stop and
contact the organizer.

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
The stock option requires one of the eight model pairs, a complete 4.x
firmware version starting at 4.6, no existing `.adds/nm` directory and no
detected pending update. This follows [NickelMenu's stated requirements](https://pgaskin.net/NickelMenu/).
The upstream project lists a narrower tested range of 4.20.14622 through
4.31.19086. The pilot does not certify each build. We inspected Kobo's
4.38.23684 images. Other builds are unverified. The probe checks the running
kernel independently before launching a child. A missing menu folder alone
cannot establish that the system is unmodified, so confirm with the owner.

The builder fetches the official [NickelMenu v0.6.0 release](https://github.com/pgaskin/NickelMenu/releases/tag/v0.6.0)
and its license. It verifies both digests and checks the two archive paths.
The generated file includes the unmodified binary archive and license.
No upstream source is copied into this repository. The page verifies
the same SHA-256 digest as the [CLI](../../crates/kobo-cli/src/menu.rs),
writes the archive last and checks its bytes on the drive. Only tapping
the menu item runs the diagnostic. Never install over another pending update.

After saving the result, the probe requests [NickelMenu's documented uninstall](https://pgaskin.net/NickelMenu/)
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

## What to record before expanding the pilot

Start with maintainers' spare devices. Keep one row per actual reader,
firmware and test build. Never collect the serial number, version file,
library or raw logs. Record the result line, computer OS, browser version
and these separate observations.

| Stage | Evidence to record |
| --- | --- |
| Before setup | Backup verified, normal startup, USB connection and a known book opening |
| Test | Menu appeared, check ran once, message and result agreed, any freeze or unexpected reboot |
| Recovery | If setup failed, exact step and whether cleanup resumed after reconnecting |
| After cleanup | USB test files gone, original menu state restored, two normal starts, same book and reading position available, USB working |

Stop new trials for that configuration on a hang, data change, missing
result or failed cleanup. Seek help before another write. A passing child
cannot rule out failure under memory pressure or during sleep. On lab
devices, separately verify system plugin removal and supervisor loss,
signed app launches, repeated use, suspend and resume, and the display
and touch checks in the [hardware plan](legacy-kobo.md). Never transfer a
pass between models or firmware builds.

## Reproduce the checks

From the repository root, use the ARM toolchain and test kernels in
[the legacy test procedure](legacy-kobo.md). Build `kobo-doctor` and
`legacy-isolation` first as described there. The packaging step prints
SHA-256 digests and writes the offline page, hosted page and probe to
`target/legacy-vm/`. The hosted variant reuses the installer styles and
runs the same inline script. It blocks network connections and requests
no indexing. Neither measure is access control.

```sh
python3 tools/legacy/build-check.py
npm install --prefix target/legacy-vm/kit-browser --no-audit --no-fund playwright-core@1.66.1
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/check.test.cjs
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/check.test.cjs --site
```

For an unlisted preview, build the Pages branch from the current stable
site and add only the generated `kobo-check/index.html` under `docs/`.
Use the existing Pages workflow. Compare the served file against the
build digest. Check the address again before inviting a group because
another Pages deployment replaces the whole site. Keep a copy of the
matching offline kit for anyone who needs to resume cleanup.

Add `--pilot target/legacy-vm/legacy-check` to each of the four control
kernel commands. Each guest uses eight synthetic version files, repeats
the run to verify that an earlier report survives, checks temporary
cleanup and refuses an out-of-scope revision. The guest uses the verified
documentation file beside the build to test removal requests. It checks
that a missing or mismatched receipt, shared menu or changed documentation
prevents those requests. The plugin itself never runs in QEMU.

The browser test opens the packaged file, compares the payload byte for
byte and runs the workflow in Chrome's private filesystem on an intercepted
local origin. It checks the embedded release against the CLI's pinned
digest and the expected archive members. The browser test simulates the
picker, permissions, update installation, report and uninstall flag
consumption. It never executes the third-party plugin. Real
drive selection, USB behavior, NickelMenu execution and stock Kobo kernels
still need physical checks. No Kobo firmware is in the kit.
