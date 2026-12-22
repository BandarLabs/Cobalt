# Older Kobo readers and experimental support

Cobalt identifies eight legacy products for diagnostics. Installation stays
blocked because their stock display drivers and app isolation requirements
are unresolved. The original Aura H2O and the Glo HD are the first hardware
targets for the two kernel families. No physical readers were tested here.

## Which readers share the work?

Use the product ID from the end of `.kobo/version`. An edition name or a
four-character serial prefix can hide a board revision. For example, a
trial for N867 product 378 does not qualify N867 product 374.

| Work order | Reader | Model | Product ID | Evidence and remaining uncertainty |
|---|---|---|---|---|
| Start here | Aura H2O, original | N250 | 370 | Mark 5. Kobo's update points to i.MX50. Check the visible area under the bezel and first touch contact. |
| Same family | Aura | N514 | 360 | Mark 5. Separate kernel source with the same default pixel depth and completion request. Check the actual panel and touch ranges. |
| Next family | Glo HD | N437 | 371 | Mark 6. Model-specific source and a published Linux 3.0.35 hardware report. Check which completion request works. |
| Extend Mark 6 | Touch 2.0 | N587 | 372 | Shared update. Confirm input and layout on the smaller screen. |
| Extend Mark 6 | Aura ONE | N709 | 373 | Shared update and a daylight kernel configuration. Verify touch and large-panel memory use. |
| Extend Mark 6 | Aura H2O Edition 2 v1 | N867 | 374 | Shared update. Keep separate from product 378. |
| Extend Mark 6 | Aura Edition 2 v1 | N236 | 375 | Shared update. Keep separate from product 379. |
| Extend Mark 6 | Aura ONE Limited Edition | N709 | 381 | Listed as Mark 6 in the product crosswalk. Kobo's update page names N709 without distinguishing the Limited Edition. Confirm separately. |

## What the sources establish

