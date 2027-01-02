#!/bin/sh
# Builds Smalt for the Linux this runs on: a folder that can be started as it
# is, packed, and a package for Debian and Ubuntu where dpkg is there.
#
#   desktop/browse-linux/build.sh [OUT_DIR]
#
# PROFILE=quick builds it in a fraction of the time, to try things out.
# PROFILE=pgo builds the engine twice, the second time with what the first one
# counted while it worked on a page. It needs: rustup component add llvm-tools
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
desktop=$(dirname "$here")
root=$(dirname "$desktop")
engine="$desktop/browse-macos/engine"
out=${1:-"$here/out"}
profile=${PROFILE:-release}
case "$profile" in
    quick | release) built=$profile ;;
    pgo) built=release ;;
    *)
        echo "PROFILE is quick, release or pgo" >&2
        exit 2
        ;;
esac
if [ "$(uname -s)" != Linux ]; then
    echo "This builds for Linux only, on Linux." >&2
    exit 2
fi
ours=${CARGO_TARGET_DIR:-"$desktop/target"}
theirs=${CARGO_TARGET_DIR:-"$engine/target"}
mkdir -p "$out"
SMALT_VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' "$root/Cargo.toml")
export SMALT_VERSION

(cd "$desktop" && cargo build --locked --profile "$built" -p smalt --target-dir "$ours")
if [ "$profile" = pgo ]; then
    host=$(rustc -vV | sed -n 's/^host: //p')
    merges=${LLVM_PROFDATA:-"$(rustc --print sysroot)/lib/rustlib/$host/bin/llvm-profdata"}
    if [ ! -x "$merges" ]; then
        echo "The tool that reads the counts is missing: rustup component add llvm-tools" >&2
        exit 1
    fi
    counts=$(mktemp -d "$out/.counts.XXXXXX")
    trap 'rm -rf "$counts"' EXIT
    (cd "$engine" && RUSTFLAGS="${RUSTFLAGS:-} -Cprofile-generate=$counts" \
        cargo build --locked --release --target "$host" --target-dir "$theirs/counts")
    (cd "$desktop" && cargo run --locked --profile quick -p smalt-host --example train \
        --target-dir "$ours" -- "$theirs/counts/$host/release/browse-engine" "$counts")
    # That tool has the LLVM of Rust's own folder.
    LD_LIBRARY_PATH="$(rustc --print sysroot)/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
        "$merges" merge -o "$counts/all.profdata" "$counts"/page-*.profraw
    (cd "$engine" && RUSTFLAGS="${RUSTFLAGS:-} -Cprofile-use=$counts/all.profdata" \
        cargo build --locked --release --target "$host" --target-dir "$theirs/trained")
    binary="$theirs/trained/$host/release/browse-engine"
else
    (cd "$engine" && cargo build --locked --profile "$profile" --target-dir "$theirs")
    binary="$theirs/$profile/browse-engine"
fi

stage=$(mktemp -d "$out/.smalt.XXXXXX")
trap 'rm -rf "$stage" "${counts:-$stage}"' EXIT
name=com.bandarlabs.smalt
app="$stage/usr/lib/smalt"
icons=icons/hicolor/scalable/apps
install -d "$app/$icons"
install -m755 "$ours/$built/smalt" "$binary" "$app/"
install -m644 "$root/LICENSE" "$root/apps/browser/data/adaway.txt" "$app/"
install -m644 "$here/$name.svg" "$app/$icons/"
arch=$(uname -m)
tar -C "$stage/usr/lib" -czf "$out/smalt-$profile-$arch.tar.gz" smalt
echo "$out/smalt-$profile-$arch.tar.gz"

if ! command -v dpkg-deb >/dev/null; then
    exit 0
fi
install -d "$stage/DEBIAN" "$stage/usr/bin" "$stage/usr/share/applications" "$stage/usr/share"
mv "$app/icons" "$stage/usr/share/icons"
install -m644 "$here/$name.desktop" "$stage/usr/share/applications/"
ln -s ../lib/smalt/smalt "$stage/usr/bin/smalt"
# Where AppArmor lets only programs that it knows make namespaces for users, as
# in Ubuntu since 24.04, no page could be locked in without this.
install -d "$stage/etc/apparmor.d"
install -m644 "$here/apparmor" "$stage/etc/apparmor.d/smalt"
echo /etc/apparmor.d/smalt >"$stage/DEBIAN/conffiles"
cat >"$stage/DEBIAN/postinst" <<'POSTINST'
#!/bin/sh
set -e
if [ "$1" = configure ] && aa-enabled --quiet 2>/dev/null; then
    apparmor_parser -r -T -W /etc/apparmor.d/smalt || true
fi
POSTINST
chmod 755 "$stage/DEBIAN/postinst"
arch=$(dpkg --print-architecture)
cat >"$stage/DEBIAN/control" <<CONTROL
Package: smalt
Version: $SMALT_VERSION~preview2
Section: web
Priority: optional
Architecture: $arch
Maintainer: Smalt contributors <noreply@localhost>
Depends: bubblewrap, libgtk-4-1 (>= 4.14), libadwaita-1-0 (>= 1.5), libegl1, libgl1, libgcc-s1, libc6 (>= 2.39)
Recommends: fonts-noto-color-emoji, geoclue-2.0
Description: Smalt web browser (preview)
 A web browser with a page engine of its own.
CONTROL
chmod 755 "$stage"
dpkg-deb --root-owner-group -Zgzip --build "$stage" "$out/smalt-$profile-$arch.deb" >/dev/null
echo "$out/smalt-$profile-$arch.deb"
