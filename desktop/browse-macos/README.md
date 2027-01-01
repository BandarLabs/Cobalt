# Smalt

A web browser for the Mac, on the page engine of Browse.

Smalt is an early version. Some sites won't work, and it may crash. Its security
has not been reviewed by outside experts. Use another browser for banking,
payments and work you can't afford to lose.

To build and start it:

    desktop/browse-macos/build.sh --open

It needs Apple's command line tools (`xcode-select --install`) and Rust
(<https://rustup.rs>).

## Location for this page

On an HTTPS page, open the page's contextual menu and choose **Location
for This Page…**. Enter latitude, longitude and an optional radius in
metres, then try the site's location button. The default is 10 km. Sites
receive the exact point entered, so choose an approximate point to share
a general area. Use **Stop Sharing** in the same menu to withdraw access.
The grant lives in that document and expires on reload.

**Use Mac Location** requests one estimate from macOS. The system may use
network services. Smalt rounds to a tenth of a degree and shows a radius
of at least 25 km. Review the suggestion and choose **Share** to send it
to this page. Manual entry works with Location Services disabled.
