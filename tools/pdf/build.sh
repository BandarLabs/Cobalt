#!/bin/sh
# Build the pinned AGPL PDF helper beside the runtime or simulator.
set -eu
mode=${1:-native}
out=${2:-target/debug/cobalt-pdf}
dir=${PDF_BUILD_DIR:-target/pdf}
mkdir -p "$dir" "$(dirname "$out")"
version=1.28.7
archive="mupdf-$version-source.tar.gz"
sha=4052527c5064dc15033f8c2d842665afd409be520c9f52945ef703e5dec9d3ea
src="$dir/mupdf-$version-source"
if [ ! -f "$dir/$archive" ]; then
    curl -fLsS --retry 3 "https://github.com/ArtifexSoftware/mupdf-downloads/releases/download/$version/$archive" -o "$dir/$archive.part"
    mv "$dir/$archive.part" "$dir/$archive"
fi
if ! echo "$sha  $dir/$archive" | shasum -a 256 -c -; then
    rm -f "$dir/$archive"
    exit 1
fi
if [ ! -f "$src/.extracted-$sha" ]; then
    tar -xzf "$dir/$archive" -C "$dir"
    touch "$src/.extracted-$sha"
fi
case "$mode" in
    native) cc=cc; set -- ;;
    arm) prefix=${CROSS_COMPILE:-armv7-unknown-linux-musleabihf-}; cc=${prefix}gcc
         if command -v "$cc" >/dev/null; then
             set -- OS=Linux CC="$cc" CXX="${prefix}g++" AR="${prefix}ar" RANLIB="${prefix}ranlib"
         else
             cc=${CC_armv7_unknown_linux_musleabihf:?Set an ARM musl C compiler}
             set -- OS=Linux CC="$cc" CXX="$cc" AR="${AR_armv7_unknown_linux_musleabihf:-ar}" RANLIB=ranlib
         fi ;;
    *) exit 2 ;;
esac
make -C "$src" -j"${JOBS:-4}" libs OUT=build/"$mode" build=release mujs=no html=no xps=no svg=no extract=no tofu=yes tofu_cjk_ext=yes brotli=no USE_SYSTEM_LIBS=no HAVE_LIBCRYPTO=no HAVE_OBJCOPY=no HAVE_GLUT=no HAVE_X11=no HAVE_CURL=no XCFLAGS="-ffunction-sections -fdata-sections -DFZ_ENABLE_HYPHEN=0" "$@"
set --
if [ "$mode" = arm ]; then set -- -static -s -Wl,--gc-sections; fi
"$cc" -O2 "$@" -I"$src/include" "$(dirname "$0")/page.c" -L"$src/build/$mode" -lmupdf -lmupdf-third -lm -o "$out"


# Collect notices from the exact source tree linked above.
{
    cat "$(dirname "$0")/FTL.txt"
    for notice in thirdparty/jbig2dec/LICENSE thirdparty/lcms2/LICENSE \
        thirdparty/libjpeg/README thirdparty/openjpeg/LICENSE thirdparty/zlib/LICENSE \
        resources/fonts/droid/NOTICE resources/fonts/urw/OFL.txt; do
        printf '\n\n%s\n\n' "$notice"
        cat "$src/$notice"
    done
} >"$out.notices"
