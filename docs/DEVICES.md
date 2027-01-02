# Working against a real reader

Getting Cobalt onto a device, talking to it over Wi-Fi, keeping it awake long
enough to work, and the attended tests that are allowed to write to the panel.
Part of [Cobalt](../README.md).

## Device support matrix

The devices below are the ones somebody has physically tested, on the firmware
named. Cobalt also runs on Kobos that are not listed. It says so first: a reader
outside this table, or on a firmware branch that is not listed, is shown what
has not been tested about it and asked whether to continue or go back. Nothing
on this page is a claim about hardware that is not on it.

A firmware entry covers its release branch. `4.45.23697` means every `4.45.x`
build is taken without asking, because Kobo's third component is a build number
shared across a whole release wave rather than anything about one model: 23697
shipped as `4.38.23697` on three of the devices below and as `4.45.23697` on two
others. A branch that is not listed still runs, behind the notice.

| Device | Exact tested identity | Evidence status | Installation status |
|---|---|---|---|
| Kobo Clara 2E | N506, code 386, firmware 4.38.23828, kernel 4.1.15 | Read-only doctor match complete. The measured device tree, framebuffer geometry, and pixel layout match Clara HD; the digitiser is instead a FocalTech fts_ts whose ranges span the full 1448 by 1072 panel. Touch transform measured on the owner's device from four corner taps, each decoded into the corner tapped. Owner-attended display stages `DISPLAY_ONLY_GC16`, `REVERSIBLE_PIXELS_GC16`, and `SCREEN_SNAPSHOT_RESTORE` pass; Cobalt launches, runs, and exits cleanly on the owner's device. Evidence on [PR #312](https://github.com/BandarLabs/Cobalt/pull/312) | Supported |
| Kobo Clara BW | N365, code 391, firmware 4.45.23697, kernel 4.9.77 | Read-only probe and owner-attended display, touch, exit, and recovery tests complete | Fully tested |
| Tolino Shine 5 (Kobo Clara BW conversion) | T302, code 391, firmware 4.45.23697, kernel 4.9.77 | Doctor matches Clara BW 391 hardware and software fields; owner-attended display, touch, power-button handback, exit, recovery, and Wi-Fi tests captured for maintainer review. Evidence on [issue #292](https://github.com/BandarLabs/Cobalt/issues/292) and [PR #293](https://github.com/BandarLabs/Cobalt/pull/293) | Read-only profile pending review |
| Kobo Clara BW (2025 refresh) | P365, code 395, firmware 4.45.23697, kernel 4.9.77 | Read-only doctor matches the N365 panel, touch controller and ranges, firmware, and kernel exactly; write evidence inherited from the same official Clara BW product | Supported |
| Kobo Clara Colour | N367, code 393, firmware 4.45.23697, kernel 4.9.77 | Read-only doctor match and owner-attended Cobalt launcher and application testing complete on the physical device. The measured framebuffer geometry, HWTCON interface, and touch controller match Clara BW; the device instead has a Kaleido 3 panel and dual-core MT8113T. Evidence and screenshots on [issue #30](https://github.com/BandarLabs/Cobalt/issues/30) and [PR #38](https://github.com/BandarLabs/Cobalt/pull/38) | Fully tested |
| Kobo Clara HD | N249, code 376, firmware 4.38.23684 or 4.38.23697, kernel 4.1.15-00136-g12655eaaef89 | Read-only probe and owner-attended display, touch, exit, sandbox, and recovery tests complete | Fully tested |
| Kobo Elipsa 2E | N605, code 389, firmware 4.38.23697, kernel 4.9.77 | Read-only probe and owner-attended display, touch, exit, suspend/resume, and recovery tests complete | Fully tested |
| Kobo Libra 2 | N418, code 388, firmware 4.38.23697, kernel 4.1.15-00868-g58a2758be07 | Read-only probe and owner-attended display, touch, page-button, exit, and recovery tests complete | Fully tested |
| Kobo Libra Colour | N428, code 390, firmware 4.45.23697, kernel 4.9.77 | Read-only probe, measured touch transform, all four bounded display stages, wait timing, guardian restoration, an end-to-end tap, page-button presses (upper 193 pages back, lower 194 forward, the Libra 2's mapping), and a clean stock-reader restart with no watchdog reset all complete on the owner's device. Evidence on [issue #28](https://github.com/BandarLabs/Cobalt/issues/28) and [PR #49](https://github.com/BandarLabs/Cobalt/pull/49). Colour path and suspend/resume not exercised | Fully tested |
| Kobo Libra Colour | N428, code 390, firmware 4.46.23836, kernel 4.9.77 | Read-only doctor and physical touch match; all four bounded display stages, wait timing, guardian restoration, and a launcher hand-back test complete. Page buttons, colour path, and suspend/resume remain untested | Fully tested |
| Kobo Libra H2O | N873, code 384, firmware 4.38.23697, kernel 4.1.15-00417-g0c800cffe1f9 | Read-only doctor match, measured touch transform across both verified rotations, all five bounded display stages, wait timing, guardian restoration, and a clean stock-reader restart with no kernel reset all complete on the owner's device. Evidence on [issue #184](https://github.com/BandarLabs/Cobalt/issues/184) and [PR #185](https://github.com/BandarLabs/Cobalt/pull/185) | Fully tested |
| Kobo Nia | N306, code 382, firmware 4.38.23684, kernel 4.1.15-00463-g38afd5cea756 | Read-only doctor match, a measured touch, and owner footage of the launcher and apps running on the physical device ([PR #45](https://github.com/BandarLabs/Cobalt/pull/45)). The measured unit is `PCB='E60U20'`, `PCB_REV=0x10`, `PCB_LVL='A'`, `PMIC='RC5T619'`, `FL_PWM='LM3630x1a'`. Sandbox results and refresh timing with the completion wait bypassed are not yet recorded. A BD71828 revision ships under the same device code and is unmeasured | Supported (owner video) |

`Read-only doctor match complete` means the profile describes the observed
identity, framebuffer, and touch ranges. It does not prove the physical touch
direction, panel refresh behavior, or recovery after Cobalt takes ownership of
the device. Those claims require owner-attended hardware runs; simulator and
fixture results are not substitutes.

Firmware branches not listed here have not been reviewed on that model, and
neither have devices missing from the table. Both still start, after the owner
has been told what is untested and has agreed. `kobo setup` installs on them
too, and says what is untested before asking to continue. Apart from the
display families listed under *Which families* below, setup requires 4.x
firmware so the Kobo menu can start Cobalt. What that notice cannot
do is turn either into tested hardware: adding a row still takes a read-only
probe and the applicable attended evidence.

### Forma candidate for testing

The Kobo Forma N782 (product 377) has a candidate profile for firmware
4.38.23828, kernel `4.1.15-00287-gc98fdced63d6`. Start in portrait with the
page buttons on the right (rotation 3). The [owner's report](https://github.com/BandarLabs/Cobalt/issues/305)
records taps at three corners and two snapshot restore timeouts followed by
three passes after a reboot. The cause is still unknown. The 32 GB model
(product 380) has no measured profile.

If the only hardware check that fails on the 377 is a different kernel
release, Cobalt uses a fresh probe and asks for touch calibration when needed.
It does not apply the recorded touch mapping to that kernel. The strict
kernel check still applies to approved profiles and attended display tests.

Keep the candidate under review until a tester repeats the display stages
after a cold boot and after extended use, records the wait times and kernel
log, and checks guardian recovery. Check all four corners, an app tap, both
page buttons, the light and Wi-Fi. On exit Cobalt deliberately reboots.
Verify the stock reader returns and stays up through three launch and exit
cycles. Stop on another timeout or unexpected restart.

### Aura Edition 2 and Aura H2O Edition 2 trials

Both models remain experimental. Setup requires the seventh character of
the serial number to be `2` and the product ID at the end of `.kobo/version`
to match the v2 board below. A `0` means v1. Missing or conflicting details
block installation. USB removal remains available.

| Reader | Model | v2 product ID | Density | Unsupported v1 ID |
|---|---|---|---|---|
| Kobo Aura Edition 2 | N236 | 379 | 212 ppi | 375 |
| Kobo Aura H2O Edition 2 | N867 | 378 | 265 ppi | 374 |

Kobo's 4.38.23852 firmware identifies both v2 boards as i.MX6SLL. Neither
has an owner-tested Cobalt profile. The reader must report the expected
32-bit display driver. Cobalt reads its geometry and input ranges at launch.
Tap both dots when prompted, then check all four corners and the exit and
recovery steps below. Stop if a tap is mirrored or the screen stops updating.

### Returning to the Kobo menu during a trial

Readers that previously accepted the general untested-device notice will
show the new trial warning once per product and firmware branch.

On a Forma or either Aura v2, press the power button once to leave calibration
or the experimental support screen. Exiting Cobalt reboots into Kobo's reader.
If Cobalt freezes after installation, [hold the power button for at least
10 seconds](https://help.kobo.com/hc/en-us/articles/360017605134-Fix-common-Kobo-eReader-problems)
to turn the reader off. Release it, then turn the reader back on normally.
Leave the reader connected to power and let any firmware update finish before
trying this. No factory reset is needed.

To remove Cobalt, connect the reader over USB and choose **Remove Cobalt**
in the Mac app or run `kobo setup --undo`. If touch calibration was wrong,
see the instructions below for clearing it before another trial.

### Elipsa 2E portrait orientations

The N605 profile accepts both portrait launch poses, framebuffer rotations 1
and 3. Rotation 1 remains the reference for the measured touch transform;
rotation 3 composes it with a half-turn. The model, firmware, framebuffer and
touch identity checks remain unchanged, and landscape rotations 0 and 2 are
still rejected. See [issue #89](https://github.com/BandarLabs/Cobalt/issues/89).

The pose is resolved when a Cobalt session starts. To change portrait
orientation, return to the Kobo reader, rotate the device there, and launch
Cobalt again. This change does not add live autorotation within a session.

See the [N605 acceptance record](testing/elipsa-rotation-89/README.md) for
attended results in both portrait poses and device framebuffer captures.

## Models without a profile

Every row above is a reader somebody held while Cobalt ran on it. A Kobo that
is not in the table still runs, on a profile built from what it reports about
itself, provided its display driver is one Cobalt speaks. This section says
which readers that covers, what such a session needs, and what a volunteer can
check to move a model into the table.

### Which families

| Family | Display driver | Examples | Status |
|---|---|---|---|
| MediaTek MT8110 / MT8113 | HWTCON | Clara BW, Clara Colour, Libra Colour, Elipsa 2E | Measured profiles above; other models in the family run provisionally |
| i.MX6SLL | EPDC v2, 32-bit pixels | Clara HD, Libra H2O, Libra 2, Forma, Clara 2E, both Aura Edition 2 v2 models | Forma 377 is a candidate. Forma 380 and both Aura v2 models run provisionally. The others have measured profiles |
| i.MX6ULL | EPDC v2, 32-bit pixels | Nia | Measured on one board revision |
| Allwinner | sunxi display engine | Elipsa, Sage | Not supported yet |
| i.MX50 and i.MX6SL | EPDC v1, 16-bit pixels | Most readers released before the Clara HD | Not supported yet |

The last two families are refused with a message that says the model is not
supported yet and why. `kobo setup` refuses them before installing anything,
going by the product id at the end of the reader's `.kobo/version` file, and
the reader refuses them again at launch, before it is stopped, in case Cobalt
reached it some other way. Their display
drivers take a different update request from the ones Cobalt sends, and a
request the driver misreads is not an error anything can catch, so neither is
attempted.

### Provisional support

A reader with no profile gets one derived from its own probe: framebuffer
geometry and pixel layout, the touch controller and its ranges, the firmware
and kernel. The two Aura v2 models use the densities above. Other readers
borrow the density of a profile with the same resolution or use 300 ppi. Two things cannot be derived and are handled
on the device:

- **How the digitiser is mounted.** Before the first real screen the reader
  shows "Touch the dot" with one dot near the top-left corner, then one near
  the top-right. From the two taps Cobalt works out whether the touch axes are
  swapped and whether each is mirrored, and remembers the answer in
  `.adds/cobalt/state/touch-calibration` for that reader, controller and pose.
  The dots share an edge on purpose: two dots at opposite corners cannot tell
  swapped axes from unswapped ones. Missing three times, leaving the dots for
  two minutes, or pressing the power button hands the reader back. A measured
  profile's transform is never replaced by a calibration. To calibrate again,
  delete that file.
- **Whether the owner wants to run untested.** After calibration the reader
  says it has not been tested and asks before continuing, as before.

The touch panel is found by what it reports rather than by name: a node with
multi-touch position axes, or with `ABS_X`, `ABS_Y` and `BTN_TOUCH` for a
single-touch controller. Nodes named for buttons, the power key or the cover
are skipped. Controllers that send no tracking id, single-touch controllers,
and controllers that never send a tracking id of -1 all decode.

On i.MX readers three more differences apply:

- On a reader with no profile, the front light is driven through
  `mxc_msp430.0` where it exists, and the warmth control
  (`lm3630a_led/color`, which runs the other way on these readers) is never
  written. Whatever brightness the reader had is put back on exit. The
  measured Clara HD, Libra H2O and Libra 2 keep the control they were tested
  with until someone confirms the new one on each of them and changes the
  profile's `front_light` field.
- The sleep cover is read on key 59 as well as key 35.
- Some boards hold the wait for a panel update for about five seconds after the
  update has finished. Cobalt stops waiting after two seconds and writes
  `refresh: the panel had not confirmed update ...` to standard error, which
  `start.sh` captures.

The button node may be called `ntx_event0` on older kernels instead of
`gpio-keys`. Cobalt falls back to that name, but no reader with it has been
tested.

### Volunteer checklist

Run these on the reader and note the model, serial prefix (the first four
characters) and firmware. Start the session with `KOBO_BLACKBOX=1` so
`kobo logs` has something to show.

Every family:

1. `kobo doctor --device <address>` and keep the whole output. It is what a
   new profile row is written from.
2. Launch Cobalt. Tap both dots when asked. The log should say
   `touch: calibrated as ...`.
3. Tap near each of the four corners of the launcher and check that each tap
   lands where your finger was, not mirrored or rotated.
4. If the reader has page keys, open a book and press each one. Each should
   turn the page the way the key points.
5. Close and open the sleep cover, if you have one, and check the session
   notices.
6. Change the brightness from Cobalt. The light should change visibly. Exit,
   and check the brightness and the warmth are exactly what the Kobo had
   before.
7. With Wi-Fi on before launch, exit and check Wi-Fi is still connected in the
   Kobo reader.
8. Launch and exit three times in a row. After each planned reboot, check
   that the Kobo menu returns and the reader stays up.

i.MX readers (Clara HD, Forma, Libra H2O, Libra 2, Clara 2E, Nia, both Aura v2 models):

- Watch for screens that take about five seconds to settle, and note whether
  the stall line above appears in the captured standard error.
- Check warmth by eye after exit, not only brightness. Warmth that moved is a
  bug.

MediaTek readers:

- Run the whole list once off the charger. Some faults in the hand-back only
  show on battery.

## Connecting a device

The reader has to be on the same wireless network as the machine you work from.
Join it on the device the ordinary way (the top bar, the Wi-Fi icon, then the
network) and know that the radio goes down every time the reader sleeps.
Nothing on a stock Kobo keeps Wi-Fi up through a suspend, so this is not a
setting somebody forgot to turn on.

Two things follow from that, and between them they account for very nearly
every occasion this project has failed to reach a device.

The first is that the address changes. It comes from DHCP on every
reconnection, so the one that worked this morning is somebody's laptop by the
afternoon, and the reader never mentions it. `kobo devices` is the answer:

```sh
kobo devices                       # this machine's own /24
kobo devices --subnet 192.168.1    # when this machine has more than one route
```

It completes a TCP handshake on port 22 across the subnet, opens a shell on
whatever answered, and reads four files. Everything it does is read-only.

```
192.168.1.15  N365 · firmware 4.45.23697 · Cobalt 0.1.0
2 other host(s) answered on port 22
```

Hosts that turn out not to be readers are counted rather than listed. A tool
asked where an e-reader went should not reply with an inventory of the network
it was asked on.

The second is that a device stops answering a few minutes after anyone stops
touching it. Cobalt itself does not mind: it sleeps in place and wakes back into
itself, and whatever the computer sends waits until the reader answers. For
working on a reader without touching it, two reversible settings hold it open:

```sh
kobo session --device <address> --wifi-always-on on
kobo session --device <address> --keep-awake on
```

`--wifi-always-on` writes the reader's own developer setting, which the Kobo
reader reads at startup, so there it applies from the next reader restart.
Cobalt reads it at each sleep, so inside Cobalt it applies at once. It costs
battery, and it stays until the owner turns it off; `kobo setup` no longer turns
it on. `--keep-awake` takes a
two-minute kernel wake-lock lease. It expires without renewal and clears on
reboot; the Wi-Fi setting persists until restored. Neither is sufficient on its
own on this firmware. *Keeping a device reachable while
developing*, below, explains what actually stops the suspend and how it was
measured.

### The two ways to install

Over USB, which needs no SSH and is what an owner does:

```sh
cargo run -p kobo-cli -- package     # target/KoboRoot.tgz
```

Charge the device, copy the file to `.kobo/KoboRoot.tgz`, eject, and the reader
installs it at the next boot with its own installer. Charging first is not
politeness: that installer is gated on battery level and fails silently, so an
install that appears to do nothing usually means a flat battery. This path is
described in full under *Installing on a device*.

Over Wi-Fi, which needs SSH already working on the device and installs with no
reboot at all:

```sh
kobo deploy --device <address>
kobo deploy --device <address> --package target/KoboRoot.tgz
```

There is no reboot because there is nothing to reboot for. `/mnt/onboard` is
mounted without `noexec`, so an install is a folder of files arriving on the
book partition, and the vendor installer, the part that needs a reboot and a
charged battery, is not involved. `deploy` builds the same archive `package`
builds, sends it through the stdin-only shell channel as base64, and the device
compares the SHA-256 of what arrived against the SHA-256 of what was sent
before it extracts anything.

It refuses more than it does. An archive containing any path outside
`.adds/cobalt` is refused here before it is sent and again on the device from
the bytes that actually arrived, because that half runs as root. A package
given with `--package` is read back and checked exactly as `kobo inspect` reads
it, so an archive nobody has looked inside is never uploaded. And a running
Cobalt session is refused rather than worked around, since the files being
replaced are the ones it is executing.

Neither path starts anything. Run `.adds/cobalt/start.sh` on the reader, or add
the single NickelMenu line the packaged `README.txt` gives you.

**A stock device cannot launch either of those, and this is the prerequisite
rather than a footnote.** Running `start.sh` needs a shell, and the NickelMenu
line needs NickelMenu; Cobalt installs neither, because writing to
the root filesystem is the one thing the packaging promises never to do.

`kobo setup` is the answer, and it needs nothing on the device beforehand:

```
kobo setup            # with the reader connected by USB and showing 'Connected'
```

It finds the mounted reader, copies Cobalt into `.adds/cobalt`, reads every
file back to prove it arrived intact, adds a
**Cobalt** entry to the reader's own menu, turns on the firmware's SSH server
with this computer's key as the only way in, and ejects. Then it waits for the
reader to come back on Wi-Fi and saves it, so every companion command after
that needs no `--device` and no separate `kobo pair`.

SSH is on by default because every app set up from a computer needs it, and
leaving it off sent owners back to the cable for a second run. `kobo setup
--no-ssh` leaves the server off for a reader that will only be used on its
own; the older `--enable-ssh` is still accepted and changes nothing.

How the reader is reached, and who else can reach it:

- Setup creates or reuses the dedicated `~/.ssh/kobo_cobalt` key (Ed25519, no
  passphrase, never used for anything else) and stages only its public half,
  in the one `KoboRoot.tgz` the firmware extracts at the next restart. It
  becomes root's `authorized_keys`. The private key never leaves the computer.
- Every `kobo` command connects with `BatchMode=yes`, `IdentitiesOnly=yes` and
  that key, so it never offers or asks for a password.
- The firmware's own server is not key-only. Its `sshd_config` permits root
  login by password, including an empty one, and some firmware clears root's
  password at boot. So when setup sees the reader come back, it closes
  password login for root over a connection that may authenticate by the key
  and nothing else: it appends a marked `Match User root` block to
  `sshd_config` with `PasswordAuthentication no` and
  `KbdInteractiveAuthentication no`, checks it with `sshd -t` and `sshd -T`,
  reloads the server, and keeps the change only when a second, fresh key
  login gets in. If that second login never arrives, the reader puts the old
  file back by itself after five minutes, so a key that does not work cannot
  lock anyone out. The second line closes question-and-answer login, which is
  a password by another name on a server built with PAM. A server that does
  not accept it gets the first line alone, and a reader set up before the
  second line existed is given it the next time `kobo setup` runs.
- The runtime writes the same block from the reader, before it puts the
  reader on a tailnet, when root can still log in with a password and a key
  is already there. A reader set up before setup closed the door is in that
  state, and so is one whose server file went back to stock. It cannot log
  in to itself to prove the change, so it proves it another way: the server
  checks the new file before it replaces the old one, the server asked
  afterwards must say root gets nothing by typing, and the listening server
  must be seen to start again, because a running server enforces what it
  read when it started and not the file. Any of those failing puts the file
  back. With no key on the reader it changes nothing.
- `--no-key` skips the key and therefore the hardening, because without this
  computer's key there is no proof a key works. That leaves the firmware's
  password login as it shipped.
- The archive also carries the firmware's empty first-login marker,
  `/.login_pass_set`. Without it some firmware (a Libra Colour on 4.45)
  runs an interactive `passwd` on the first login, which swallows the script a
  computer command sends.

The restart is the one step that has to happen on the reader: its SSH server
only starts at boot, and nothing on this side can press the power button, so
the command asks for it and then watches the network. The reader is
recognised by the serial the USB volume gave: an address that was not answering on port 22 before the wait, and now answers, is asked who it
is over the same read-only identity script every other command uses, and only
the serial that was on the cable counts. Another Kobo waking on the same
network is passed over and named at the end, never saved in its place. An
address that accepts a connection but cannot answer yet is asked again next
round, because a booting reader does exactly that.

The reader is saved exactly as `kobo pair` saves one: under the name `kobo`,
or the first free `kobo-N`, or the name it already had when setup is run again
to update Cobalt. `kobo pair NAME` renames it, and saves a reader prepared
from another computer.

Change alone was not enough to recognise the reader. A laptop waking from sleep
mid-wait was reported as the reader, and a confident wrong address is worse
than none. The obvious second test was the SSH banner, and it was wrong: this
firmware runs **OpenSSH** rather than Dropbear, so a banner check rejected the
very device it was written to find.

`--no-wait` skips the wait (save the reader later with `kobo pair`) and
`--no-menu` skips the menu entry.
`kobo setup --undo` removes the managed trees, stable launcher, and exact
Cobalt NickelMenu entry. It preserves owner folders under
`.adds/cobalt.recovery.N` and reports any `.adds/cobalt.unusable[.N]`
quarantine for inspection rather than silently deleting recoverable data.
`kobo setup --dry-run` prints what it would do without touching anything,
including for `--undo`, which is what `--undo --dry-run` means.

Setup leaves the reader's own Wi-Fi and sleep settings as the owner has them.
Until December 2026 it turned on `DeveloperSettings/ForceWifiOn` and set
`PowerOptions/AutoSleepMinutes=90`, so a reader put down after setup stayed on
the network. Cobalt now sleeps in place and wakes back into itself, and what the
computer sends waits in a queue until the reader answers, so that battery was
being spent for nothing.

Those older setups kept the owner's original values in
`.adds/cobalt/state/setup-settings-v1.json` before changing anything. Each key
still at the value setup applied is put back, or removed where it was absent
before, and the record is then deleted. Three things do this: the next `kobo
setup`, `kobo setup --undo`, and the runtime at the start of its next session,
which is what reaches the readers that update over the air and never meet setup
again. The runtime does it while the Kobo reader is stopped, since the Kobo
reader reads the file only when it next starts. A record it cannot read, or a
key written twice, changes nothing and is logged.

An owner who wants the reader always reachable turns it on with
[`kobo session --wifi-always-on on`](#keeping-a-device-reachable-while-developing)
or from the Mac app. Either one deletes the record in the same step, so that
choice is never put back.

The SSH server is the part worth explaining, because it is not ours. Recent
firmware ships one, switched off, gated on the name of a file on the book
partition: `.kobo/ssh-disabled`. Renaming it to `ssh-enabled` is the firmware's
documented mechanism, and the file says so in its own text. Renaming it back
is the whole of the uninstall. This was found on a factory-reset Clara BW
running 4.45, and it replaces the worse answer that came before it:
`EnableDebugServices=true`, which brings up telnet and FTP as root **with no
password at all** and still does not give you `kobo deploy`.

> [!NOTE]
> Which firmware first shipped the toggle may depend on the model: a Libra 2 on 4.38 ships `.kobo/ssh-disabled`, and renaming it brings up a working OpenSSH. If your firmware lacks the toggle, install an SSH server yourself and copy your public key (`~/.ssh/kobo_cobalt.pub`) into root's `authorized_keys`. On readers whose `/etc/passwd` gives root a home of `/`, such as the i.MX6 models, that is `/.ssh/authorized_keys`, not `/root/.ssh/`.

### Why Cobalt itself is not a `KoboRoot.tgz`

The ordinary way to install anything on a Kobo is to drop a `KoboRoot.tgz` into
`.kobo/`, which the firmware unpacks **as root, at `/`, at the next boot**. It
is also the one mechanism on the device that can leave it unbootable, because
nothing checks the paths inside before extracting them over the running system.

So normal `kobo setup` does not use that route. It copies the versioned files
straight into `.adds/cobalt` and the stable sibling
`.adds/cobalt-launch.sh`, which the reader never elevates. The cost is that a
folder copy does not trigger the firmware's update-and-restart, so the reader
has to be restarted by hand once for the SSH server to start.

`kobo package` still builds a `KoboRoot.tgz` for owners who want the usual
route. `kobo inspect` proves that its only member outside `.adds/cobalt` is the
first, exact, executable `.adds/cobalt-launch.sh`. With `--folder OUTPUT`, the
output is explicitly volume-relative: copy `OUTPUT/.adds` to the root of the
mounted Kobo volume. It contains both `.adds/cobalt-launch.sh` and the complete
`.adds/cobalt/...` tree.

### The one archive setup does stage, and what is checked first

There is exactly one exception, and it is the menu entry. A way into Cobalt from
the reader's own home screen means running code inside `nickel`, and nothing on
the book partition can do that. `kobo setup` therefore stages
[NickelMenu](https://pgaskin.net/NickelMenu), pinned to one release, downloaded
over HTTPS and checked against a recorded SHA-256, so the transport does not have
to be trusted, and writes a single entry beside it:

```
menu_item :main :Cobalt :cmd_spawn :quiet:/mnt/onboard/.adds/cobalt-launch.sh
```

`--no-menu` skips all of it.

Two things make this acceptable rather than a hole in the rule above.

The first is NickelMenu's own failsafe, which is the reason it is worth using at
all rather than reimplementing. It moves its plugin aside *before* it hooks
anything and only puts it back some seconds after a successful start, so a
reader that crashes while hooking comes up at the next boot with nothing to
load. It cannot boot-loop, which is the failure that makes `KoboRoot.tgz`
frightening in the first place.

The second is ours. The firmware extracts the archive as root without looking
inside it, so `kobo setup` looks: it lists the members and **refuses to write
any archive** that is not exactly NickelMenu's two paths,
`./usr/local/Kobo/imageformats/libnm.so` and `./mnt/onboard/.adds/nm/doc`. An
archive naming `./etc/init.d/rcS` is the one that ends a device, and it is
refused by name. It also refuses to overwrite an archive some other mod has
already staged, since `.kobo/KoboRoot.tgz` is a single shared slot.

`kobo setup --undo` takes the exact Cobalt entry away from either its dedicated
configuration or the shared `.adds/nm/menu`. If the reader has not restarted
yet it simply takes the staged archive back, and nothing was ever installed. If
it has, it writes NickelMenu's own uninstall flag, unless another mod still has
a configuration file beside ours, in which case the plugin stays and only the
Cobalt entry goes, because it is shared.

The entry starts Cobalt **on demand**, and not at boot. `kobod` has
one mode and it is to stop `nickel` and take the panel, so starting it at boot
would leave a device with no stock reader on it, and would spend the safety net
every risky thing in this project leans on, which is that restarting always
comes back to stock.

#### Why not implement the menu ourselves

The home screen is Qt, drawn by a stripped 24 MB `libnickel.so.1.0.0`. A menu
entry means a shared library that Qt will load into that process, resolving
mangled C++ symbols out of a proprietary binary and rewriting the GOT entry
behind one of them under `mprotect`. None of that can be Rust in any useful
sense, and all of it is `unsafe`, which this workspace confines to `kobo-abi`.
It would be NickelMenu again, without NickelMenu's failsafe. The four symbols it
depends on were checked against this device's firmware (4.45) and are all
present.

### When it will not answer

Every command that fails to reach a device prints the same four causes, in the
order they actually happen: the reader is asleep and its radio is off; Wi-Fi is
off while it is awake; its address has changed; or nothing is listening on port
22. The first is more common than the other three together, and the fix is the
power button.

The last one is worth stating plainly. **Cobalt does not install an SSH server.**
It enables the one the firmware already ships, as part of `kobo setup` unless
`--no-ssh` is given, and closes its password login so only this computer's
key gets in. Nothing the platform does on the reader involves SSH; it is only
how a computer reaches the device.

A saved reader that does not answer gets a minute: the command says
`Wake "kobo" (press power) and check Wi-Fi in Cobalt Settings.`, keeps looking,
and carries on as soon as the reader is back.

## Talking to a device

```sh
kobo doctor  --device <address>              # read-only identity probe
kobo session --device <address> --status     # power and network state
kobo logs    --device <address>              # follow the runtime trace
kobo logs    --device <address> --dump -t 50 # the last 50 lines, then exit
kobo logs    --device <address> --clear      # empty it before a test run
kobo shell   --device <address> dmesg | tail # run one command and read it back
kobo shell   --device <address>              # or open a session on the reader
```

`kobo shell` exists because the obvious spelling does not work. Running
`ssh root@<address> 'uname -a'` returns nothing at all on this firmware: the
login shell ignores the command it was handed, so the command has to arrive on
standard input with the terminal turned off instead. Every other verb here has
always done that internally, and there was simply no way to ask for it, so
everybody who tried the obvious thing concluded the reader was broken.

The words after the address are joined with spaces and sent as one line of
shell, the way `ssh` and `adb shell` both do, so a pipeline or a redirection
needs quoting for the local shell as well as the device. Given no command at
all it opens an ordinary session with a terminal, line editing and a prompt.
Either way it exits with whatever the reader exited with, so it can be tested
for in a script. It retries a connection the same way the rest of the CLI does,
because a reader that has been idle for a minute refuses the first knock while
its radio wakes up.

`kobo logs` reads `/mnt/onboard/.kobo-blackbox.log`, which is where the runtime
writes every tap, every screen and every task result. It is the only view into
what a session is actually doing. The runtime writes it only when started with
`KOBO_BLACKBOX=1`, because a synchronous write per event is not something to
impose on a session nobody is debugging.

Every session also writes a journal, `/mnt/onboard/.kobo-journal.log`, with no
switch: a dated line in UTC for each sleep and wake, each sleep that was
refused and why, each background update, each application that ended, and why
the session itself ended. It is a few lines an hour, kept across sessions and
restarts and trimmed to its newer half past 128 kB, so a reader that restarted
by itself still says what it was doing. `kobo logs` reads the journal when the
trace is not there.

### Wi-Fi across a session

Stopping and restarting the stock reader reliably drops the Wi-Fi connection.
The reader owns the radio inside `libnickel`, while the firmware supplicant,
DHCP client and D-Bus adapter are separate processes. The current beta
handoff captures those exact processes, preserves the existing automatic
reconnect path while Cobalt owns the panel, removes only Cobalt-started owners
before Nickel returns, then waits for Nickel's association and default route
to remain healthy for ten seconds.

On the N605 Elipsa 2E, hand-back also stops the captured firmware
supplicant before Nickel starts its replacement. This uses the existing
bounded cleanup; it does not initialize the radio or change saved networks.
[PR #164](https://github.com/BandarLabs/Cobalt/pull/164) records the earlier
device tests and their limits. Those tests have not been repeated on this beta.

That immediate gate is not evidence that the handoff stays healthy minutes
later. For the N365 investigation, the owner-attended
[`KOBO_WIFI_HANDOFF_TRACE`](WIFI_HANDOFF_TRACE.md) mode records the process and
route generations through a ten-minute soak without adding network lifecycle
operations. It is a diagnostic harness, not a fix. Do not toggle Wi-Fi until
its passive soak has completed.

### Tailscale across a session

One reader has run the Tailscale service: a Clara BW (N365) on firmware
4.46, kernel 4.9.77, approved from a phone and reached over its tailnet
from a computer on the same Wi-Fi, and used as an exit node. Staying
connected, the shared network, and everything on any other reader, have been
tested against stand-ins for the two Tailscale programs, so a claim below
about a kernel is a question unless it says it was seen.

What that reader showed. Its kernel has the tunnel driver, registered in
`/proc/misc` with `/dev/net/tun` already made, and the daemon brought its
interface up on it. The firmware mounts a RAM disk of sixteen kilobytes over
`/var/lib` at every start, so nothing kept there survives a restart or has
room to begin with, which is why the daemon's home is under
`/usr/local/cobalt`. Its SSH server was at the firmware's stock settings
with a computer's key beside them, and the runtime closed password login
itself before joining. Approved, it took its tailnet address on the kernel's
interface and routed to the other machines through the daemon's own table,
with the packet filter left alone, and a computer on the tailnet pinged it
and logged in to it. Ending the session stopped the daemon, removed the
interface and left Wi-Fi working under the stock reader. Opening Cobalt again
connected it fifteen seconds later with no second approval.

The service needs the kernel's tunnel driver, and nothing in the repository
says which other firmware builds have it. The two kernels in the support
matrix, 4.9.77 on the MediaTek readers and 4.1.15 on the i.MX6 ones, are both
recent enough for the Tailscale programs themselves, which need 3.2. Whether
the i.MX6 kernel was built with the driver is unknown. `kobo doctor` reads what it can without
touching anything: the driver being registered in `/proc/misc` is certain,
and its absence there is not proof, because a module would only load when the
device node is first opened. The supervisor opens the node before it does
anything else, and a kernel without the driver produces **Not supported** in
the app rather than a daemon that fails later. There is no fallback to
Tailscale's userspace networking. That mode hands tailnet connections to
loopback, which would offer the tailnet the ports this runtime deliberately
keeps on loopback, such as the Sync engine's.

Tailscale is started by the session when its switch is on and ended before
the stock reader comes back, ahead of the supplicant hand-back described
above, so the tunnel is never up while the radio changes owner. By default it
does not run under the stock reader, and it never runs while the reader
sleeps.

An owner can ask for it to stay connected outside Cobalt. Then the tunnel is
up through the hand-back, which is the part of this most likely to disturb a
radio changing owner and has not been tried. Its programs and its supervisor
run from the root filesystem in that mode, so the stock reader exporting the
card over USB takes nothing away from under them.

The exit node and the shared network do not depend on the kernel's packet
filter: the daemon carries that traffic itself. `kobo doctor` still reports
what each kernel offers for it, the forwarding switch, connection tracking
and the packet filter, because a kernel that has them could do the forwarding
faster and nobody has looked. The daemon held 30 MB on the Clara BW while it
waited to be approved and 31 MB at most once connected, beside the launcher
and the Tailscale app. As an exit node it carried 391 MB in a little over two
hours with the kernel's forwarding switch off and no packet filter tools on
the reader, which is the daemon carrying that traffic itself, and its memory
peaked at 63 MB against the 96 it is limited to. What has not been measured
on any reader: its memory beside a heavier app, whether its link monitoring
disturbs the hand-back when it stays connected, how long a reconnect takes
after the radio returns, and whether a shared network's traffic is carried
the same way. The app's README lists the evidence to capture on a first run.

### Printing to the reader

Two senders have tried this on a Clara BW, in December 2026: a Mac from its
command line and a phone from its share sheet, on the same Wi-Fi. Both
listed the reader by themselves and set it up as a driverless printer with
the reader's screen as its only paper. Pages went through the question, the
notice and the Printed pile in Books. The phone laid a web page out for that
paper, and its 14 pages arrived whole and readable. A sender printing while
the question waited was told the printer was busy, as it should be. Nothing
has been tried from a Mac application's print dialog, or with a sleeping
reader.

With **Print to Kobo** switched on in Settings, under Wi-Fi, the session answers as
a network printer that takes pictures of pages and nothing else. It listens
on port 631 and answers local name lookups for a printer service, so a phone
or a computer on the same Wi-Fi should list it without a driver. The paper it
offers is the reader's own screen at 300 dots per inch, 90.8 by 122.6 mm on a
Clara BW, and no other size. The Mac accepted that.

What the reader keeps is what the sender drew on that paper, and the sender
has to fit a page to it. A document already laid out for Letter or A4, such
as a PDF or a text file printed from the command line, is cropped by the Mac
to the reader's paper from its bottom-left corner, so a short page of text
arrives blank. Print it fitted instead:

```sh
lp -d <printer> -o fit-to-page document.pdf
```

The whole page then arrives shrunk onto the reader's screen, small but
readable. The Mac ignores the standard scaling choice a printer can
advertise, so the reader cannot ask for fitting itself; offering A4 and
Letter as well and shrinking on the reader was considered and left out,
because the paper is meant to be the screen. A sender that lays its document
out for the paper it is given needs nothing, but no print dialog has been
tried yet.

The printer is there only while the reader is awake and Cobalt is running.
It stops when the reader sleeps and comes back about two seconds after it
wakes, and a sleeping reader is not listed by anything. Pages on their way in
do not keep the reader awake, so a long document sent to a reader left alone
can be cut off by its sleep.

The first time a sender prints, the reader asks on its own screen whether to
allow it, over whatever application is in front. **Allow** is kept for that
sender across restarts. **Refuse** lasts until the switch is turned off. A
refused phone said the sender had no permission to use the printer, and
trying again did not raise the question again, as intended: a refusal is
meant to stop a sender asking. A refused Mac holds its job waiting for a
password instead, which no password can release. A
question nobody answers goes away after two minutes and the sender is told
the printer is busy. A sender is known by its hardware address when the
kernel's neighbour table has one, and by its network address otherwise, so a
phone that changes its private address is asked again, and a machine on the
same network that takes an allowed sender's address is taken for it. The
question keeps strangers on a shared network from filling the reader. It is
not a lock.

The question names a sender the way its owner knows it. The reader asks the
sender itself, at its address, what it calls itself on the network: a Mac
answered with its name as typed ("Asha’s laptop"), and a phone, which
offers its services only under a random identifier, answered with its
host name, shown with the hyphens made spaces and without the apostrophe it
drops ("Ashas phone"). A sender that says nothing is named by its
address. What a sender sends with a job is not used: a Mac sent its login
name and the phone the word "mobile".

A printed document takes the name of the file or page it was printed from
when the sender gives one, and a second copy of the same name is numbered:
"Recipe.pdf", then "Recipe.pdf (1)". The Mac sent the title given to `lp -t`
and the phone the page's title.

Only senders on the reader's own local network are answered: both ends of a
connection must be private addresses. A connection over the tailnet is
closed unread, and the tailnet's own check counts the printer's port as
accounted for only while the runtime is the program holding it.

A page is shrunk by a whole number while it is read, so the runtime holds
the page it keeps and one row of the page sent, never the page sent. A
document is at most 500 pages and 32 MB as kept, and the reader keeps the 40
newest. They are files of page pictures in `.adds/cobalt/data/printer`, and
Books shows them in a pile called Printed, which appears once there is one.

An earlier trial saw a reader's own multicast packets not reach a computer
on the same Wi-Fi, with the cause not found. In the December trial the Mac
found the printer, its subtypes, its address and its description within a
second. Should a network drop the reader's multicast, senders that ask the
group still hear the answer sent straight back to them, and senders that
only listen for announcements will not see the reader.

### The three watchdogs

Three separate things on this device will reset it, and for a long time they
were mistaken for each other. It is worth naming them apart.

| | What it is | How it is handled |
| --- | --- | --- |
| Recovery watchdog | Ours, a shell loop in `/tmp` | Restarts the reader if the runtime dies |
| Freeze watchdog | Kobo's `sickel`, on the session bus | `Suspend` for the session, `Resume` on evidence it is being fed |
| SoC watchdog | A counter inside the MediaTek chip | Given slack for the session, armed again afterwards |

The third one is the one that reset a device every time a session ended, and it
took days to find because it leaves no trace at all. There is no kernel message,
nothing is synced, and the next line in the log is a cold boot.

The numbers are the whole explanation:

```text
mtk-wdt 10007000.toprgu: Watchdog enabled (timeout=31 sec, nowayout=0)
[112:feeding_thread] watchdog feeding_interval = 28000 ms
```

A kernel thread feeds a thirty-one second counter every twenty-eight seconds.
Three seconds of margin, and stopping and restarting the reader is the heaviest
thing this device ever does.

Almost everything about the symptom pointed elsewhere. The reset landed about
ten seconds after `kobo present` handed the panel back, so `present` looked
guilty; it is not, and restarting the reader with no display session, no touch
session and no panel involvement at all resets the device just the same.
Scanning `/proc/*/fd` for a process holding `/dev/watchdog` finds nobody, which
reads as "never armed" and is wrong, because the feeder is a kernel thread and
kernel threads have no descriptor table. Reading that as innocence sent the
search after the Bluetooth chip, the freeze watchdog and a phantom second reader
in turn. What settled it was `/proc/wdk`, which is writable, and an A/B:

| `/proc/wdk` | uptime across a session | outcome |
| --- | --- | --- |
| `0` (slack) | 247s to 389s | survived, and kept going |
| `1` (armed) | 420s to 446s | reset, cold boot |

So `crates/kobo-hal/src/soc_watchdog.rs` gives the counter slack for exactly as
long as the runtime stands between the reader and the hardware, on the same
lifetime as the freeze watchdog suspension, and arms it again once the reader is
demonstrably back. The window is bounded by a guard that restores the previous
value on every exit path including a panic, the recovery path arms it explicitly
because a killed session leaves nobody to do so, and the kernel arms it anyway
on the next boot. A device that resets every time a developer looks at it has no
working safety net either.

### Reading the black box

The watchdogs above are only nameable because there is a record of what the
session was doing when one of them fired. Standard output is not that record.
It lives on a tmpfs a reboot empties, and the copy on `/mnt/onboard` is VFAT
with buffered writes, so the last several seconds, exactly the ones that
matter, are never on the card when the device comes back.

So `crates/kobod/src/blackbox.rs` writes to the book partition and calls
`fsync` after every single line. That is expensive, and it is the
only way to learn *when* the device died and *what it was doing* at the time.

| | |
| --- | --- |
| Where | `/mnt/onboard/.kobo-blackbox.log` |
| Switch | `KOBO_BLACKBOX=1`, off otherwise |
| Set for you by | `kobo present`, for the whole session |
| On the device | `kobo shell --device IP "tail -c 2000 /mnt/onboard/.kobo-blackbox.log"` |

It appends and never truncates, so the record of a session that ended in a
reset survives the run investigating it. It is off by default because a
synchronous write per event on somebody's only reader is a cost that should be
paid on purpose; a session driven from a development machine is the opposite
case, which is why `present` turns it on without being asked.

Every line is two clocks and an event:

```text
   3209.84  1501.07 session finished, handing the panel back
   3210.21  1501.43 panel and touch released, restarting the reader
   3210.69  1501.91 alive
```

The first column is the kernel's own clock from `/proc/uptime`, the second is
seconds since this session started. Read the first column when you want to know
whether the device rebooted and the second when you want to know how far into a
session something happened.

The kernel clock is the one that answers the question that matters most, and it
answers it by itself. On this device `/proc/uptime` counts suspended time and
never resets on its own, so a reading that suddenly drops to single digits is a
boot and nothing else. A wall clock cannot make that claim, because NTP can step
it. This is also why a trace that simply stops, with no `session finished` line
before it, is the signature of a hardware reset rather than an ordinary exit:
nothing got the chance to write a last line.

The excerpt above is the whole method in three lines. A reader that had returned
to the stock interface looks identical whether the session ended cleanly or the
`SoC` watchdog reset the device, and the two have completely different causes.
Here the session announced its own end at its lease expiry and the next line is
`alive`, so it was a timed handback and there is nothing to fix. Had it been a
reset there would be no `session finished` at all, and the following line would
carry a kernel clock of a few seconds.

Anything an application logs goes to the trace too, prefixed `app`, so a hang
inside an application can be read back the same way. This is the reason to
reach for `context.log(...)` around work you suspect: an application logs to
explain itself, and the times it most needs to be believed are the times it
took the reader down with it.

### Per-frame timing

One line per painted frame on standard error, off unless `KOBO_FRAME_TIMING=1`:

```text
frame 1264x1680 marker=1207959553 backend=Mxcfb requested=TextContent applied=TextContent wf=2 translated=2 convert=41ms write=18ms submit=214us fence=401ms completed=1 pending=0
```

It separates the grayscale conversion, the framebuffer write, the submit ioctl
and the wait for the panel (`fence`), and names the waveform that was asked for
and the one the panel was actually given. The same switch also prints one JSON
refresh record per update to standard error. This is what found
the Libra 2 tap delay, and it is the fastest way to tell a slow conversion apart
from a slow panel. It goes to standard error rather than the black box because
the black box costs an `fsync` per line, which would swamp the thing being
measured; `start.sh` captures standard error already.

### If you have shipped for Android or iOS

The concepts are the same and only the spelling differs, so the spellings you
already know work:

| You may type | It runs |
| --- | --- |
| `kobo logcat` | `kobo logs` |
| `kobo install` | `kobo deploy` |
| `kobo wait-for-device` | `kobo wait` |
| `kobo sim`, `kobo simulator` | `kobo dev` |
| `kobo init`, `kobo create` | `kobo new` |

`kobo logs` takes `adb logcat`'s flags too (`-f` follow, `-d` dump, `-t N`
lines, `-c` clear) and every command that takes `--device` also takes `-s`.
These are aliases onto one implementation rather than second commands, so there
is nothing extra to keep in step.

`scp` cannot be used with this device: its SSH server ignores remote arguments,
so the `scp -t` helper never runs and the transfer hangs. Files go through the
stdin-only shell channel as base64, verified by comparing SHA-256 on both ends.

Every binary sent to a device is rebuilt first from this workspace's pinned
manifest with `--locked`, and the checksum the device verifies is taken over
exactly the bytes that were uploaded, so a stale or foreign artifact cannot be
run by accident.

## Installing on a device

```sh
cargo run -p kobo-cli -- package                 # target/KoboRoot.tgz
cargo run -p kobo-cli -- inspect target/KoboRoot.tgz
```

Charge the device, copy the file to `.kobo/KoboRoot.tgz` over USB, and eject.
The reader installs it at the next boot with its own installer, which writes
the boot environment to recovery first and puts it back afterwards, so an
interrupted install lands somewhere designed for it. No terminal, no SSH, no
IP address.

Everything lands in `.adds/cobalt`, plus the stable launcher
`.adds/cobalt-launch.sh` beside it, on the same partition as the books. That
partition is vfat mounted without `noexec`, so the binaries run from where they
land, which is why no rootfs file and no boot script is needed. `kobo setup
--undo` is the complete uninstall: it removes the managed trees, the launcher and
the Cobalt menu entry, and moves owner folders to `.adds/cobalt.recovery.N`
first.

The archive is incapable of writing anywhere else. Members are checked before
they are written and then read back out of the finished bytes, so `kobo inspect`
reports what the package can do rather than what it was asked to do; absolute
paths, `..`, symbolic links, device nodes and anything outside the install root
are refused. Output is byte-for-byte reproducible (`gzip -n -9`, mtime 0,
uid/gid 0) so the printed SHA-256 is worth comparing.

Two things are worth knowing before blaming the package. The reader's installer
is gated on battery level and fails silently, so an install that appears to do
nothing usually means charge it first. And nothing starts Cobalt at boot:
run `.adds/cobalt/start.sh`, or add the single NickelMenu line the packaged
`README.txt` gives you. Boot takeover is permanently out of scope, so a reboot
always returns to the stock reader.

## Attended display smoke tests

`kobo smoke-display` is not compiled into a default build; the CLI must be
rebuilt with `--features device-write`. Before it changes anything it requires,
in order: the exact confirmation phrase on the command line, the exact unlock
phrase in the device process environment, an exact match of every probed
hardware value against the profile, and an exact match of the device code,
serial model prefix, firmware version and kernel release.

Ordinary display, guard, synthetic-touch, and exclusive touch-grab paths also
require the profile's reviewed `write_ready` flag. The HAL owns the smoke
operation's fixed regions, waveform choices, restoration, and verification, so
the caller never receives a general candidate-capable display session. It may
ignore only the evidence-pending blocker. Any geometry, framebuffer, or
identity blocker still refuses the smoke run before the framebuffer is opened.

```
kobo smoke-display --device <address> --confirm DISPLAY_ONLY_GC16
kobo smoke-display --device <address> --confirm REVERSIBLE_PIXELS_GC16
kobo smoke-display --device <address> --confirm SCREEN_SNAPSHOT_RESTORE
kobo smoke-display --device <address> --confirm REVERSIBLE_PIXELS_DU
```

`SCREEN_SNAPSHOT_RESTORE` proves the guarantee everything else rests on:
whatever the runtime draws, the reader's own screen can always be put back
exactly. Even a whole-screen update is submitted in partial mode, because full
mode is an untested code path on this controller.

Proven on the physical N365, in order: a GC16 refresh that writes no pixel; a
reversible pixel write restored and verified byte for byte; a whole-screen
snapshot and restore; the DU waveform; the touch transform, against a physical
touch; guardian restoration after a failed child; stopping and restarting the
stock reader; an application rendered on the panel and taps reaching it; and
HTTPS, including a 24 MB download.

Proven on the physical N605: the same four bounded GC16, reversible-pixel,
whole-screen restore, and DU stages; the Elan touch transform against a
physical top-left touch; guardian restoration after a deliberate child
failure; a Todo session rendered at 1404×1872 with physical taps reaching UI
actions; release of panel and touch followed by a successful stock-reader
restart; and suspend/resume with monotonic device uptime and no Cobalt process
left running.

[KOReader marks its KoboLuna/Nia profile](https://github.com/koreader/koreader/blob/master/frontend/device/kobo/device.lua#L372-L383)
as having an unreliable `MXCFB_WAIT_FOR_UPDATE_COMPLETE` ioctl, and
[FBInk carries the same quirk](https://github.com/NiLuJe/FBInk/blob/master/fbink_device_id.c#L974-L982)
for device code 382. The Nia profile therefore never enters that ioctl: each
completion fence pauses for the
[2.5 ms KOReader's stub wait uses](https://github.com/koreader/koreader-base/blob/master/ffi/framebuffer_mxcfb.lua#L239-L244)
and retires the marker. The frame-timing records name these `paced`, not
`completed`, because a pause is not evidence the panel finished. Sustained
timing over several hundred physical refreshes has not been recorded yet.

Update markers are random and at least `0x40000000`, because markers are a
global namespace shared with the stock reader and a low fixed marker could be
matched against another process's update.

## Keeping a device reachable while developing

A device drops off Wi-Fi within a few minutes of inactivity, which makes
unattended testing impractical. `kobo session` exposes the two reversible
mechanisms that fix this:

```
kobo session --device <address> --status
kobo session --device <address> --keep-awake on
kobo session --device <address> --wifi-always-on on
kobo session --device <address> --restore-reader-config
```

`--keep-awake on` acquires a named two-minute kernel wake-lock lease. Every
acquisition includes the timeout, including renewal of an already-held lock.
For a longer attended session, use `kobo session --device <address> --hold 15`: it
renews every 30 seconds for 15 minutes (at most eight hours). If the command or
connection stops, the last lease expires after two minutes without a reboot.
`--keep-awake off` releases it immediately. This bounds the kernel lock; it does
not override a stock-reader request to suspend, as the measurements below show.
The timed writes are covered by host tests; physical expiry will be checked in
the combined Clara BW acceptance run.

`--wifi-always-on` sets the reader's own `ForceWifiOn` developer setting. A
pristine backup is taken before the first change, the file is rewritten through
a temporary file in the same directory, and the change is rejected unless it
changes only the intended line and produces exactly the intended value.
`--restore-reader-config` puts the original file back.

A settings file is only advice: the reader silently ignores keys it does not
implement, so writing one would look like a success and do nothing. Enabling is
therefore refused unless the running firmware is shown to contain the setting.
Removing it never consults that check, so recovery works on any firmware.

The reader reads its settings file only at startup, so `ForceWifiOn` takes
effect in the Kobo reader after the next reader restart or a normal reboot, not
immediately. Cobalt reads it at each sleep, and while it is on rests the reader
with its radios up rather than putting it to sleep.

Both `--wifi-always-on` and `--sleep-after` also delete the record an older
`kobo setup` kept of these settings, so the runtime never puts back a value the
owner chose here.

### Why a device stops answering

An earlier version of this document blamed the reader's Wi-Fi inactivity timer,
on the evidence that `/proc/uptime` kept increasing while `wlan0` came and went.
That reasoning was wrong, and the mistake is worth recording: `/proc/uptime` is
taken from a clock that keeps counting while the system is suspended, so it can
never show that a device suspended.

Kernel log timestamps do not count suspended time, so comparing the two is what
actually settles it. On this device the newest kernel timestamp was 342 seconds
while `/proc/uptime` read 760 seconds: 418 of those seconds were spent
suspended. The kernel log says so directly:

```
PM: suspend entry 14:25:07 ... PM: suspend exit 14:26:08
PM: suspend entry 14:26:12 ... PM: suspend exit 14:31:57
```

So the device suspends after a few minutes of inactivity, and that is what takes
Wi-Fi down. `--status` now reports the evidence rather than the guess:

```
suspend_events: 12                 suspends since boot
uptime_seconds: 760                counts suspended time
kernel_awake_seconds: 342          does not
```

A large gap between the last two means the device has spent most of its time
asleep.

### What actually stops the suspend

The suspend is requested by the reader process itself:

```
[  338.010942] .(0)[360:nickel]PM: suspend entry
                    ^^^^^^^^^^ the reader, not the kernel
```

That matters, because a kernel wake lock only blocks the kernel's own autosleep.
It cannot block a userspace process writing to `/sys/power/state`. Measured on
the device, a continuously held wake lock did not prevent a single suspend.

The lever is the reader's own sleep delay, `AutoSleepMinutes` in `[PowerOptions]`:

```
kobo session --device <address> --sleep-after 90
kobo session --device <address> --sleep-after default
```

`default` removes the key so the reader returns to its own behaviour. The value
is bounded, because a device that never sleeps flattens its battery. Like every
settings change this takes effect at the next reader start.

Verified on the device. Before, over 9839 seconds of uptime the device had been
awake for 682 of them and stopped answering every three minutes. After setting
the delay and restarting the reader:

```
suspend_events: 0
uptime_seconds: 2307
kernel_awake_seconds: 2305
```

Thirty eight minutes of continuous reachability with nobody touching it, and no
suspends at all.

`kobo session --hold [minutes]` still exists and renews the wake lock, but it is
not sufficient on its own on this firmware and is documented as such.

### One audited path for every settings change

Settings are described rather than hand-written, so there is a single reviewed
rewrite path instead of one per setting:

```rust
Setting { section: "PowerOptions", key: "AutoSleepMinutes", value: 90 }
```

Each change is refused unless the running firmware contains the key, takes a
pristine backup before the first write, goes through a temporary file in the same
directory, must produce exactly the intended value, and must change no more lines
than that specific edit can account for. Removal never consults the firmware
check, so recovery works on any firmware.

The change bound is counted with `diff -U 0`, and the script refuses outright if
the files differ but no change can be counted. That guard exists because of a
real bug: the original code counted lines matching `^[<>]`, which is the classic
diff format. BusyBox `diff` on the device writes unified output, so the count was
always zero and the bound silently never applied. Host tests passed throughout,
because the host's `diff` does emit the classic format. The tests now assert the
reported count against an independently computed difference, and reintroducing
the old counter makes nine of them fail.
