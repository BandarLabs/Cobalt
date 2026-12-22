# Cobalt Check for older Kobos

This is a private, assisted pilot. Start with one backed-up spare original
Aura H2O (N250, 370) and one Glo HD (N437, 371). These cover the two kernel
families. Keep the full Cobalt installer blocked. A passing check only
covers one small program on one reader.

## Invitation for community volunteers

> Do you have a spare original Kobo Aura H2O or Glo HD? We're checking
> whether Cobalt can run apps on older Kobos. You can help by plugging your
> reader into a computer and opening one offline file in Chrome or Edge.
> The model check makes no changes. Please share only the model name and
> three-digit model number. Don't post your serial number or a settings photo.
>
> If you already use NickelMenu and have a backup, we're also looking for
> people to try a short test with us present. It runs with administrator
> access and could freeze your Kobo or cause data loss. Please skip this
> part on your everyday reader. You don't need to install NickelMenu or
> Cobalt to help.

## Walkthrough

1. Get **Cobalt-Check.html** directly from the project maintainer. Save it
   on the computer and open it in desktop Chrome or Edge. You can disconnect
   from the internet. Keep the page open.
2. Connect your Kobo by USB. Tap **Connect**. On the computer click
   **Choose Kobo drive** and select the whole **KOBOeReader** drive.
   If you see **Model check complete**, you're done. Share the model if
   you wish and [safely eject the reader](https://help.kobo.com/hc/en-us/articles/360017765933-Eject-your-Kobo-eReader-when-connected-to-a-computer).
3. Only continue with the organizer on a backed-up spare where NickelMenu
   already works. Read the warning, tick the box and choose **Add temporary
   check**. Allow changes when asked. Wait for **Ready to test**.
4. Safely eject and unplug. From Home open NickelMenu and tap **Cobalt
   Check** once. Wait for the message and close it. If there's no item
   or you see an error, skip straight to the next step.
5. Reconnect, tap **Connect**, then **Choose drive again**. Click **Remove
   temporary check**, allow changes and wait for **Check removed**. Safely
   eject. The result stays on screen. Copy only the short line, for
   example `CC1 370 PASS`, to the organizer. If there's no result, say
   what you saw. Nothing is submitted automatically.

If you close the page, open the same file again and choose the drive to
resume. If the reader freezes, the page flags a file conflict or removal
fails, stop and contact the organizer. Don't keep retrying or factory
reset the reader.

## Organizer notes

Verify the file and test removal on maintainers' hardware before expanding
the pilot. Avoid public mirrors of a program that runs as root. A checksum
inside the page detects accidental changes to its embedded executable.
It cannot authenticate a copy of the page someone else sends you.

The page uses the [browser directory picker](https://developer.mozilla.org/en-US/docs/Web/API/Window/showDirectoryPicker)
and the documented [NickelMenu configuration format](https://github.com/pgaskin/NickelMenu/blob/master/res/doc).
It reads the model from `.kobo/version`. The write option also needs
4.x firmware, the NickelMenu documentation marker and no pending
`KoboRoot.tgz` or menu uninstall. A marker alone cannot confirm a working
menu. Only proceed if the owner already uses it. The page never installs
NickelMenu, enables SSH, modifies a boot script or downloads a package.

On a partial write, inspect these paths with the owner. Remove only files
confirmed to belong to this build, starting with the menu entry. Leave
anything else alone.

| Path on KOBOeReader | Contents |
| --- | --- |
| `.adds/nm/cobalt-check-1` | One menu item with a nine-second timeout |
| `.adds/cobalt-check-1/probe` | Exact stripped ARM executable from the build |
| `.adds/cobalt-check-1/result.txt` | One line with kit version, product number and outcome |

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
npm install --prefix target/legacy-vm/kit-browser --no-audit --no-fund playwright-core@1.66.1
NODE_PATH="$PWD/target/legacy-vm/kit-browser/node_modules" CHROME="/path/to/chrome" node tools/legacy/check.test.cjs
```

Add `--pilot target/legacy-vm/legacy-check` to each of the four control
kernel commands. Each guest uses eight synthetic version files, repeats
the run to verify that an earlier report survives, checks temporary
cleanup and refuses an out-of-scope revision.

The browser test opens the packaged file, compares the payload byte for
byte and runs the workflow in Chrome's private filesystem on an intercepted
local origin. It simulates the picker, permissions and report file. Real
drive selection, USB behavior, NickelMenu execution and stock Kobo kernels
still need physical checks. No Kobo firmware is in the kit.
