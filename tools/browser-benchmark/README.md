# Browse readiness checks

Each row of [urls.tsv](urls.tsv) has a stable ID, a public URL, a short text
marker and a task to try on the reader. The first 30 cases focus on native
HTML, the next 30 on layout and scripts, the next 25 on JavaScript, and the
last 15 on limits and recovery. Some JavaScript examples already include
useful server-rendered HTML.

Run from this directory with Python 3.9 or later.

```sh
python3 run.py check
python3 run.py direct > direct.tsv
python3 run.py sidekick --ids 23 61 62 63 64 70 97 98 99
python3 run.py sidekick > sidekick.tsv
```

The direct probe makes ordinary HTTP requests from the computer. It looks for
markers in the first MiB, ignoring script, style, title and template contents.
It cannot tell whether the reader draws that text. A missing marker can also
mean that a site changed, redirected or served a consent page.

The second probe needs a [paired Sidekick](../../crates/kobo-browser/CHROMIUM.md)
running on this computer and an installed Chrome or Chromium. It connects to
loopback over TLS on port 9331 (override with `--port`) and reads the pairing
files from the same configuration directory as Sidekick. Run one probe at a
time. Query strings and HTTP URLs skip the helper. Fragments stay local.
The results contain status, elapsed seconds, bytes inspected and marker
presence. A 503 asks Browse to load the page directly. The reader can also
fall back before a late response arrives. A marker match alone proves neither
visual fidelity nor a working interactive app.

## On the reader

1. Record the build, device, orientation and text size. Compare the page with
   desktop Chrome at the same CSS width. Check the address, contrast, margins,
   missing glyphs, links and page turns. Perform the task in the final column.
2. Repeat unpaired, on LAN, over Tailscale and after stopping Sidekick during
   a request. Verify one history entry, no helper error and a working Back
   button. Check case 061 against 029 to distinguish script output from HTML.
3. Sample browser RSS, peak RSS and system available memory before opening,
   after each page turn and on return to the launcher. Repeat a short sequence
   with images and a long document to distinguish cache growth from leaks.
4. Keep separate results for load, visual quality and interaction. Note the
   final URL, elapsed time to readable content, fallback reason if known,
   memory high-water mark and screenshot. Record simulations separately from
   physical panels. Skip logins, purchases and form submissions.
