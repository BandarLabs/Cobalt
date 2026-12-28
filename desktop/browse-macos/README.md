# Smalt

A web browser for the Mac, on the page engine of Browse. To build and start it:

    desktop/browse-macos/build.sh --open

It needs Apple's command line tools (`xcode-select --install`) and Rust
(<https://rustup.rs>).

## Saved passwords

In a regular window, enter your username and password and press Return or
click the form's submit button. Smalt offers **Save Password** or **Update
Password** in a bar above the page. The offer appears on submission, before
Smalt knows whether the site accepted your login. Check the site and account
before saving. Choose **Not Now** to dismiss it. The offer expires after a
minute.

On a later visit, click or Tab into either field, select your account and
choose **Fill Password**. Authenticate with Touch ID or your Mac password.
Smalt leaves submission to you. **Remove…** deletes the selected login after
confirmation. Turn off **Settings → Passwords** to stop offers. Clearing
history or cookies leaves saved passwords in the local macOS login keychain.

This first version supports top-level HTTPS forms with one username or email
field, one password field and a POST action on the same origin. A different
port or subdomain has its own logins. Private windows, embedded forms,
multi-step logins, registration and password-change forms marked
`new-password`, one-time codes and forms that disable autocomplete are
excluded. There is no password import, cloud sync or passkey support.

### Running the tests

From `desktop/browse-macos`, run `cargo test --locked --manifest-path engine/Cargo.toml`
and `SMALT_DATA="$(mktemp -d)" swift test`. To include the macOS Keychain
tests, also set `SMALT_TEST_KEYCHAIN=1` for the Swift command. These tests
create and delete disposable items under unique `.invalid` domains.
