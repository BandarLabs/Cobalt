# Google Drive for Cobalt

Use Wi-Fi to bring books into Books and keep local copies for offline reading. The computer can stay off after setup.

1. Create **one** folder called **Cobalt** at the top level of My Drive and add books to it. Subfolders work too.
2. Install the matching runtime and Google Drive app. Keep your reader awake on Wi-Fi.
3. Choose **Connect** on the app's setup page in the Mac app or run `kobo connect google-drive`. Add `--reader NAME` to pick a saved reader. Sign in with Google in your normal browser.
4. Open Google Drive on the reader and tap **Refresh**. Tap a title or **Sync all**, then open Books.

Google grants read access to **all Drive files**. Cobalt searches for the Cobalt folder and lists books beneath it. The read-only scope lets the reader discover files you add later without a computer or a file picker. This folder limit is enforced by Cobalt. A stolen refresh token can grant broader access. Keep the reader, its USB storage and backups private. For a smaller exposure, use a dedicated account.

The app imports DRM-free EPUB, PDF, Markdown, HTML and plain text, up to 64 MiB per file, 2,000 supported books and 50 listing requests per refresh. It skips shortcuts and Google-native documents. Export those to a supported format first. A new revision gets its own copy. Sync is manual and one-way. Removing remote files leaves downloaded books intact.

**Disconnect** forgets the reader's grant. You can also revoke access under [Google Account connections](https://myaccount.google.com/connections).

## Maintainer setup

1. In a project-controlled [Google Cloud project](https://console.cloud.google.com/), enable **Google Drive API**. Configure Google Auth Platform branding, support contact, audience and test users.
2. In **Data Access**, request `https://www.googleapis.com/auth/drive.readonly`. This is a [restricted scope](https://developers.google.com/workspace/drive/api/guides/api-specific-auth). Plan for verification before public release. Testing-mode authorizations can expire after seven days.
3. Under **Clients**, create a **Desktop app** OAuth client. Build the CLI, including the copy bundled with the Mac app, with the public client ID.

   ```sh
   COBALT_GOOGLE_CLIENT_ID='your-id.apps.googleusercontent.com' cargo build --release --locked -p kobo-cli
   ```

   Set the other provider's public key in the same build to enable both.

4. Test consent, exchange and refresh with the registered client. Check a new upload, a nested folder, a same-size edit, a disconnect and a revoked grant before release.

Cobalt uses [desktop OAuth with PKCE](https://developers.google.com/identity/protocols/oauth2/native-app), a loopback callback on an ephemeral port and offline access. The CLI supplies only the public ID and provisions the selected reader using its existing account transport. Never commit a downloaded client JSON file, client secret or personal token. The runtime uses [folder searches](https://developers.google.com/workspace/drive/api/guides/search-files) and [file downloads](https://developers.google.com/workspace/drive/api/guides/manage-downloads). No Cobalt sign-in service is required.
