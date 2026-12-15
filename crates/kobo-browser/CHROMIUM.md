# Optional JavaScript rendering for Browse

The reader can ask a paired computer to open a public page in an installed
Chrome or Chromium and return a static HTML snapshot. The reader still lays
out text, turns pages, follows links and keeps history. JavaScript runs only
on the computer. Interactive scripts do not keep running after the snapshot.

Use a Browse build with companion support and matching builds of the CLI
and Sidekick helper. On the computer install Node.js 20 or later and Chrome
or Chromium. Cobalt bundles neither. If automatic detection misses them,
set KOBO_NODE and KOBO_CHROMIUM to the executable paths before starting the
helper.

1. Run `kobo sidekick init --browser` with the reader connected. The usual
   Sidekick setup also pairs the other companion apps. Add `--tailnet` to
   use only the Tailscale name or `--sim` to pair the simulator.
2. Follow any certificate restart instructions, then run `kobo sidekick run`.
3. Open Browse. Eligible pages use Chromium first. If the helper is absent,
   busy, slow, or returns an unusable page, Browse requests it directly.
   A page that also fails directly follows the usual offline and retry rules.
4. To stop sharing page addresses, run `kobo sidekick init --no-browser`
   for that reader and reopen Browse.

The reader sends the HTTPS page URL over paired TLS. Paths can include
private information. Pages with queries, local names, IP literals or
nonstandard ports stay on the reader. Fragments are stripped before sharing.
The helper uses a separate random token, one temporary browser profile per request,
a public IPv4 HTTPS proxy,
one render at a time and a 512 KiB snapshot limit. A redirect to another
origin falls back to direct browsing. The helper never receives the
reader's cookies, credentials or POST bodies. Like native pages, a returned
snapshot may be cached by the reader.

See the [100-page benchmark](../../tools/browser-benchmark/README.md) for
repeatable checks with and without the helper.