[Kobo's download table](https://help.kobo.com/hc/en-us/articles/35059171032727-Manually-Updating-your-Kobo-eReader-device-Firmware)
ties retail models to update packages. The [product ID crosswalk](https://github.com/javafxports/openjdk-jfx/issues/521)
and [Kobo device metadata](https://gist.github.com/pgaskin/613b34c23f026f7c39c50ee32f5e167e)
supply the IDs and board names. [KOReader's device notes](https://github.com/koreader/koreader/blob/master/frontend/device/kobo/device.lua)
flag the N250 bezel and contact numbering. These are checks for a future
Cobalt hardware run.

To repeat the package check, read the ZIP central directory of Kobo's
4.38.23684 updates under `https://ereaderfiles.kobo.com/firmwares/kobo{mark}/Apr2026/kobo-update-4.38.23684.zip`.
The final 65,536 bytes contained the directory for each of Marks 3 through 7.
Compare the paths under `upgrade/`. No firmware installation or extraction
is required.

| Mark | Platform paths in that release | Kernel image identifiers relevant to the port |
|---|---|---|
| 3 | freescale, mx50-ntx | E60610 and generic images |
| 4 | mx50-ntx | E50610, E60610D, E606B0, E606C0 and a generic image |
| 5 | mx50-ntx | E606F0B, E606G0 |
| 6 | mx6sl-ntx | E60Q90, E70Q00, E60QL0, E60QM0A, E60QM0B |
| 7 | mx6sll-ntx, mx6ull-ntx | Includes E60QL0, E60QM0 and E60U20 |

Kobo publishes two source directories with `aurah2o` in their names. The
Mark 5 listing resolves which family to investigate first for the original
N250. A source directory name alone cannot identify a running board.

### Kernel findings

Reviewed [Kobo's kernel archives](https://github.com/kobolabs/Kobo-Reader/tree/7a762964e7fa71ad8e8df50dd1b6eee721a43217/hw)
at commit `7a762964`. Check the top-level Makefile, `include/linux/mxcfb.h`,
`drivers/video/mxc/mxc_epdc_fb.c`, `include/linux/prctl.h`, `kernel/sys.c`
and `kernel/ptrace.c`. These versions describe the published source.
The kernel installed on any particular reader still needs a live probe.

- **Mark 5** — `imx507-aura` and `imx507-aurah2o` contain Linux 2.6.35.3.
  Both default to 16 bits per pixel. On 32-bit ARM the main update request
  takes 68 bytes. The completion wait accepts a four-byte marker at 0x2f.
- **Mark 6** — `imx6sl-glohd`, `imx6sl-auraonetwo` and `imx6sl-aurah2o`
  contain Linux 3.0.35. Their non-Android display paths also default to
  16 bits and define a 68-byte update. The headers include an eight-byte
  wait at 0x35 and a conditional four-byte wait at 0x2f. Confirm which
  interface the actual board enables.
- **Cobalt** — [The i.MX backend](../../crates/kobo-abi/src/lib.rs)
  sends 72 bytes and waits with eight bytes at 0x2f.
  [Surface access](../../crates/kobo-hal/src/surface.rs) requires four bytes
  per pixel. Reusing the existing backend based on the framebuffer name
  alone would select incompatible operations.
- **App isolation** — The reviewed legacy kernels lack
  [PR_SET_NO_NEW_PRIVS](https://man7.org/linux/man-pages/man2/PR_SET_NO_NEW_PRIVS.2const.html),
  required during Cobalt app launch. The tracing fallback also requires
  [PTRACE_O_EXITKILL](https://man7.org/linux/man-pages/man2/ptrace.2.html),
  absent from those trees. Test the actual kernel and establish equivalent
  isolation before launching apps. A display-only demo cannot establish this.

## What the ARM smoke test checks

Run `kobo doctor --device <address>` on a reader with existing SSH access
for a read-only report. The human report gives the model, kernel, privilege
flag query, memory controls and network namespace path before querying the
framebuffer. An available query with a false flag means the doctor itself
has not set the flag. This says nothing about whether a child is isolated.

The [QEMU runner](../../tools/legacy/arm-smoke.py) boots a 32-bit ARM
kernel with a temporary initramfs and no network adapter or shared disk.
It runs the ARM doctor against eight synthetic version files and checks
that the missing framebuffer is reported cleanly. It then runs the
production sandbox entry path once per kernel with a small assertion
program, and checks the privilege and tracer options independently in
the guest. An unexpected launch, crash or missing result fails the test.

| Guest | Machine | Expected result |
|---|---|---|
| Ubuntu 2.6.35-32-versatile | versatilepb | Uses the older memory control. App launch refused. |
| Upstream Linux 3.0.35 | vexpress-a9 | App launch refused with network namespaces and seccomp disabled. |
| Debian 3.2.0-4-vexpress | vexpress-a9 | App launch refused. |
| Debian 4.9.0-13-armmp | virt | Child runs under the assigned unprivileged UID and GID. The jail hides the guest root, Unix sockets work and a UDP socket is denied. |

The 2.6.35 guest exposed an earlier failure. Before the change Cobalt
stopped at the missing `oom_score_adj` file. It can now request the
[maximum legacy OOM adjustment](https://man7.org/linux/man-pages/man5/proc_pid_oom_adj.5.html)
when that file is absent. A denied or incomplete write still fails.
The older guests reject both the privilege ceiling and the tracer's
exit-kill option. Keep both checks in place. Skipping either could let an
app gain privileges or keep running after its supervisor dies.

The 3.0.35 guest used the [upstream sources](https://cdn.kernel.org/pub/linux/kernel/v3.x/linux-3.0.35.tar.xz)
built for Versatile Express in a Debian Bookworm Apple Container. The build
used GCC 12 with ARMv7-A, legacy inline semantics, a compiler header alias,
a register qualifier adjustment and a Perl compatibility fix. An initial
configuration panicked during virtual console setup before init. The
successful build used a serial console with virtual terminals disabled.
Only the release number matches the published Kobo source. The board
configuration is different.

### Reproducing the guest tests

Use QEMU system emulation with these extracted ARM kernels. The links
identify the three prebuilt packages. The 3.0.35 run needs a local build.
Run from the repository root with the default Cargo target directory and
substitute the local kernel paths.

- [Ubuntu 2.6.35](https://old-releases.ubuntu.com/ubuntu/pool/main/l/linux/linux-image-2.6.35-32-versatile_2.6.35-32.68_armel.deb)
- [Debian 3.2](https://archive.debian.org/debian/pool/main/l/linux/linux-image-3.2.0-4-vexpress_3.2.78-1_armhf.deb)
- [Debian 4.9](https://archive.debian.org/debian/pool/main/l/linux/linux-image-4.9.0-13-armmp_4.9.228-1_armhf.deb)

```sh
cargo build --locked --target armv7-unknown-linux-musleabihf -p kobo-doctor
cargo build --locked --target armv7-unknown-linux-musleabihf -p kobo-abi --example legacy-isolation
python3 tools/legacy/arm-smoke.py --machine versatilepb --expect legacy-oom /path/to/vmlinuz-2.6.35-32-versatile
python3 tools/legacy/arm-smoke.py --machine vexpress-a9 --expect no-privilege-ceiling /path/to/zImage-3.0.35
python3 tools/legacy/arm-smoke.py --machine vexpress-a9 --expect no-privilege-ceiling /path/to/vmlinuz-3.2.0-4-vexpress
python3 tools/legacy/arm-smoke.py --machine virt --expect pass /path/to/vmlinuz-4.9.0-13-armmp
```

### Can the current apps start on older kernels?

The standalone target is the entire reviewed catalog. Apps already ask the
runtime for services through a local socket. Keep that interface for apps
that need network access, persistence, documents or credentials. Evaluate
each service and device capability separately from whether an app starts.

Use `--apps` with the two legacy guests. The runner builds the local
workspace apps for ARM, strips temporary copies and boots them in batches.
It needs a matching ARM C compiler and `armv7-unknown-linux-musleabihf-strip`
on PATH. Use a trusted checkout. The VM runs source builds from this branch,
without installing a firmware image or downloading Store binaries.

```sh
python3 tools/legacy/arm-smoke.py --apps --machine versatilepb --expect legacy-oom /path/to/vmlinuz-2.6.35-32-versatile
python3 tools/legacy/arm-smoke.py --apps --expect no-privilege-ceiling /path/to/zImage-3.0.35
```

Each batch checks that the production sandbox still refuses the guest
kernel. A separate [test host](../../crates/kobo-abi/examples/legacy-isolation/apps.rs)
then runs inside the VM as init. Each app starts with a distinct unprivileged
UID and GID, no supplementary groups, a one-process limit and a private root
with its binary, a Unix socket and a read-only kernel random device. The VM
has no host filesystem or network adapter. This arrangement tests trusted
builds only. It does not establish a safe boundary for downloaded code.

Both Linux 2.6.35 and 3.0.35 passed all 51 beta catalog apps plus Books,
Launcher, Settings and Store. The catalog comparison used app IDs. Only
local builds were executed. The privileged Terminal is outside this test.

A pass requires the expected SDK identity, a decoded screen and a successful
process exit after the host asks the app to close. The host reports a
synthetic monochrome display, empty storage and unavailable services.
A loading or offline screen counts. There is no panel rendering, interaction,
live account, network, file persistence or performance test here.

The first 3.0.35 run caught a startup panic in Birds. Without
[`getrandom`](https://man7.org/linux/man-pages/man2/getrandom.2.html),
the app needed `/dev/urandom` inside its private root. Providing only that
read-only device resolved the panic. A reader implementation needs to
supply kernel randomness without exposing the rest of `/dev`.

### What a standalone release still needs

Keep the trusted set specific to signed, reviewed builds. A familiar app
name alone is insufficient. Review updates and exclude arbitrary sideloads
and the privileged Terminal. Keep the runtime capability checks. Verify
that apps cannot directly open network connections, read other apps'
data, gain privileges or survive a failed supervisor.
The VM compatibility host cannot provide those assurances on a Kobo.

The guest kernels do not emulate Kobo's boards. They cannot verify a
shipping kernel configuration, panel refresh, touch or recovery. Before
offering an experimental install, demonstrate equivalent app isolation
on the reader and qualify the display update and completion operations.
Then check panel restoration, calibration and repeated exits on each
driver path using the [hardware checklist](../DEVICES.md). Keep untested
siblings behind explicit consent only after those checks pass.
