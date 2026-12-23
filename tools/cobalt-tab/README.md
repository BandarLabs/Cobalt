# Cobalt tab hardware trial

**Experimental and untested on physical readers.** The plugin loads inside the reader application. A crash during loading could require a factory reset and erase local data. Back up books, notes and other local data, charge the reader, and confirm you can recover it. Use a spare device. Do not change firmware for this test.

Standard Cobalt installations still require 4.x. These ZIPs are separate test builds. Extract one on the computer. Never copy a ZIP directly to the reader.

| Package | Eligible hardware | Action |
| --- | --- | --- |
| `cobalt-tab-5x-6x-diagnostic` | Clara BW N365 (391), Clara Colour N367 (393) or Libra Colour N428 (390) on the exact builds in `targets.inc` | Collect a read-only report from a temporary tab. |
| `cobalt-tab-5x-6x-trial` | Same nine combinations after a successful diagnostic | One attended session with the launcher and Books. Exit by synced reboot. |
| `cobalt-tab-4x-pilot` | N365 or N367 on the exact Qt 5 builds in `targets.inc` | Existing 4.x test path described below. |

The 5.x and 6.x builds exclude P365 and Tolino. No SSH setup, NickelMenu dependency, automatic boot, permanent tab, Store, PDF helper or desktop pairing is included. Test a small DRM-free EPUB already on the reader. The timer settings request 120 seconds idle and 300 seconds of inactivity at most. Remain present during the session.

## 1. Run the diagnostic first

1. Check the ZIP checksum against a trusted copy. Use Python 3.9 or newer. Open a terminal inside the extracted diagnostic folder. Connect the reader by USB. Substitute its actual volume path below.
2. Preview the detected target. Preview writes nothing. If a stock update is pending, stop and let it finish. Check the new version before any further test.

   ```sh
   python3 install.py /Volumes/KOBOeReader
   ```

3. For an attended test, repeat with `--install` and type the displayed confirmation. Eject safely, wait for the update and let the device restart. Never interrupt the updater.
4. Wait on Home (Books in sideloaded mode) for up to 45 seconds. Check every stock tab. Tap **Cobalt** once. Expect **Saved**. Check sleep, wake, USB and normal navigation. Restart normally and confirm that the extra tab has disappeared.
5. Connect over USB and move the entire `.adds/cobalt-tab` folder to the computer. Keep the original `report.json` and inspect it before sharing. It contains model prefix, firmware, display, input and service checks. No serial number, Wi-Fi credentials or bus address is required. No report is uploaded.

**Stop here** on a missing tab, Error, Invalid, abnormal reboot, stuck screen, missing report or surviving tab. Do not edit the report to pass a check. A diagnostic tells us how the device identifies itself. It cannot verify physical touch direction or screen refresh.

## 2. Attempt one launch

Use a clean test reader. The trial installer will refuse an existing Cobalt installation or recovery tree. Preserve it. Use the same device and firmware that produced the report. From the extracted **trial** folder, preview with the path to the saved diagnostic.

```sh
python3 install.py /Volumes/KOBOeReader --launch --report /path/to/report.json
```

Repeat with `--install` only after reviewing the target and backup. Safely eject, let the update finish and unplug USB. With Home stable, tap Cobalt once. **Starting** only means a detached process started. Expect the on-device untested firmware notice. Declining returns to stock. A preflight failure should leave the reader running. Collect `.adds/cobalt-tab/session.log` after reconnecting over USB. The presence of `attempted` consumes the trial, including a refusal.

On acceptance, check the four corners, frontlight, a full refresh, several page turns and return to the launcher. On Libra Colour also check both page buttons, portrait orientation in each hand and that Notebooks still works after returning to the reader. Verify the session stays alive past 90 seconds, then exit. Expect a reboot to the ordinary Home screen, working USB, normal Wi-Fi and unchanged books. Do not connect a computer during takeover. Kernel suspend, swap, automatic updates, cable networking and developer control are disabled for the trial.

## Recovery and evidence

The plugin attempts to unlink itself before adding the tab. This cannot cover a failure before startup runs. If the archive has not been applied, cancel only the confirmed pilot's `.kobo/Kobo.tgz` on a mounted volume. Never remove an unrelated update. After normal restart, archive the test-created `.adds/cobalt-tab` and, for a launch trial, the test-created `.adds/cobalt` on the computer. Preserve any notes and logs. Do not delete existing installations. Stop on any boot anomaly.

Record the package SHA-256, model, product code, firmware, report, log, observed touch direction, screen restoration, reboot and USB results for each reader. Test recovery from a terminated child, low power, sleep transitions and stock updates separately before widening access. A successful run on one build covers only that combination.

## Existing 4.x pilot

The normal web and CLI installers need no changes. The separate Qt 5 test installer reuses NickelMenu if present. It preserves existing entries. A new menu entry requires Cobalt to be installed and persists in `.adds/nm/cobalt`. Remove only the entry this test added. Use `--alongside` with NickelMenu to try the temporary dedicated tab. Without NickelMenu the tab is the default. For a launch test on 4.x, install Cobalt first, run the diagnostic, verify removal on restart and move its folder off the device. Use `--launch` to start the existing installation.

## Building and checking

The standalone script uses pinned Qt SDKs, a Linux arm64 Docker environment, the Rust ARM musl target and an ARM C compiler. Qt 6 Widgets and Test are needed on the desktop. From the source root run the following.

```sh
tools/cobalt-tab/build.sh 6 trial
tools/cobalt-tab/build.sh 5
cmake -S tools/cobalt-tab -B target/tab-native
cmake --build target/tab-native
ctest --test-dir target/tab-native --output-on-failure
python3 -m unittest discover -s tools/cobalt-tab
python3 tools/cobalt-tab/check-packages.py
cargo test --locked -p kobo-hal -p kobod --features kobod/qt6-pilot
cargo test --locked -p kobo-profile -p kobo-hal -p kobod --features kobod/device-write
```

Output goes to `target/cobalt-tab`. The ARM build directory is separate from the normal release artifacts. The diagnostic contains no launcher. The trial binds all three programs to SHA-256 digests in the plugin. Checksums detect changed copies, so obtain the ZIP and checksum from a trusted source.
