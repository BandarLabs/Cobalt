# Windows support and cross-platform verification

This document records what "Windows support" means for Cobalt today: which
paths are verified and by what, and which are explicitly unverified. A path
that is not listed as verified is not claimed to work.

## Verification tiers

- **Verified in CI**: compiled and exercised by an automated job on every
  push to this branch.
- **Verified by emulation**: executed under qemu-arm user-mode emulation.
  This proves logic, syscalls and musl/ARM codegen. It does not prove real
  device kernel behavior.
- **UNVERIFIED**: compiles, but no automated runtime verification exists.
  Use on a real machine may surface defects. This label is removed only by
  running the path on a real target, not by time passing.
- **Unsupported**: no honest implementation exists; the code returns an
  explicit error instead of pretending.

## Windows host (x86_64-pc-windows-msvc, windows-2022 runner)

Verified in CI (native `cargo test --workspace --all-targets`, clippy with
warnings denied, plus a built `kobo.exe` artifact that is executed for
`--version`):

- The `kobo` CLI build and package flows, and every workspace unit test
  that is not Unix-specific. Deploying reaches a reader over ssh, which no
  CI job has, so it is listed under UNVERIFIED below. Windows ships no `gzip`, so the package is
  compressed and given the device's integrity check in-process there; macOS
  and Linux still use the system `gzip`. The runner itself carries Git for
  Windows' `gzip`, which is why CI alone could not show the difference.
- The simulator app channel between `kobo-sim`, `kobo-sdk` and `kobod` runs
  over loopback TCP on Windows (see "Known boundary" below) and its session
  tests execute in CI.
- `kobo-cli --features device-write` compiles for a Windows host: the gated
  hardware-verification verbs (`tap`, `present`, `stop`, `smoke-display`,
  `guard-test`) are host-side ssh orchestration, so they are expected to
  work from Windows exactly as from macOS/Linux. The compile check is in
  CI; the verbs' runtime behavior against a real device is UNVERIFIED from
  any host OS until run against hardware.

- Interactive terminal attachment (`kobo shell`, `kobo stream`): the PTY
  layer is a real ConPTY implementation (`CreatePseudoConsole` + extended
  startup info), runtime-verified on the windows-2022 runner by the
  `conpty_carries_output_status_and_shutdown` test, which spawns cmd.exe,
  reads its output over the channel, checks its exit status and closes the
  console. That test inherits the whole parent environment; `kobo stream`
  passes an allow-list instead, whose Windows additions are unit-tested
  but have not run a real command. Interactive use against a real device
  is UNVERIFIED until run from a physical Windows machine.

UNVERIFIED on Windows (compile clean, unit-tested where noted, but not yet
run end-to-end on a real Windows machine):

- `kobo sync` (dedicated Syncthing orchestration). Unit tests pass in CI;
  a full sync against a device has not been run from Windows.
- Device communication (ssh/scp to a reader) from Windows: expected to
  work with an installed OpenSSH client, not yet exercised.
- `kobo setup` end to end on a reader: one tester installed from Windows
  and the menu entry did nothing when tapped, before the launch bootstrap
  was normalized to LF. The fix has not been re-run on a reader.

- `kobo ui` and the `kobo apps` verbs that write to a mounted reader. Their
  tests that need no Unix shell run in CI; opening the default browser, the
  page itself in a Windows browser, and installing an app onto a reader's
  FAT volume from Windows have not been run on a real Windows machine.

- The browser companion service. `kobo ui` starts the same CLI in the
  background and opens a one-use link. Test closing the terminal, reopening
  the service, and enabling and disabling launch at login on a Windows PC.
  This uses the same unsigned executable described below.

Not done on Windows yet:

- Ejecting the reader. `kobo setup` writes everything and then asks the
  owner to eject it from File Explorer, as it does under WSL.
- Raw keyboard mode for `kobo stream` on the local console: it is set with
  `stty`, which Windows lacks, so typed input stays line-buffered there.

Unsupported on Windows by design:

- Kernel ioctls, framebuffer and input device access (there is no Kobo
  panel behind a Windows host); these return explicit Unsupported errors.
- Device-side `device-write` crates (`kobo-hal` with the feature, the
  `kobo-tap`/`kobo-guard`/`kobo-handoff`/`kobo-smoke` binaries) are ARM
  Linux device software; they are not built for Windows at all.

### The Windows build is not signed

`kobo.exe` carries no Authenticode signature. Nothing in a Cobalt release is
signed with a certificate Windows recognises; the only signature is the
project's own, over the release manifest that lists each archive's length
and SHA-256. Before running it, know what that means:

