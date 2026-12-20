# Dropbox for Cobalt

Copy books from your Dropbox app folder over Wi-Fi. After setup, the computer can stay off.

1. Install the matching runtime and Dropbox app. Keep the reader awake on Wi-Fi.
2. On the Mac, open the app's setup page, choose **Connect** and continue in your system browser. The CLI equivalent is `kobo connect dropbox`. Add `--reader NAME` to choose a saved reader.
3. Approve access, then put books in the new folder under **Apps** in Dropbox. Its name comes from the developer registration.
4. Open Dropbox on the reader and choose Refresh. Tap a title or choose **Sync all**. Open Books to read saved copies offline.

Imports include subfolders. Cobalt accepts DRM-free EPUB, PDF, Markdown, HTML and plain text up to 64 MiB each. The list is bounded at 2,000 supported files. Downloading a new revision keeps earlier copies. Deleting a remote file leaves your books intact. Sync is manual and one-way. It does not upload notes or reading history.

**Disconnect** removes this reader's saved authorization. To revoke access at Dropbox as well, remove the app in [Connected apps](https://www.dropbox.com/account/connected_apps). Protect the reader and its backups. A local refresh token is sensitive even though the app key is public.

## Maintainer setup

1. From a project-controlled account, go to the [Dropbox App Console](https://www.dropbox.com/developers/apps) and create a scoped app. Choose **App folder**. Pick a unique app name for the folder people will see.
2. Enable `files.metadata.read` and `files.content.read` in Permissions and submit. Leave write permissions off.
3. In Settings enable public clients for PKCE. Register exactly `http://127.0.0.1:43781/callback` as the redirect URI.
4. Build the CLI with the public App key, including the CLI bundled with the Mac app.

   ```sh
   COBALT_DROPBOX_APP_KEY='your-public-app-key' cargo build --release --locked -p kobo-cli
   ```

5. Test with a development account, a new upload, an offline reopening, a revoked grant and a reconnect. Apply for [production approval](https://www.dropbox.com/developers/reference/developer-guide) before broad distribution.

Do not supply the App secret or a generated user token. Cobalt uses [authorization code with PKCE](https://developers.dropbox.com/oauth-guide) and requests offline access. An ephemeral verifier and state bind the browser response to the local client. The client provisions the selected reader through Cobalt's existing account transport. The reader runtime owns the grant and confines downloads to the provider's [file API](https://developers.dropbox.com/dbx-file-access-guide). No Cobalt sign-in server is required.
