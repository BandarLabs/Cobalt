# App Store publishing

Cobalt platform releases and Store app releases are separate:

- Tagged `v*` releases publish the USB-installable Cobalt platform package.
- Every accepted merge to `beta` runs the app publishing workflow.
- `.github/workflows/apps.yml` publishes signed **beta** packages only.
- Stable apps are promoted from the exact physically tested beta packages by
  the `promote-beta-apps` workflow; they are not rebuilt from `main`.
- App-only changes do not require a Cobalt version bump or platform update.
- Every changed app package requires a new app version, including changes from
  a shared SDK or protocol dependency.

Readers on the default **Stable** update channel use:

- `https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog-v2.json`
- `https://github.com/BandarLabs/Cobalt/releases/download/app-catalog/cobalt-app-catalog-v2.json.sig`

Runtimes up to 0.3.33 read `cobalt-app-catalog.json` and its `.sig` from the
same release instead. That file is the same catalog, signed separately, with
each app's mark replaced by a glyph those runtimes draw, because they refuse a
whole catalog over a glyph name they do not know. The replacement for each
mark is fixed in `kobo_app_store` (`MARKS` in `model.rs`), and an entry may
wear a mark only when it requires 0.3.34 or later, so those runtimes never try
to install a bundle that differs from its entry. A runtime from 0.3.34 falls
back to the earlier file only when the release has no `cobalt-app-catalog-v2.json`,
and installs from it by accepting a bundle whose manifest differs from its
entry in that stand-in glyph alone.

Readers whose owner chooses **Beta** under **Settings ▸ Software update** use
the isolated `app-catalog-beta` release instead. Its catalog and detached signature are
cached separately from Stable, and both channels are verified with the same
public Ed25519 release key. Switching back to Stable changes future refreshes
only: installed apps are not removed or downgraded. A higher beta app version
remains installed until Stable publishes a strictly newer version.

## Install links

Each catalog app also has a shareable page at
`https://bandarlabs.github.io/Cobalt/apps/<app-id>/`. A reader can link a
browser without creating an account:

1. Open **App Store** on the Kobo and tap **Link a browser** in the top bar.
2. Scan the QR code, or open the displayed address and enter its pairing code
   and verification key.
3. Choose **Install** on an app page.

The browser encrypts the app identity for that Kobo before sending it. The
relay cannot read the request, and it never receives package URLs or signing
keys. `kobod` resolves the identity through the signed catalog and performs the
same package verification as an install started on the device.

The relay is not trusted with installs. During pairing the browser registers
its own signing key, and the Kobo pins that key only while its pairing window
is open. The QR link carries the device key fingerprint and a pairing secret
in the URL fragment, which never reaches the relay. Manual entry uses the same
values through the displayed verification key. Both paths prove the browser
saw the device screen and detect a substituted device key. Every later install
request is signed by the pinned browser key and seals a unique request
identifier and timestamp inside the encrypted envelope, so the relay cannot
mint, alter, or replay install commands.

Install requests wait for up to 72 hours. If the Kobo is offline, open Cobalt
App Store after reconnecting to process the queue. The result distinguishes a
new install, an update, an app already at the current version, an app included
with Cobalt, an app unavailable from the current catalog, and an app that
requires a newer Cobalt release. In the last case the device reports the exact
minimum release and does not download or run the app.

Use **Disconnect all** on the Kobo to revoke every linked browser. With SSH
enabled, the host maintenance command can do the same:

```sh
kobo app-link unpair --device <reader-address>
```

## Registry

Store apps are workspace packages, each declared by its own
`apps/<app-id>/cobalt-app.json` (or `examples/<app-id>/cobalt-app.json` for an
app bundled with Cobalt). `node tools/collect-app-registry.mjs --out PATH`
assembles them, with the base entries in `apps/catalog.json`, into the
registry the `kobo app-*` commands read. The registry supplies public
metadata; binary size and SHA-256 are calculated from the exact ARM release
binary during publishing.

`tools/protocol-minimums.json` maps SDK protocols and newer capabilities to
their first compatible Cobalt release. A future protocol cannot publish until
that Cobalt-owned policy is updated.
`minimum_cobalt_version` must cover both the SDK wire protocol and the runtime
services used by the app. The first Cobalt release for each protocol is listed
in `tools/protocol-minimums.json`, and the publishing check rejects a lower
value. It also rejects a release in that list that shipped with an earlier
protocol: if a release goes out without your change, name the next one. Newer runtimes keep accepting older protocols, so installed apps, their
state and their secrets keep working after a Cobalt update.

