# Porting Cobalt to another Kobo

Part of [Cobalt](../README.md).

Cobalt selects a device profile at runtime. The Clara BW, Clara Colour,
Elipsa 2E, Clara HD, Clara 2E, Libra 2, Libra Colour, Libra H2O and Nia profiles
are tested on hardware at the firmware recorded in the
[device support matrix](DEVICES.md#device-support-matrix).

On a model or firmware without a tested profile, Cobalt derives a profile from
the device, asks for two calibration taps, lists what is untested and asks the
owner before starting (see
[Models without a profile](DEVICES.md#models-without-a-profile)). The developer
display and touch tools still need a registered profile that matches the
device on everything but the firmware branch. A read-only match is a porting
milestone, not permission to ship the profile. Review every other path that
takes device ownership against the same identity boundary.

Open or join a device issue before writing code. Check for an existing pull
request and agree on the profile or backend shape there to avoid duplicate
ports.

## Help test a device

Testing does not require a code contribution. Comment on the device's porting
issue with its exact model and firmware, and say whether you can run attended
tests. Mention any known hardware revision and whether the device has buttons
or a stylus. Do not post the full serial number.

Start with the read-only doctor report below. Panel and touch tests come later,
after a maintainer has reviewed a candidate profile and named the exact commit
to test. Keep the output and observations on the porting issue so the
implementation PR and support matrix can link to the evidence.

Do not infer support from a similar model. Normal writes remain blocked until
the attended display, touch, exit, and recovery results have been reviewed.
Additional testers are most useful on another firmware build or hardware
revision.

## Port stages

1. **Identify:** post the complete read-only doctor report.
2. **Implement:** add the narrow profile or backend with host tests. A profile
   may remain registered with `write_ready: false` while evidence is pending.
3. **Review:** a maintainer reviews the write boundary and names the exact
   commit for attended testing.
4. **Validate:** the device owner runs the bounded display stages, physical
   touch check, recovery check, and clean exit.
5. **Enable:** set `write_ready: true` only for the exact identity that passed.

## What is device-specific

Less than you would expect. The SDK, the UI layer, the renderer, the protocol
and every application are device-independent. What is measured is:

1. **A `DeviceProfile`**, in `crates/kobo-profile/src/lib.rs`. Panel size and
   stride, framebuffer identity, the touch device and its axis ranges and
   rotation, refresh controller, physical density, and the identity fields
   (device code, serial prefix, firmware, kernel). Its `write_ready` flag
   remains false until the attended evidence in the device support matrix has
   been reviewed. `CLARA_BW_391`, `ELIPSA_2E_389`, and `CLARA_HD_376` are the
   current examples.
2. **A controller backend**, when the device does not use one already present.
   Cobalt currently supports MediaTek HWTCON and Mark 7 MXCFB v2. Their ioctl
   structures and waveform numbers are separate.
3. **`DisplayMetrics`**, in `crates/kobo-ui/src/lib.rs`. Size and DPI, which is
   what the layout engine reasons about.
4. **Runtime profile registration.** `SUPPORTED_PROFILES` in `kobo-profile`
   contains the profiles the runtime may identify. Device tools probe first and
   select a matching hardware profile; panel-write entry points then apply the
   shared `write_ready_profile` gate, which requires exact identity and reviewed
   evidence.

The framebuffer, touch decoder, and refresh planner consume the selected
`DeviceProfile` rather than assuming one model. The display backend dispatches
on the profile's controller, so a new panel family needs its own backend plus
tests proving that every write path uses the profile selected from the same
probe.

## How to get the numbers

`kobo doctor` is read-only. It opens nothing for writing, grabs no input
device and refreshes no pixel, so it is safe to run against a reader running
its stock software.

It reaches the device over SSH, which a Kobo does not have switched on. Turn
it on first. This step is not gated on the model: it recognises any Kobo
serial, and it only writes files to the USB storage partition, which is the
same partition your books are on.

```sh
cargo run -p kobo-cli -- setup --no-menu               # over USB; waits and saves the reader
cargo run -p kobo-cli -- doctor --reader kobo           # the saved reader
cargo run -p kobo-cli -- touch-probe --seconds 30
```

`--no-menu` leaves the reader's own menus alone, which is what you want while
you only collect numbers: a menu entry would start Cobalt on a derived profile
before anyone has checked the numbers it was derived from. `--dry-run` shows what
would be written without writing it, and `setup --undo` switches SSH back off
and removes everything it wrote.

The doctor copies a small read-only ARM program to the reader, runs it and
brings the report back. Run from a checkout, it cross-compiles that program
from the source in front of you; an installed `kobo` release carries a copy
built from its own commit, so it needs no Rust toolchain. On the Clara BW
that report reads:

```
profile: clara-bw-391 (Kobo Clara BW)
device-tree compatible: mediatek,mt8110, mediatek,mt8512
framebuffer: id=hwtcon 1072x1448 virtual=1072x1448 offset=0,0 bpp=32 ...
identity: model=N365 firmware=4.45.23697 kernel=4.9.77 device-code=391
touch: cyttsp5_mt at /dev/input/event1 X=0..1447 Y=0..1071
result: write ready
```

The hardware-verified Elipsa 2E probe is:

```
profile: elipsa-2e-389 (Kobo Elipsa 2E)
framebuffer: id=hwtcon 1404x1872 virtual=1404x1872 offset=0,0 bpp=32 ...
identity: model=N605 firmware=4.38.23697 kernel=4.9.77 device-code=389
touch: Elan Touchscreen at /dev/input/event2 X=0..1872 Y=0..1404
result: write ready
```

The hardware-verified Clara HD probe is:

```
profile: clara-hd-376 (Kobo Clara HD)
device-tree compatible: fsl,imx6sll-lpddr3-arm2, fsl,imx6sll
framebuffer: id=mxc_epdc_fb 1072x1448 virtual=1088x1536 offset=0,0 bpp=32 ...
identity: model=N249 firmware=4.38.23697 kernel=4.1.15-00136-g12655eaaef89 device-code=376
touch: cyttsp5_mt X=0..1447 Y=0..1071
result: write ready
```

The first Libra Colour probe, captured while its attended evidence was still
pending, read:

```
profile: libra-colour-390 (Kobo Libra Colour)
device-tree compatible: mediatek,mt8110, mediatek,mt8512
framebuffer: id=hwtcon 1264x1680 virtual=1264x1680 offset=0,0 bpp=32 ...
identity: model=N428 firmware=4.45.23697 kernel=4.9.77 device-code=390
touch: Elan Touchscreen at /dev/input/event1 X=0..1680 Y=0..1264
result: read-only matched
write blocker: owner-attended display, touch, exit, and recovery evidence is incomplete
```

The 4.46 Libra Colour probe reads:

```
profile: libra-colour-390-4.46.23836 (Kobo Libra Colour)
device-tree compatible: mediatek,mt8110, mediatek,mt8512
device-tree model: MediaTek MT8110 board
framebuffer: id=hwtcon 1264x1680 virtual=1264x1680 offset=0,0 bpp=32 grayscale=0 stride=5056 map=8494080 type=0 visual=2 rotation=1
identity: model=N428 firmware=4.46.23836 kernel=4.9.77 device-code=390
touch: Elan Touchscreen at /dev/input/event1 X=0..1680 Y=0..1264
result: write ready
```

Every field a profile needs is on that page. The doctor compares the probe with
the registered profiles. A known device is named; an unknown device is reported
as unsupported after its raw fields are printed, making that report the
starting evidence for a new profile. The touch probe then checks a physical
touch at a known corner against the proposed rotated transform.

The full serial number is never read past its four-character model prefix.

## What will refuse to work until the profile is right

All of it. `validate` returns `Rejected` on any mismatch, and writes require
an exact device code, serial prefix and kernel release, a firmware branch the
profile was measured on, and completed attended evidence. A profile that is
merely close is treated as a different device, because geometry alone does not
prove identity.

The owner-run tools, synthetic tap, touch probe, guardian and smoke run, use
`attended_write_profile`, which sets aside only the firmware branch. They write
beneath the stock reader, so the branch has no say in where a tap or a frame
lands. A reader Kobo moves from 4.45 to 4.46 keeps working with them, while a
different kernel or a firmware generation other than 4.x is refused.

When the owner accepts the untested-device notice, Cobalt waives two things
only: an unmeasured firmware branch, and a panel no one has watched take a
write. A device code, serial prefix or kernel that disagrees with the profile
is never waived. Standard sessions require 4.x. The separate
[Qt 6 tab trial](../tools/cobalt-tab/README.md) checks exact builds against
a fresh probe and a previous hardware observation before taking the screen.

The bounded `kobo smoke-display` operation is the only exception while evidence
is being gathered. The HAL owns its fixed regions, waveform choices,
restoration, and verification and never returns a candidate-capable display
session to the caller. It may also ignore the evidence-pending blocker;
geometry, framebuffer safety, and exact hardware identity remain mandatory.
Normal runtime display, guard, synthetic-tap, and exclusive touch-grab paths
stay blocked until `write_ready` is reviewed and enabled.

## Evidence for write-ready support

Post one evidence block on the porting issue and link it from the pull request:

- tested commit, model prefix, device code, firmware, and kernel;
- complete doctor output;
- results for all four
  [attended display stages](DEVICES.md#attended-display-smoke-tests);
- a physical touch sample and an end-to-end tap;
- guardian restoration and a clean return to the stock reader;
- suspend/resume results when the port changes session or power behavior;
- sandbox results when the kernel needs a different isolation path;
- known gaps, including buttons, stylus support, driver quirks, firmware
  coverage, or hardware revisions.

Photos or recordings help review orientation and interaction, but they do not
replace command output or restoration checks.

For a new framebuffer controller, cite the vendor kernel or header used and add
conformance tests for the ABI. Third-party projects can corroborate behavior,
but should not be treated as proof that the target device passed the tests.
