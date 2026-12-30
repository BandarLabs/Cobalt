# Smalt on Ubuntu

This preview uses the same Rust broker, page process, JavaScript engine, renderer and network client as Smalt on macOS. The window uses GTK 3 and the layout of the Swift toolbar. GTK handles input methods, file dialogs and window management. The window and the isolated WebGL process can use different graphics drivers.

## Build and run

Ubuntu 22.04 x86-64 was used for development. From the repository root with the Rust toolchain installed, install the Ubuntu dependencies and build.

```sh
sudo apt install build-essential pkg-config libegl-dev libgl-dev bubblewrap \
    python3-gi python3-gi-cairo gir1.2-gtk-3.0 fonts-noto-color-emoji
desktop/browse-ubuntu/build.sh
tar xzf target/ubuntu/smalt-release-amd64.tar.gz -C target/ubuntu
target/ubuntu/smalt/smalt --private https://example.org/
```

The build also produces a Debian package for desktop integration. Use PROFILE=quick for development. Keep the Python modules, icon, compositor and engine together when moving the standalone browser. Normal windows keep their data under the XDG data directory in smalt. SMALT_DATA overrides this directory. Private windows use an in-memory profile. Avoid running multiple independent instances against one persistent profile.

Use Ctrl+L to focus the address bar, Ctrl+T and Ctrl+W for tabs, Ctrl+Shift+T to reopen a tab, Ctrl+Shift+N for a private window, Alt+Left and Alt+Right to navigate, Ctrl+F to search, Ctrl+D to bookmark, and Ctrl with +, − or 0 to zoom or reset. Report a Problem saves a local report with the URL. It does not upload anything.

## Profile-guided Linux build

For a native release trained on a local library search page, install Rust’s
matching profile tool and select the optional `pgo` build.

```sh
rustup component add llvm-tools-preview
PROFILE=pgo desktop/browse-ubuntu/build.sh
```

This compiles the engine twice. The first binary filters books, rebuilds a grid,
changes selection and scrolls through the bundled page. The second uses those
execution counts to optimize the Rust code. Training uses a fresh page process
and no browsing history, live network or benchmark assets. It needs Python 3
with the GTK bindings listed above. Set `LLVM_PROFDATA` to use an existing
matching tool. The output archives have `smalt-pgo` in their names.
The normal build remains the default. Results depend on the processor and
the profile collected during each build. Check the entire workload mix before
distributing a trained binary. The Ryzen 5 5600G trials improved reader and
long-document times, but Angular ran slower in one of the builds.

## Graphics and isolation

- The Rust painter rasterizes page tiles. GTK uses desktop OpenGL for compositing when available, with a Cairo fallback. SMALT_GRAPHICS_INFO=1 prints the compositor. SMALT_SOFTWARE=1 requests Cairo for the window only.
- WebGL runs in a separate process using EGL and desktop OpenGL. It tries the available hardware devices before a software renderer. Use the distribution's NVIDIA or Mesa drivers for your hardware. The GPU worker needs access to its device nodes. Pixels come back through the ordinary page tiles on Linux. The macOS IOSurface path stays on the Mac.
- Bubblewrap and permission to create unprivileged user namespaces are required. The broker starts workers in isolated filesystems and PID namespaces. Only the network worker shares the host network. Its address restrictions rely on the Rust resolver. This preview does not provide the same OS network policy as the macOS sandbox. If worker setup fails, check the distribution's bubblewrap configuration.
- The Mac PDF helper, Keychain, native video services and some downloads are unavailable. Use a separate profile for testing. The port has been exercised on an isolated X display. Native Wayland, screen scaling across monitors, other Linux distributions and real AMD graphics hardware need further testing.

## Checks

```sh
cargo test --locked --manifest-path desktop/browse-macos/engine/Cargo.toml
export SMALT_ENGINE="$PWD/desktop/browse-macos/engine/target/release/browse-engine"
cd desktop/browse-ubuntu
cc -Wall -O2 -fPIC -shared -o tiles_gl.so tiles_gl.c -lGL
SMALT_UI_TESTS=1 xvfb-run -a python3 test_smalt.py -v
SMALT_UI_TESTS=1 SMALT_SOFTWARE=1 xvfb-run -a python3 test_smalt.py -v
xvfb-run -a ./smalt --private --screenshot /tmp/smalt.png https://example.org/
```

The UI checks use xvfb and xauth, and the live case uses HTTPS. Xvfb can select Mesa software rendering even when the WebGL worker uses a physical GPU. For repeatable headless page benchmarks, follow [the Speedometer instructions](../../tools/browser-benchmark/speedometer/README.md). Compare builds made with the same profile, Rust version and hardware. Measure the window separately.

## Location for this page

Right-click the address bar on an HTTPS page and choose **Location for This
Page…**. Enter latitude, longitude and an optional radius in metres. The
default radius is 10 km. The site receives the exact point entered. The
grant expires on reload. **Stop Sharing** withdraws access immediately.

**Use System Location** asks GeoClue for a city estimate. The system may
use network services. Smalt rounds to a tenth of a degree, shows at least
a 25 km radius and waits for **Share**. Manual entry works without GeoClue.