Apps bundled with Cobalt are registered too. They appear as installed in App
Store and can be updated, removed and reinstalled through the same signed
channel. Settings and Terminal are the exception: they are part of Cobalt and
cannot be removed.

See [CONTRIBUTING_APPS.md](CONTRIBUTING_APPS.md) for the contribution format.

## Publishing workflow

Developers open app pull requests against `beta`. After a tested beta merge,
`.github/workflows/apps.yml` runs on pushes to `beta` and publishes only the
isolated `app-catalog-beta` release. Stable is changed solely by the protected
exact-byte promotion workflow. Beta publication:

1. Validates the registry and works out which apps to build: new apps, and
   apps whose own package directory or public listing changed since the
   source the published catalog was built from. If nothing in the catalog
   changed, later jobs are skipped successfully and the fixed release is
   untouched.
2. Builds each of those Cargo packages on a separate runner.
3. Rejects binaries that are not static ARM hard-float executables with a real
   executable load segment.
4. Uploads exactly one immutable artifact from each app runner.
5. Downloads those artifacts on a fresh runner that has not executed app code.
6. Requires a new app version for every app it built. A change to the
   platform under the apps (shared crates, `Cargo.lock`, the toolchain) asks no
   app for a version: see "Platform changes keep published apps" below.
7. Fetches the published package of every app it did not build, checks it
   against the published catalog, and signs the new catalog over the new
   packages and those kept ones. A kept package is verified with the release
   key and must still be the registered app: same version and listing, and a
   minimum Cobalt version no newer than a fresh build would need.
8. Uploads only the new app bundles plus the catalog, signature, and
   publication provenance on the fixed release for the branch's channel.

### Platform changes keep published apps

An app built against an older platform keeps working on a newer one. The
runtime reads every app protocol back to the oldest one a published app
speaks (`ACCEPTED_VERSIONS` in `kobo-protocol`), the way a phone runs an app
built for an older system. So a platform change does not rebuild the Store
apps. Each keeps its published package byte for byte, under the same version
and the same minimum Cobalt version, and a reader on an older runtime keeps
being offered what it could install before.

An app picks up platform changes when it next publishes a version of its own:
it is then built from the platform as it is, and its minimum Cobalt version
is derived from the current protocol. When a platform fix has to reach an app
sooner, a security fix in shared networking code for example, give that app a
new version and release notes.

Raising the oldest protocol the runtime accepts would strand the kept
packages that speak it, on readers and in the catalog. Give those apps new
versions first.

The workflow uses the protected `COBALT_APP_SIGNING_SEED` secret. Publishing
fails if the seed does not derive the public key pinned in released runtimes.

For local release validation:

```sh
node tools/collect-app-registry.mjs --out target/app-registry.json
kobo app-release \
  --registry target/app-registry.json \
  --seed /secure/cobalt-app-signing-seed \
  --out dist/apps \
  --base-url https://github.com/BandarLabs/Cobalt/releases/download/app-catalog
```

## Test before a version release

A local Clara BW can run the complete flow without a tagged Cobalt release:

1. Install or deploy the current development platform build with `kobo setup`
   over USB or `kobo deploy --device <address>` over SSH.
2. Build signed app assets with `kobo app-release`.
3. Upload those assets to the fixed `app-catalog` release with
   `gh release upload app-catalog dist/apps/* --clobber`.
4. On the reader, refresh App Store and test install, update, uninstall, and
   reinstall.

This does not create a `v*` platform tag. Updating `app-catalog` affects every
reader already running a Store-capable development build, so use it only with
reviewed assets signed by the production app key.

Use `app-catalog-beta` for beta testing instead; it cannot overwrite the
Stable catalog.

## Runtime verification

The catalog signature covers canonical catalog JSON. Each entry fixes the
package HTTPS URL, size, and SHA-256. Each package contains:

- Format magic and version
- Canonical manifest length
- Detached Ed25519 manifest signature
- Canonical manifest
- One executable byte string

The format contains no archive paths, links, scripts, or root filesystem
members.

Catalog JSON and signature are cached as one directory transaction. Installed
apps retain `manifest.json.sig`. Every capability lookup and launch re-verifies
the signed manifest and installed binary.

## Paid delivery later

Public GitHub assets cannot enforce payment. A future paid service can keep the
same signed package format while QR activation and Stripe checkout grant a
device entitlement and short-lived package URL.
