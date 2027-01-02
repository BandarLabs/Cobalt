# Cobalt documentation

## Using Cobalt

<p>
  <img src="media/site/apps/store.png" width="31%" alt="Books and audiobooks in the Cobalt Store">
  <img src="media/site/apps/settings/update.png" width="31%" alt="Software update and update options">
  <img src="media/site/apps/settings/app-storage.png" width="31%" alt="Space used by Audiobooks and its downloads">
</p>

In [Settings](../examples/settings/README.md), open **Storage** to see which apps
use the most space. Tap an app to see how much space its downloads and other
data take up. These Clara BW simulator screens use sample data.

- [Installing Cobalt](INSTALL.md): browser, terminal and manual installs, updates, recovery and removal.
- [Use the Mac app or browser companion](companion-cli.md#the-companion-window)
- [Edit Deck pages, import Anki decks and connect app accounts](companion-cli.md#deck-flashcards-and-app-accounts)
- [Send files, sync folders and set up Sidekick from the command line](companion-cli.md)
- [Offline dictionaries](DICTIONARIES.md)
- [Flashcards package compatibility](FLASHCARDS_COMPATIBILITY.md)

## Building apps

- [SDK guide](../SDK.md): the full application SDK reference.
- [Contributing an app](CONTRIBUTING_APPS.md): layout, metadata, tests and review.
- [Cobalt Store publishing](APP_STORE.md): signed packages, the catalog and updates.
- [Simulator checks](SIMULATOR_CHECKS.md): scripted runs across the catalog.
- [OPDS in Cobalt](OPDS.md): the shared book-catalog client.

## Working on Cobalt

- [Developing Cobalt](DEVELOPING.md): building and testing the platform.
- [Working with a real reader](DEVICES.md): the device support matrix, connecting and diagnostics.
- [Porting to another Kobo](PORTING.md)
- [Release train](RELEASE-TRAIN.md): how `beta` and stable releases are published.
- [Publishing the SDK crates](../PUBLISHING.md)
- [Wi-Fi handoff trace](WIFI_HANDOFF_TRACE.md): an attended diagnostic mode.
- [Credential routes declared by the app](CREDENTIAL_ROUTES.md): a proposal
  for moving per-service credential policy out of the platform.

## Project

- [Contributing](../CONTRIBUTING.md)
- [Roadmap](../ROADMAP.md)
- [Security policy](../SECURITY.md)
- [Third-party licences](../THIRD-PARTY.md)

`quality/` and `testing/` hold test evidence and review records. They are kept
for maintainers and are not published on the website.
