#!/bin/sh
# Build the same Rust page, broker, networking and WebGL processes as the Mac.
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
root=$(CDPATH='' cd -- "$here/../.." && pwd)
engine="$root/desktop/browse-macos/engine"
out=${OUT:-"$root/target/ubuntu"}
profile=${PROFILE:-release}
case "$profile" in
    quick|release|pgo) ;;
    *) echo 'PROFILE must be quick, release or pgo' >&2; exit 2 ;;
esac
case $(uname -s) in
    Linux) ;;
    *) echo 'Run this build on Linux.' >&2; exit 2 ;;
esac
export CARGO_TARGET_DIR=${CARGO_TARGET_DIR:-"$engine/target"}
if [ "$profile" = pgo ]; then
    /usr/bin/python3 "$here/train.py" "$engine/Cargo.toml" "$CARGO_TARGET_DIR/pgo"
    binary="$CARGO_TARGET_DIR/pgo/browse-engine"
else
    cargo build --locked --profile "$profile" --manifest-path "$engine/Cargo.toml"
    binary="$CARGO_TARGET_DIR/$profile/browse-engine"
fi
mkdir -p "$out"
stage=$(mktemp -d "$out/.smalt.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/usr/lib/smalt"
install -d "$app"
install -m755 "$here/smalt" "$binary" "$app/"
install -m644 "$here/browser.py" "$here/tiles.py" "$here/wire.py" "$here/smalt.svg" "$root/LICENSE" "$root/apps/browser/data/adaway.txt" "$app/"
"${CC:-cc}" -O2 -Wall -Wextra -fPIC -shared -o "$app/tiles_gl.so" "$here/tiles_gl.c" -lGL
# Keep a standalone archive for trying the browser without installing it.
arch=$(dpkg --print-architecture)
name=smalt-$profile-$arch
tar -C "$stage/usr/lib" -czf "$out/$name.tar.gz" smalt
install -Dm644 "$here/smalt.desktop" "$stage/usr/share/applications/smalt.desktop"
install -Dm644 "$here/smalt.svg" "$stage/usr/share/icons/hicolor/scalable/apps/smalt.svg"
install -d "$stage/DEBIAN" "$stage/usr/bin"
ln -s ../lib/smalt/smalt "$stage/usr/bin/smalt"
version=$(awk -F '"' '/^\[workspace.package\]/{pkg=1} pkg && /^version = /{print $2;exit}' "$root/Cargo.toml")
cat > "$stage/DEBIAN/control" <<CONTROL
Package: smalt
Version: $version~preview1
Section: web
Priority: optional
Architecture: $arch
Maintainer: Smalt contributors <noreply@localhost>
Depends: bubblewrap, python3 (>= 3.10), python3-gi, python3-gi-cairo, gir1.2-gtk-3.0, libegl1, libgl1, libgcc-s1, libc6 (>= 2.35)
Recommends: fonts-noto-color-emoji, gir1.2-geoclue-2.0, geoclue-2.0
Description: Smalt browser for Ubuntu (preview)
 Native GTK desktop shell for the shared Rust browser engine.
CONTROL
chmod 755 "$stage"
dpkg-deb --root-owner-group -Zgzip --build "$stage" "$out/$name.deb"
printf '%s\n' "$out/$name.tar.gz"
