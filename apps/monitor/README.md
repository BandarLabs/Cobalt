# Monitor

An activity monitor for the reader. It shows what is running, how hard each
program is working the processor, and how much memory it holds, and it
refreshes once a second.

- **Processes**: every running program, sorted by CPU, memory, PID or name.
  Tap the active sort again to reverse it. CPU on a row is a share of one
  core, so a program using both cores of a two-core reader shows 200%.
- **CPU**: use of the whole processor and of each core, the core count, load
  averages, and uptime.
- **Memory**: memory in use and available, swap when there is any, and the
  three programs holding the most.

**Pause** on the top bar holds the screen still, which is kinder to an e-ink
panel than a redraw every second. Nothing is read while the app is in the
background.

It is read-only: it cannot stop or change a process.

## How it reads the system

Apps cannot open `/proc`, so this uses the `system-monitor` capability. The
runtime reads the kernel's counters and returns a snapshot (up to 256
processes). Use is measured between two snapshots, so the first one shows no
use. The simulator returns a fixed made-up set of programs.

Device-unverified: not yet run on a physical reader, so the real refresh cost
of a one second cadence on glass is not known.
