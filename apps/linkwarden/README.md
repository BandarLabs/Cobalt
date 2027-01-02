# Linkwarden

Read and search the links you saved in your Linkwarden library, on a Kobo.
Not affiliated with Linkwarden. This is an independent client for Linkwarden's
public REST API. It copies no Linkwarden code and uses no Linkwarden artwork.

The app is read-only. It never changes, archives, pins or deletes a link.
It lists links Linkwarden has made a readable copy of, so a link saved as a
PDF or image, or one whose readable copy has not been made yet, does not
appear.

## Requirements

Works with Linkwarden Cloud (`https://cloud.linkwarden.app`) and self-hosted
Linkwarden, over HTTPS or, on your home network, plain http. It uses the `/api/v1/search` and `/api/v1/archives`
routes, not the deprecated `/api/v1/links` list, so it keeps working when a
server sets `DISABLE_DEPRECATED_ROUTES=true`.

## Setup

1. Set up the reader once over USB, if you have not already: `kobo setup`.
2. In Linkwarden, create an access token under Settings, Access Tokens.
3. Connect from your computer:

   ```sh
   kobo connect linkwarden
   ```

   It asks for the server (subpaths work) and the token, typed without
   being shown. It checks the token against Linkwarden, installs it bound to
   that one server, and saves the server in the app. Open Linkwarden, or tap
   **Check again** if it is already open.

Or type the address and token on the reader: enter the address, tap **Next**,
then enter the token in the account form. Use **More, Account** to replace it.
Replacing a token does not revoke the old one: revoke unused tokens in
Linkwarden settings.

## Reading and storage

- Home: the newest links with a readable copy, from the latest batch the
  server returns.
- Search: matches names, addresses, descriptions and tags, paged in the
  batches the server returns.
- Reader: the sides of the page turn it and a touch at the top brings the bar
  back. Type size and light are under the controls, and the place is kept.
- Pinned links show a bookmark mark. Each row shows the site, collection and up to two tags.
- Links you open are kept on the reader (up to 240 KiB each) and the last
  list is kept, so both open without Wi-Fi.

## Credentials and licensing

The token never reaches the app. The runtime holds it, binds it to the one
server you entered, and the policy allows it only on read requests for the
list, search and readable-copy routes. The app is AGPL-3.0 like the rest of
Cobalt. Linkwarden is also AGPL-3.0; nothing from it is bundled.

The listing images are native Cobalt renderer snapshots at Clara BW size, made
with `tools/review-captures/apps/linkwarden/scenario.rs`. They show public-domain
text (Henry David Thoreau, Walden, Project Gutenberg #205) fed to the unmodified
app as sample Linkwarden replies. They are not device-test or simulator evidence.