- **Smart App Control**, where it is on, blocks unsigned programs it has no
  reputation for, however they arrived, and has no way to allow one program.
  On such a PC `kobo.exe` does not run.
- **Microsoft Defender SmartScreen** shows "Windows protected your PC" when
  an unsigned program that was downloaded with a browser is started from
  File Explorer. It does not check a program started from a terminal.
- **Antivirus**, Defender included, sometimes flags new unsigned programs on
  behaviour alone. `kobo.exe` writes to removable drives and starts `ssh`,
  which is the kind of behaviour they look for.

Do not turn any of these off to run it. A warning that is wrong about this
build is still right to be there for everything else on the computer. If
`kobo.exe` is blocked, the [browser installer](INSTALL.md#option-1-install-from-the-browser)
sets up a reader from Edge or Chrome without it, and a Mac or Linux computer
runs the same commands.

What you can do is check that the archive you have is the one the project
published. The steps below follow the [signed bootstrap](INSTALL.md#signed-bootstrap)
that is used on macOS and Linux, written for Command Prompt with the
`curl`, `ssh-keygen` and `certutil` that Windows 10 and 11 include. They are
UNVERIFIED in this document's sense: they have not been run on a real
Windows machine. Take the signer line from a copy of this guide you already
trust, not from the release you are checking.

```bat
set v=X.Y.Z
set base=https://github.com/BandarLabs/Cobalt/releases/download/v%v%
curl -fsSLO %base%/cobalt-host-manifest.txt
curl -fsSLO %base%/cobalt-host-manifest.txt.sshsig
curl -fsSLO %base%/kobo-%v%-windows-x86_64.tar.gz
echo cobalt-release ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIL7XUR3p+tvPgftO/kRbigc8gagzP2RBDG3tWIu/1KXe> allowed_signers
ssh-keygen -Y verify -f allowed_signers -I cobalt-release -n cobalt-host-release -s cobalt-host-manifest.txt.sshsig < cobalt-host-manifest.txt
findstr /b /c:"host windows-x86_64" cobalt-host-manifest.txt
certutil -hashfile kobo-%v%-windows-x86_64.tar.gz SHA256
```

A beta release is under `beta-v%v%` instead of `v%v%`. `ssh-keygen` must
answer `Good "cobalt-host-release" signature`. The `findstr` line then shows
the archive's name, its length in bytes and its SHA-256, and the digest
`certutil` prints must be that SHA-256. If either check fails, do not run
what you downloaded.

After verification, extract the archive and keep the files together.
From Command Prompt in the extracted folder, run `kobo.exe ui` to open
Cobalt in your browser. Closing the tab leaves the service running. Use
`kobo.exe daemon stop` to stop it. Keep `flashcards-import.exe` beside `kobo.exe`. Open
**Reader tools → Flashcards** to import a deck.

### Link a Kobo installed from the browser

The USB browser installer installs Cobalt on the reader but does not install
this computer's SSH key. The portable Windows host archive also does not
contain the device archive or its signed release metadata. In that case the
companion can show a connected reader and allow removal, but cannot offer
**Link this computer**, and unplugging returns to Setup.

Use the **stable Windows release** of `kobo.exe` (a version from a
`vX.Y.Z` release, not `beta-vX.Y.Z`). The helper downloads the matching
stable device archive; a beta executable may result in HTTP 404. Verify
and extract the stable Windows host archive as described above.

Download just the [Windows setup helper](../tools/windows-setup.ps1):
open its GitHub file page, choose **Raw** (or **Download raw file**), and
save the file as `windows-setup.ps1`. No repository checkout is required.
Review the script from the trusted Cobalt repository before running it.

Open PowerShell in the folder where you saved the script:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File ".\windows-setup.ps1" -KoboExe 'C:\path\to\kobo.exe'
```

This execution policy applies only to the new PowerShell process; it does
not change your system or user policy.

The helper verifies the manifest using the already verified `kobo.exe`,
checks the device archive's length and SHA-256, and launches the browser
companion with `ui --release-dir`. It does not modify the connected reader.
If Cobalt is already open, close the old tab and use the new window.

On your Kobo, return to the stock reader, connect USB and tap **Connect**.
Choose **Link this computer** in the companion (or **Install Cobalt** if
Cobalt is not installed), review the plan, and confirm. Setup preserves app
data and unrelated NickelMenu entries, but replaces the reader's existing
SSH authorized keys with the key for this computer. Eject using File
Explorer, let the reader restart, then open Cobalt on the same Wi-Fi and
follow the pairing instructions. If setup ends without saving a reader, run
`kobo.exe pair` from the directory containing the executable. Verify the
reader is discoverable with `kobo.exe readers find`.

Use `-PrepareOnly` to download and verify the release without opening the
companion. To run setup directly rather than using the browser, use
`kobo.exe setup --release-dir PATH` with the printed release directory.

### Where the host tools keep their files

Keys, saved readers, receipts, the Sync home and the trust roots live under
the home directory, exactly as on Unix. Windows shells do not set `HOME`, so
`kobo_abi::home_directory` reads `HOME` when it is set and `USERPROFILE`
otherwise. The files therefore land under the account's profile, whose ACL
is what keeps them private on Windows. Pointing `HOME`, `KOBO_CONFIG_DIR` or
`KOBO_SYNC_HOME` outside the profile gives up that protection, because
nothing on Windows narrows the inherited ACL the way `0600` does on Unix.

### OpenSSL for Paperterm and Sidekick

Pairing Paperterm and starting Sidekick need OpenSSL to create the computer's
TLS identity. The companion uses OpenSSL on PATH, Git for Windows' bundled
`usr/bin/openssl.exe`, or a standard OpenSSL installation. A per-user Git for
Windows installation is also detected. An explicitly installed executable
can be selected with `KOBO_OPENSSL` set to its absolute path.

Install [Git for Windows](https://gitforwindows.org/) or OpenSSL if none is
available. There is no need to change the system PATH, reinstall Cobalt or
disable Windows security. Reopen the companion after changing its environment.

### Known boundary: the simulator channel on Windows

On Unix the local app channel is a Unix-domain socket with owner-only mode
bits: only the owner's processes can connect. On Windows it is a loopback
TCP listener whose port is written to an exclusive address file at the
socket path. Any process running as any local user can in principle connect
to a loopback port. The address file inherits the user-profile ACL, which
limits casual discovery, but this is a genuinely weaker boundary than the
Unix socket and is recorded here rather than smoothed over. Hardening
options (per-connection token handshake) are under consideration.

### Weaker guards on Windows

Each of these is named in a code comment at its site; collected here so the
list cannot drift from the code:

- `open_read_nofollow` is check-then-open on Windows, not the kernel's
  atomic `O_NOFOLLOW` refusal: a symlink swapped between the check and the
  open is followed.
- `kobo sync` verifies a mapping by canonical path only; std on Windows has
  no device/inode identity, so a delete-and-recreate at the same path is not
  detected.
- `kobo exports` receive checks the file was not swapped by size and
  modification time instead of device/inode; a same-size rewrite within one
  timestamp tick is not detected.
- Application sandboxing (`kobo_abi::sandbox`) does not run on Windows:
  there is no fork/exec boundary to hook, so simulated applications spawn
  unsandboxed rather than behind a pretend boundary.
- POSIX mode-bit privacy (0600/0700) has no Windows form; files and
  directories rely on the user-profile ACL, which scopes them to the owning
  account. No site silently pretends to have set mode bits.

## Device-side binaries (ARM Linux, musl)

Verified by emulation (qemu-arm on every push, job `device-emulated`):

- `cargo test` suites for kobo-abi, kobo-hal, kobod, kobo-tap, kobo-guard,
  kobo-handoff and kobo-smoke, built for armv7-unknown-linux-musleabihf.
- Execution smoke: each built device binary is invoked under qemu-arm, so
  artifacts are proven to run, not just to link.

Named emulation skips (qemu-user cannot meet the assumption):

- kobo-abi `a_program_started_on_a_terminal_answers_what_is_typed_at_it`:
  qemu-user answers EPERM to posix_openpt because the runner's devpts is
  not emulated. Skipped only when the job sets KOBO_QEMU_EMULATED; the real
  target has devpts and the test runs there.

Still UNVERIFIED on real hardware even where emulation passes:

- Framebuffer, panel refresh and touch input ioctls against a real kernel.
- Nickel/Qt integration, suspend/resume timing, Wi-Fi firmware behavior.
- Anything timing- or signal-sensitive can behave differently under
  emulation; emulation-green is not device-green.

## Keeping this honest

- Every Windows or emulated path above either runs in CI or is named here.
- A test that cannot run on Windows or under qemu is skipped with a `cfg`
  attribute and a comment giving the reason; the skip is visible in source.
- When a path is verified on a real Windows machine or a real device, this
  document is updated in the same commit that records the evidence.
