# Smalt for Linux

A web browser on the page engine of Browse, with GTK 4 and libadwaita.

Smalt is an early version. Some sites won't work, and it may crash. Its security
has not been reviewed by outside experts. Use another browser for banking,
payments and work you can't afford to lose.

To build it:

    desktop/browse-linux/build.sh

It needs Rust (<https://rustup.rs>), GTK 4.14, libadwaita 1.5, EGL, OpenGL and
bubblewrap. That is Ubuntu 24.04, Debian 13, Fedora 40 or anything newer.

    sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev \
        libegl-dev libgl-dev bubblewrap

Pages run in bubblewrap, which has to be allowed to make namespaces for users.
What you visited and what you marked is kept in `~/.local/share/smalt`.
