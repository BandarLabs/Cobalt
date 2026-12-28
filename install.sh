#!/bin/sh
# Installs the prebuilt kobo host CLI and its verified Cobalt device package.
set -eu

REPOSITORY=${KOBO_INSTALLER_REPOSITORY:-BandarLabs/Cobalt}
CHANNEL=stable
HOST_UPDATE=false
VERSION=
VERSION_EXPLICIT=false
INSTALL_DIR=${KOBO_INSTALL_DIR:-"$HOME/.local/bin"}
NO_SETUP=false
APP_TO_OPEN=
NO_PATH=false
YES=false
NONINTERACTIVE=false
FORCE_CONFLICT=false
BASE_URL=${KOBO_INSTALLER_BASE_URL:-}
RELEASES_ROOT=https://github.com/$REPOSITORY/releases
BETA_BRANCH_MANIFEST=https://raw.githubusercontent.com/$REPOSITORY/beta/Cargo.toml
# Where releases are looked for can be moved only by the installer's own
# tests, which point it at a folder of fixture releases.
if [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ]; then
    RELEASES_ROOT=${KOBO_INSTALLER_RELEASES_ROOT:-$RELEASES_ROOT}
    BETA_BRANCH_MANIFEST=${KOBO_INSTALLER_BETA_MANIFEST:-$BETA_BRANCH_MANIFEST}
fi
PLATFORM=
LOCK=
LOCK_HELD=false
STAGE=
HOST_NEW=
CURRENT_NEW=
COMMAND_NEW=
APP_COPY_NEW=

fail() {
    printf 'kobo installer: %s\n' "$*" >&2
    exit 1
}

say() {
    printf '%s\n' "$*"
}

cleanup() {
    if [ -n "$STAGE" ] && [ -d "$STAGE" ]; then
        rm -rf "$STAGE"
    fi
    if [ "$LOCK_HELD" = true ] && [ -n "$LOCK" ] && [ -d "$LOCK" ]; then
        rm -rf "$LOCK"
    fi
    [ -z "$HOST_NEW" ] || rm -rf "$HOST_NEW"
    [ -z "$CURRENT_NEW" ] || rm -f "$CURRENT_NEW"
    [ -z "$COMMAND_NEW" ] || rm -f "$COMMAND_NEW"
    [ -z "$APP_COPY_NEW" ] || rm -rf "$APP_COPY_NEW"
}
trap cleanup EXIT HUP INT TERM

usage() {
    cat <<'EOF'
usage: install.sh [--version X.Y.Z] [--yes]
                  [--non-interactive] [--no-setup] [--no-path]
                  [--install-dir PATH] [--force-conflict]

This installs stable Cobalt. Beta is selected later in Cobalt Settings.
EOF
}

while [ "$#" -gt 0 ]; do
    case "$1" in
        --beta)
            fail "the host bootstrap installs stable only; enable Beta updates in Cobalt Settings after installation"
            ;;
        --host-update)
            HOST_UPDATE=true
            NO_SETUP=true
            NO_PATH=true
            YES=true
            NONINTERACTIVE=true
            ;;
        --channel)
            [ "$#" -ge 2 ] || fail "--channel needs stable or beta"
            CHANNEL=$2
            shift
            ;;
        --version)
            [ "$#" -ge 2 ] || fail "--version needs X.Y.Z"
            VERSION=$2
            VERSION_EXPLICIT=true
            shift
            ;;
        --install-dir)
            [ "$#" -ge 2 ] || fail "--install-dir needs a path"
            INSTALL_DIR=$2
            shift
            ;;
        --yes) YES=true ;;
        --non-interactive) NONINTERACTIVE=true ;;
        --no-setup) NO_SETUP=true ;;
        --no-path) NO_PATH=true ;;
        --force-conflict) FORCE_CONFLICT=true ;;
        --help|-h)
            usage
            exit 0
            ;;
        --platform)
            [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ] ||
                fail "--platform is reserved for installer tests"
            [ "$#" -ge 2 ] || fail "--platform needs a value"
            PLATFORM=$2
            shift
            ;;
        *) fail "unknown option $1" ;;
    esac
    shift
done

if [ "$HOST_UPDATE" != true ] && [ "$CHANNEL" != stable ]; then
    fail "channel selection is available only through 'kobo update'"
fi
case "$CHANNEL" in
    stable|beta) ;;
    *) fail "update channel must be stable or beta" ;;
esac

case "$VERSION" in
    '') ;;
    *[!0-9.]*|.*|*..*|*.) fail "version must be X.Y.Z" ;;
esac
if [ -n "$VERSION" ] && [ "$(printf '%s' "$VERSION" | awk -F. '{print NF}')" -ne 3 ]; then
    fail "version must be X.Y.Z"
fi
if [ "$NONINTERACTIVE" = true ] && [ "$YES" != true ]; then
    fail "--non-interactive requires --yes"
fi

uname_s=${KOBO_TEST_UNAME_S:-$(uname -s)}
uname_m=${KOBO_TEST_UNAME_M:-$(uname -m)}
WSL=false
case "$uname_s" in
    Darwin)
        rosetta=${KOBO_TEST_ROSETTA:-0}
        if [ "$rosetta" = 0 ] && command -v sysctl >/dev/null 2>&1; then
            rosetta=$(sysctl -in sysctl.proc_translated 2>/dev/null || printf 0)
        fi
        if [ "$rosetta" = 1 ]; then
            uname_m=arm64
            say "Rosetta detected; selecting the native Apple Silicon package."
        fi
        case "$uname_m" in
            x86_64) detected=macos-x86_64 ;;
            arm64|aarch64) detected=macos-arm64 ;;
            *) fail "unsupported macOS architecture: $uname_m" ;;
        esac
        ;;
    Linux)
        if [ "${KOBO_TEST_WSL:-0}" = 1 ] ||
            [ -n "${WSL_INTEROP:-}" ] ||
            { [ -r /proc/sys/kernel/osrelease ] &&
              grep -qi microsoft /proc/sys/kernel/osrelease; }; then
            WSL=true
        fi
        case "$uname_m" in
            x86_64|amd64) detected=linux-x86_64 ;;
            aarch64|arm64) detected=linux-arm64 ;;
            *) fail "unsupported Linux architecture: $uname_m" ;;
        esac
        ;;
    *) fail "unsupported operating system: $uname_s" ;;
esac
[ -n "$PLATFORM" ] || PLATFORM=$detected
case "$PLATFORM" in
    macos-x86_64|macos-arm64|linux-x86_64|linux-arm64) ;;
    *) fail "unsupported platform selection: $PLATFORM" ;;
esac

DATA_HOME=${XDG_DATA_HOME:-"$HOME/.local/share"}
CACHE_HOME=${XDG_CACHE_HOME:-"$HOME/.cache"}
ROOT=$DATA_HOME/kobo
STATE=$ROOT/install-state
if [ "$HOST_UPDATE" = true ]; then
    [ -f "$STATE" ] || fail "kobo update requires an installation managed by this installer"
    managed_binary=$(sed -n 's/^binary //p' "$STATE")
    [ -n "$managed_binary" ] || fail "managed installation state has no binary path"
    INSTALL_DIR=$(dirname "$managed_binary")
fi
case "$INSTALL_DIR:$DATA_HOME:$CACHE_HOME" in
    *'
'*) fail "installation paths must not contain newlines" ;;
esac
for directory in "$INSTALL_DIR" "$DATA_HOME" "$CACHE_HOME"; do
    case "$directory" in
        /*) ;;
        *) fail "installation paths must be absolute: $directory" ;;
    esac
done
mkdir -p "$ROOT" "$CACHE_HOME/kobo" "$INSTALL_DIR"
chmod 700 "$ROOT" "$CACHE_HOME/kobo" 2>/dev/null || true

LOCK=$ROOT/install.lock
if ! mkdir "$LOCK" 2>/dev/null; then
    lock_pid=$(cat "$LOCK/pid" 2>/dev/null || true)
    fail "installation lock already exists${lock_pid:+ (recorded pid $lock_pid)}. \
Do not remove $LOCK while an installer may be running; if no installer is active, \
remove that exact directory manually and rerun"
fi
LOCK_HELD=true
printf '%s\n' "$$" > "$LOCK/pid"
rm -rf "$CACHE_HOME/kobo"/install.* "$ROOT/releases"/.new-* "$ROOT/hosts"/.new-*
rm -f "$ROOT"/.current.new.* "$INSTALL_DIR"/.kobo.new.*

STAGE=$CACHE_HOME/kobo/install.$$
rm -rf "$STAGE"
(umask 077 && mkdir "$STAGE") || fail "cannot create staging directory"

download() {
    url=$1
    output=$2
    case "$url" in
        https://*) ;;
        file://*)
            [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ] ||
                fail "release downloads must use HTTPS"
            ;;
        *) fail "release downloads must use HTTPS" ;;
    esac
    if command -v curl >/dev/null 2>&1; then
        curl -fsSL --retry 3 --retry-delay 1 --connect-timeout 10 --max-time 300 \
            -o "$output" -- "$url"
    elif command -v wget >/dev/null 2>&1; then
        wget -q --https-only --timeout=20 --tries=3 -O "$output" -- "$url"
    else
        fail "curl or wget is required"
    fi
}

# The newest beta that is actually published, by version number.
#
# The beta branch names its next version the moment a release is merged,
# and the release itself is published about forty minutes later, so asking
# for the branch's version in between found no manifest and the update
# failed. Every beta named in the releases feed is a candidate, with the
# branch's version among them for a feed that has not caught up, and the
# newest whose manifest can be fetched wins. Nothing here is trusted beyond
# picking a version: the manifest it names is verified as always.
newest_published_beta() {
    feed=$STAGE/releases.atom
    branch=$STAGE/beta-Cargo.toml
    : > "$STAGE/beta-candidates"
    if download "$RELEASES_ROOT.atom" "$feed" 2>/dev/null; then
        sed -n 's#.*releases/tag/beta-v\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)".*#\1#p' "$feed" \
            >> "$STAGE/beta-candidates"
    fi
    if download "$BETA_BRANCH_MANIFEST" "$branch" 2>/dev/null; then
        sed -n 's/^version = "\([0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*\)"$/\1/p' "$branch" \
            >> "$STAGE/beta-candidates"
    fi
    for candidate in $(sort -u "$STAGE/beta-candidates" | sort -t. -k1,1nr -k2,2nr -k3,3nr); do
        if download "$RELEASES_ROOT/download/beta-v$candidate/cobalt-host-manifest.txt" \
            "$STAGE/beta-probe" 2>/dev/null; then
            printf '%s\n' "$candidate"
            return 0
        fi
    done
    return 1
}

# Whether the copy of the app this installer put in Applications differs from
# the app the current release installed. Only a copy it recorded making is
# compared, and a copy the owner has since removed is not brought back.
applications_copy_is_behind() {
    recorded=$(cat "$ROOT/app-copy" 2>/dev/null) || return 1
    [ -n "$recorded" ] && [ -d "$recorded" ] || return 1
    installed_app=$ROOT/hosts/$current_host/Cobalt.app/Contents/Info.plist
    [ -f "$installed_app" ] || return 1
    ! cmp -s "$recorded/Contents/Info.plist" "$installed_app"
}

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    elif command -v openssl >/dev/null 2>&1; then
        openssl dgst -sha256 "$1" | awk '{print $NF}'
    else
        fail "sha256sum, shasum, or openssl is required"
    fi
}

file_size() {
    wc -c < "$1" | tr -d ' '
}

fail_point() {
    if [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ] &&
        [ "${KOBO_TEST_FAIL_AT:-}" = "$1" ]; then
        fail "injected failure after $1"
    fi
}

if [ -z "$BASE_URL" ]; then
    if [ "$HOST_UPDATE" = true ] && [ "$CHANNEL" = beta ] && [ -z "$VERSION" ]; then
        VERSION=$(newest_published_beta) ||
            fail "no published beta release could be reached; check the connection and try again"
    fi
    if [ -n "$VERSION" ]; then
        if [ "$CHANNEL" = beta ]; then tag=beta-v$VERSION; else tag=v$VERSION; fi
        BASE_URL=$RELEASES_ROOT/download/$tag
    else
        BASE_URL=$RELEASES_ROOT/latest/download
    fi
fi

MANIFEST=$STAGE/cobalt-host-manifest.txt
SSH_SIGNATURE=$STAGE/cobalt-host-manifest.txt.sshsig
RAW_SIGNATURE=$STAGE/cobalt-host-manifest.txt.sig
download "$BASE_URL/cobalt-host-manifest.txt" "$MANIFEST" ||
    fail "cannot download the release manifest"
download "$BASE_URL/cobalt-host-manifest.txt.sshsig" "$SSH_SIGNATURE" ||
    fail "cannot download the release signature"

command -v ssh-keygen >/dev/null 2>&1 ||
    fail "OpenSSH ssh-keygen with -Y signature verification is required"
ALLOWED_SIGNER="cobalt-release ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIL7XUR3p+tvPgftO/kRbigc8gagzP2RBDG3tWIu/1KXe"
printf '%s\n' "$ALLOWED_SIGNER" > "$STAGE/allowed_signers"
if ! ssh-keygen -Y verify -q \
    -f "$STAGE/allowed_signers" \
    -I cobalt-release \
    -n cobalt-host-release \
    -s "$SSH_SIGNATURE" < "$MANIFEST" >/dev/null 2>&1; then
    fail "release manifest signature verification failed"
fi

[ "$(sed -n '1p' "$MANIFEST")" = "cobalt-host-release 1" ] ||
    fail "unsupported release manifest format"
manifest_field() {
    field=$1
    count=$(awk -v field="$field" '$1 == field && NF == 2 {count++} END {print count + 0}' \
        "$MANIFEST")
    [ "$count" -eq 1 ] ||
        fail "signed manifest must contain exactly one $field field"
    awk -v field="$field" '$1 == field && NF == 2 {print $2}' "$MANIFEST"
}
manifest_version=$(manifest_field version)
manifest_channels=$(manifest_field channels)
manifest_source=$(manifest_field source)
case ",$manifest_channels," in
    *,"$CHANNEL",*) ;;
    *) fail "signed manifest does not allow $CHANNEL installation" ;;
esac
if [ -n "$VERSION" ] && [ "$manifest_version" != "$VERSION" ]; then
    fail "requested version $VERSION, but the signed manifest is $manifest_version"
fi
VERSION=$manifest_version
printf '%s\n' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+$' ||
    fail "signed manifest has an invalid version"
printf '%s\n' "$manifest_source" | grep -Eq '^[0-9a-f]{40}$' ||
    fail "signed manifest has an invalid source commit"
current_host=
if [ "$HOST_UPDATE" = true ] && [ -f "$ROOT/current" ]; then
    current_host=$(cat "$ROOT/current")
    case "$current_host" in
        ''|*[!A-Za-z0-9._-]*) fail "managed host selector is invalid" ;;
    esac
    installed_version=$(cat "$ROOT/hosts/$current_host/VERSION" 2>/dev/null || true)
    installed_host_channel=$(cat "$ROOT/hosts/$current_host/CHANNEL" 2>/dev/null || true)
else
    installed_version=$(sed -n 's/^version //p' "$ROOT/install-state" 2>/dev/null || true)
    installed_host_channel=$(sed -n 's/^host-channel //p' "$ROOT/install-state" 2>/dev/null || true)
fi
[ -n "$installed_host_channel" ] || installed_host_channel=stable

# The Mac app, Cobalt.app, which `kobo ui` opens when it sits beside the kobo
# command. A release that has one names it on a host line of its own, under
# the platform with -app after it. It is not inside the host package because
# every installed updater checks that package against a fixed list of files
# and would refuse a release whose package had grown. An updater from before
# the app existed reads past this line; one from a release without it finds
# nothing here and installs the command alone.
APP_ASSET=
APP_BYTES=
APP_SHA=
case "$PLATFORM" in
    macos-*)
        app_line=$(awk -v platform="$PLATFORM-app" \
            '$1 == "host" && $2 == platform && NF == 5 {print $3 " " $4 " " $5}' \
            "$MANIFEST")
        if [ -n "$app_line" ]; then
            [ "$(printf '%s\n' "$app_line" | wc -l | tr -d ' ')" -eq 1 ] ||
                fail "signed manifest names more than one $PLATFORM Mac app"
            IFS=' ' read -r APP_ASSET APP_BYTES APP_SHA <<EOF
$app_line
EOF
            case "$APP_ASSET" in
                ''|*[!A-Za-z0-9._:-]*) fail "signed manifest contains an unsafe asset name" ;;
            esac
        fi
        ;;
esac

if [ "$HOST_UPDATE" = true ] &&
    [ "$installed_version" = "$VERSION" ] &&
    [ "$installed_host_channel" = "$CHANNEL" ]; then
    # The first update to a release that has the app is made by an updater
    # that has never heard of it, and leaves the command current with no app
    # beside it. This is the updater that release brought, so it finishes
    # the job the next time it is asked, where it would otherwise say there
    # is nothing to do until the release after.
    if [ -n "$APP_ASSET" ] && [ -n "$current_host" ] &&
        [ ! -d "$ROOT/hosts/$current_host/Cobalt.app" ]; then
        say "kobo $VERSION is current. Adding the Mac app, which this installation does not have yet."
    elif [ -n "$APP_ASSET" ] && [ -n "$current_host" ] && applications_copy_is_behind; then
        # An updater from before the copy in Applications existed installs
        # the release and its app but leaves that copy as it was. This one
        # puts it right, where it would otherwise say nothing needed doing.
        say "kobo $VERSION is current. Updating Cobalt.app in Applications, which was left at an earlier version."
    else
        say "kobo $VERSION is already current on the $CHANNEL channel."
        exit 0
    fi
fi
if [ -n "$installed_version" ] &&
    [ "$VERSION_EXPLICIT" != true ] &&
    { [ "$HOST_UPDATE" != true ] || [ "$installed_host_channel" = "$CHANNEL" ]; }; then
    if ! awk -v old="$installed_version" -v new="$VERSION" 'BEGIN {
        split(old, a, "."); split(new, b, ".");
        for (i = 1; i <= 3; i++) {
            if ((b[i] + 0) > (a[i] + 0)) exit 0;
            if ((b[i] + 0) < (a[i] + 0)) exit 1;
        }
        exit 0;
    }'; then
        fail "refusing automatic downgrade from $installed_version to $VERSION; use --version $VERSION explicitly"
    fi
fi

host_line=$(awk -v platform="$PLATFORM" \
    '$1 == "host" && $2 == platform && NF == 5 {print $3 " " $4 " " $5}' \
    "$MANIFEST")
device_line=$(awk '$1 == "device" && NF == 4 {print $2 " " $3 " " $4}' "$MANIFEST")
bootstrap_line=$(awk \
    '$1 == "bootstrap" && $2 == "install.sh" && NF == 4 {print $2 " " $3 " " $4}' \
    "$MANIFEST")
[ "$(printf '%s\n' "$host_line" | wc -l | tr -d ' ')" -eq 1 ] && [ -n "$host_line" ] ||
    fail "signed manifest does not contain exactly one $PLATFORM host package"
[ "$(printf '%s\n' "$device_line" | wc -l | tr -d ' ')" -eq 1 ] && [ -n "$device_line" ] ||
    fail "signed manifest does not contain exactly one device package"
[ "$(printf '%s\n' "$bootstrap_line" | wc -l | tr -d ' ')" -eq 1 ] &&
    [ -n "$bootstrap_line" ] ||
    fail "signed manifest does not contain exactly one install.sh bootstrap"
IFS=' ' read -r HOST_ASSET HOST_BYTES HOST_SHA <<EOF
$host_line
EOF
IFS=' ' read -r DEVICE_ASSET DEVICE_BYTES DEVICE_SHA <<EOF
$device_line
EOF
IFS=' ' read -r BOOTSTRAP_ASSET BOOTSTRAP_BYTES BOOTSTRAP_SHA <<EOF
$bootstrap_line
EOF
[ "$BOOTSTRAP_ASSET" = install.sh ] || fail "signed bootstrap asset has an invalid name"
case "$HOST_ASSET:$DEVICE_ASSET" in
    *[!A-Za-z0-9._:-]*) fail "signed manifest contains an unsafe asset name" ;;
esac

BOOTSTRAP_SOURCE=
if [ "$HOST_UPDATE" != true ]; then
    BOOTSTRAP_SOURCE=$STAGE/verified-install.sh
    case "$0" in
        sh|-sh|bash|-bash|dash|-dash|*/sh|*/bash|*/dash)
            download "$BASE_URL/install.sh" "$BOOTSTRAP_SOURCE" ||
                fail "cannot download the stable updater"
            ;;
        *)
            [ -f "$0" ] || fail "cannot inspect bootstrap path $0"
            cp "$0" "$BOOTSTRAP_SOURCE"
            ;;
    esac
fi
if [ -n "$BOOTSTRAP_SOURCE" ]; then
    [ "$(file_size "$BOOTSTRAP_SOURCE")" = "$BOOTSTRAP_BYTES" ] ||
        fail "install.sh does not match the signed bootstrap length"
    [ "$(sha256_file "$BOOTSTRAP_SOURCE")" = "$BOOTSTRAP_SHA" ] ||
        fail "install.sh does not match the signed bootstrap checksum"
fi

HOST_ARCHIVE=$STAGE/$HOST_ASSET
DEVICE_ARCHIVE=$STAGE/$DEVICE_ASSET
CACHE_SETUP=true
if [ "$HOST_UPDATE" = true ]; then
    CACHE_SETUP=false
fi
download "$BASE_URL/$HOST_ASSET" "$HOST_ARCHIVE" ||
    fail "cannot download $HOST_ASSET"
if [ "$CACHE_SETUP" = true ]; then
    download "$BASE_URL/$DEVICE_ASSET" "$DEVICE_ARCHIVE" ||
        fail "cannot download $DEVICE_ASSET"
    download "$BASE_URL/cobalt-host-manifest.txt.sig" "$RAW_SIGNATURE" ||
        fail "cannot download the raw release-manifest signature"
fi

verify_asset() {
    path=$1
    expected_bytes=$2
    expected_sha=$3
    actual_bytes=$(file_size "$path")
    [ "$actual_bytes" = "$expected_bytes" ] ||
        fail "$(basename "$path") is truncated: expected $expected_bytes bytes, found $actual_bytes"
    actual_sha=$(sha256_file "$path")
    [ "$actual_sha" = "$expected_sha" ] ||
        fail "$(basename "$path") checksum failed"
}
verify_asset "$HOST_ARCHIVE" "$HOST_BYTES" "$HOST_SHA"
if [ "$CACHE_SETUP" = true ]; then
    verify_asset "$DEVICE_ARCHIVE" "$DEVICE_BYTES" "$DEVICE_SHA"
fi

PACKAGE=$STAGE/host
mkdir "$PACKAGE"
tar -tzf "$HOST_ARCHIVE" > "$STAGE/host-files" ||
    fail "$HOST_ASSET is not a readable host package"
LC_ALL=C sort "$STAGE/host-files" > "$STAGE/host-files.sorted"
cat > "$STAGE/host-files.expected" <<'EOF'
./
./LICENSE
./SOURCE.txt
./THIRD-PARTY.md
./flashcards-import
./kobo
./kobo-sidekickd
./licenses/
./licenses/LICENSE-Rust-dependencies.txt
./updater.sh
EOF
if ! cmp "$STAGE/host-files.expected" "$STAGE/host-files.sorted" >/dev/null 2>&1; then
    fail "$HOST_ASSET contains an unexpected path"
fi
tar -xzf "$HOST_ARCHIVE" -C "$PACKAGE" ||
    fail "$HOST_ASSET is not a readable host package"
for required in kobo kobo-sidekickd flashcards-import updater.sh LICENSE THIRD-PARTY.md licenses/LICENSE-Rust-dependencies.txt SOURCE.txt; do
    [ -f "$PACKAGE/$required" ] || fail "$HOST_ASSET is missing $required"
    [ ! -L "$PACKAGE/$required" ] || fail "$HOST_ASSET contains a symbolic link"
done
[ -x "$PACKAGE/kobo" ] || chmod 755 "$PACKAGE/kobo"
[ -x "$PACKAGE/kobo-sidekickd" ] || chmod 755 "$PACKAGE/kobo-sidekickd"
[ -x "$PACKAGE/flashcards-import" ] || chmod 755 "$PACKAGE/flashcards-import"
[ "$(file_size "$PACKAGE/updater.sh")" = "$BOOTSTRAP_BYTES" ] ||
    fail "packaged updater length does not match the signed manifest"
[ "$(sha256_file "$PACKAGE/updater.sh")" = "$BOOTSTRAP_SHA" ] ||
    fail "packaged updater checksum does not match the signed manifest"

if [ -n "$APP_ASSET" ]; then
    APP_ARCHIVE=$STAGE/$APP_ASSET
    download "$BASE_URL/$APP_ASSET" "$APP_ARCHIVE" ||
        fail "cannot download $APP_ASSET"
    verify_asset "$APP_ARCHIVE" "$APP_BYTES" "$APP_SHA"
    tar -tzf "$APP_ARCHIVE" > "$STAGE/app-files" ||
        fail "$APP_ASSET is not a readable Mac app package"
    # The package is Cobalt.app and nothing beside it. What is inside the
    # app is not listed here file by file, as the host package is above,
    # because that list is what keeps the host package from ever growing:
    # an app that gains a file must still be one this updater will take.
    if grep -Ev '^\./(Cobalt\.app(/.*)?)?$' "$STAGE/app-files" >/dev/null ||
        grep -E '(^|/)\.\.(/|$)' "$STAGE/app-files" >/dev/null; then
        fail "$APP_ASSET contains an unexpected path"
    fi
    APP_STAGE=$STAGE/app
    mkdir "$APP_STAGE"
    tar -xzf "$APP_ARCHIVE" -C "$APP_STAGE" ||
        fail "$APP_ASSET is not a readable Mac app package"
    [ -z "$(find "$APP_STAGE" ! -type f ! -type d)" ] ||
        fail "$APP_ASSET contains something that is neither a file nor a folder"
    for required in Contents/Info.plist Contents/MacOS/Cobalt; do
        [ -f "$APP_STAGE/Cobalt.app/$required" ] || fail "$APP_ASSET is missing $required"
    done
    chmod 755 "$APP_STAGE/Cobalt.app/Contents/MacOS/Cobalt"
    # Older releases may have neither helper.
    for helper in cobalt-extract cobalt-mirror; do
        if [ -f "$APP_STAGE/Cobalt.app/Contents/MacOS/$helper" ]; then
            chmod 755 "$APP_STAGE/Cobalt.app/Contents/MacOS/$helper"
        fi
    done
    # The app is signed by nobody, only sealed: the seal says the files are
    # the ones the app was built with, and Apple silicon will not start an
    # app whose seal is broken. The signed manifest has already said these
    # are the bytes the release published. This asks whether they still
    # make an app this Mac will run, here, not when `kobo ui` is first tried.
    skip_seal=false
    if [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ] && [ "${KOBO_TEST_UNSEALED_APP:-0}" = 1 ]; then
        skip_seal=true
    fi
    if [ "$uname_s" = Darwin ] && [ "$skip_seal" != true ]; then
        command -v codesign >/dev/null 2>&1 ||
            fail "codesign is required to check the Mac app"
        codesign --verify --strict "$APP_STAGE/Cobalt.app" >/dev/null 2>&1 ||
            fail "the Mac app in $APP_ASSET does not match its own seal"
    fi
    mv "$APP_STAGE/Cobalt.app" "$PACKAGE/Cobalt.app"
fi

TARGET=$INSTALL_DIR/kobo
STATE=$ROOT/install-state
managed_binary=$(sed -n 's/^binary //p' "$STATE" 2>/dev/null || true)
if [ -e "$TARGET" ] && [ "$managed_binary" != "$TARGET" ] && [ "$FORCE_CONFLICT" != true ]; then
    fail "$TARGET already exists and is not managed by this installer; use --force-conflict to replace it"
fi
existing=$(command -v kobo 2>/dev/null || true)
if [ -n "$existing" ] && [ "$existing" != "$TARGET" ] &&
    [ "$managed_binary" != "$existing" ] && [ "$FORCE_CONFLICT" != true ]; then
    fail "another kobo command is already on PATH at $existing; refusing to shadow it"
fi
COMMAND_DESTINATION=$ROOT/launcher/kobo
if [ "$HOST_UPDATE" = true ]; then
    [ -L "$TARGET" ] && [ "$(readlink "$TARGET")" = "$COMMAND_DESTINATION" ] ||
        fail "managed kobo command link changed; refusing to replace it"
fi

say ""
if [ "$HOST_UPDATE" = true ]; then
    say "Update kobo to $VERSION ($CHANNEL)"
else
    say "Install Cobalt $VERSION ($CHANNEL)"
fi
say "  Platform: $PLATFORM"
say "  Host command: $TARGET"
if [ -n "$APP_ASSET" ]; then
    # Said as what will happen, so only when it will: an install told not to
    # set a reader up, or run with nobody there, opens no window.
    if [ "$NO_SETUP" = false ] && [ "$NONINTERACTIVE" = false ]; then
        say "  Mac app: Cobalt.app, in Applications, opened when this finishes"
    else
        say "  Mac app: Cobalt.app, in Applications"
    fi
fi
if [ "$CACHE_SETUP" = true ]; then
    say "  Stable setup package: $DEVICE_ASSET"
fi
say "  Source commit: $manifest_source"
if [ "$YES" != true ]; then
    [ "$NONINTERACTIVE" != true ] || fail "noninteractive install was not confirmed"
    [ -r /dev/tty ] || fail "no terminal is available for confirmation; use --yes after review"
    printf 'Continue? [y/N] ' > /dev/tty
    IFS= read -r answer < /dev/tty || answer=
    case "$answer" in y|Y|yes|YES|Yes) ;; *) say "Declined; nothing was installed."; exit 0 ;; esac
fi

if [ "$CACHE_SETUP" = true ]; then
    RELEASE=$ROOT/releases/$VERSION-stable
    RELEASE_NEW=$ROOT/releases/.new-$VERSION-stable-$$
    mkdir -p "$ROOT/releases"
    rm -rf "$RELEASE_NEW"
    mkdir "$RELEASE_NEW"
    cp "$MANIFEST" "$RELEASE_NEW/cobalt-host-manifest.txt"
    cp "$RAW_SIGNATURE" "$RELEASE_NEW/cobalt-host-manifest.txt.sig"
    cp "$SSH_SIGNATURE" "$RELEASE_NEW/cobalt-host-manifest.txt.sshsig"
    cp "$DEVICE_ARCHIVE" "$RELEASE_NEW/$DEVICE_ASSET"
    printf '%s\n' stable > "$RELEASE_NEW/channel"
    if [ -d "$RELEASE" ]; then
        for file in cobalt-host-manifest.txt cobalt-host-manifest.txt.sig \
            cobalt-host-manifest.txt.sshsig "$DEVICE_ASSET" channel; do
            cmp "$RELEASE/$file" "$RELEASE_NEW/$file" >/dev/null 2>&1 ||
                fail "installed immutable release $VERSION-stable differs from the signed release"
        done
        rm -rf "$RELEASE_NEW"
    else
        mv "$RELEASE_NEW" "$RELEASE" ||
            fail "cannot activate the verified release package"
    fi
    SETUP_CHANNEL=stable
else
    RELEASE=$(sed -n 's/^release //p' "$STATE")
    SETUP_CHANNEL=$(sed -n 's/^channel //p' "$STATE")
    [ -n "$RELEASE" ] && [ "$SETUP_CHANNEL" = stable ] ||
        fail "managed installation has no stable setup package"
fi

HOST_ID=$VERSION-$CHANNEL-$PLATFORM-$HOST_SHA
# A host with the app beside the command is not the host without it, and a
# host is never changed once it is in place, so it goes under its own name.
[ -z "$APP_ASSET" ] || HOST_ID=$HOST_ID-app-$APP_SHA
HOST_DIR=$ROOT/hosts/$HOST_ID
HOST_NEW=$ROOT/hosts/.new-$HOST_ID-$$
mkdir -p "$ROOT/hosts"
rm -rf "$HOST_NEW"
mkdir "$HOST_NEW"
cp -R "$PACKAGE/." "$HOST_NEW/"
printf '%s\n' "$VERSION" > "$HOST_NEW/VERSION"
printf '%s\n' "$CHANNEL" > "$HOST_NEW/CHANNEL"
printf '%s\n' "$PLATFORM" > "$HOST_NEW/PLATFORM"
printf '%s\n' "$manifest_source" > "$HOST_NEW/SOURCE_COMMIT"
printf '%s\n' "$HOST_SHA" > "$HOST_NEW/HOST_ARCHIVE_SHA256"
host_files="kobo kobo-sidekickd flashcards-import updater.sh VERSION CHANNEL PLATFORM SOURCE_COMMIT HOST_ARCHIVE_SHA256"
if [ -n "$APP_ASSET" ]; then
    printf '%s\n' "$APP_SHA" > "$HOST_NEW/APP_ARCHIVE_SHA256"
    host_files="$host_files APP_ARCHIVE_SHA256 Cobalt.app/Contents/Info.plist Cobalt.app/Contents/MacOS/Cobalt"
fi
fail_point host-directory
if [ -d "$HOST_DIR" ]; then
    for file in $host_files; do
        cmp "$HOST_DIR/$file" "$HOST_NEW/$file" >/dev/null 2>&1 ||
            fail "immutable host release $HOST_ID differs from its verified copy"
    done
    rm -rf "$HOST_NEW"
else
    mv "$HOST_NEW" "$HOST_DIR" || fail "cannot activate immutable host release $HOST_ID"
fi
HOST_NEW=

if [ "$HOST_UPDATE" != true ]; then
    LAUNCHER_NEW=$STAGE/launcher
    mkdir "$LAUNCHER_NEW"
    printf '%s\n' "$ROOT" > "$LAUNCHER_NEW/root"
    cat > "$LAUNCHER_NEW/kobo" <<'EOF'
#!/bin/sh
set -eu
target=$0
while [ -L "$target" ]; do
    link=$(readlink "$target") || {
        echo "kobo: managed command link is invalid" >&2
        exit 1
    }
    case "$link" in
        /*) target=$link ;;
        *) target=$(dirname "$target")/$link ;;
    esac
done
launcher=$(dirname "$target")
root=$(cat "$launcher/root")
selected=$(cat "$root/current")
case "$selected" in
    ''|*[!A-Za-z0-9._-]*)
        echo "kobo: managed host selector is invalid" >&2
        exit 1
        ;;
esac
exec "$root/hosts/$selected/kobo" "$@"
EOF
    chmod 700 "$LAUNCHER_NEW/kobo"
    if [ -d "$ROOT/launcher" ]; then
        if ! cmp "$ROOT/launcher/root" "$LAUNCHER_NEW/root" >/dev/null 2>&1 ||
            ! cmp "$ROOT/launcher/kobo" "$LAUNCHER_NEW/kobo" >/dev/null 2>&1; then
            fail "managed kobo launcher changed; refusing to replace it"
        fi
    else
        mv "$LAUNCHER_NEW" "$ROOT/launcher" ||
            fail "cannot activate the stable kobo launcher"
    fi
fi

CURRENT_NEW=$ROOT/.current.new.$$
rm -f "$CURRENT_NEW"
printf '%s\n' "$HOST_ID" > "$CURRENT_NEW"
fail_point before-selector
mv -f "$CURRENT_NEW" "$ROOT/current" ||
    fail "cannot atomically select host release $HOST_ID"
CURRENT_NEW=
fail_point after-selector

# The app beside the command is where `kobo ui` finds it, in a folder nobody
# browses, so a copy goes in Applications to be found and opened like any
# other app. Every install and update puts the current release's app there,
# so the copy and the command stay the same version. The installer replaces
# only a copy it records having made: a Cobalt.app someone put there by hand
# or built from source carries the same identifier and is left alone. Where
# the launcher is goes in a file the app reads, because an app opened from
# the Finder has none of the shell's variables to find the installation by.
# Nothing here can fail an installation that has already been made.
if [ -n "$APP_ASSET" ]; then
    recorded_copy=$(cat "$ROOT/app-copy" 2>/dev/null || true)
    if [ -n "$recorded_copy" ] && [ -d "$recorded_copy" ]; then
        # The copy made before stays where it is, so updating it never
        # leaves it behind for a second copy somewhere else.
        applications=$(dirname "$recorded_copy")
    elif [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ]; then
        applications=$HOME/Applications
    elif [ -d /Applications ] && [ -w /Applications ]; then
        applications=/Applications
    else
        applications=$HOME/Applications
    fi
    app_copy=$applications/Cobalt.app
    app_record=$ROOT/app-copy
    if ps -ax -o comm= | grep -Fqx "$app_copy/Contents/MacOS/Cobalt"; then
        say "Cobalt is running. Quit it and run the installer again to update $app_copy."
    elif { [ -e "$app_copy" ] || [ -L "$app_copy" ]; } &&
        [ "$(cat "$app_record" 2>/dev/null)" != "$app_copy" ]; then
        say "Left $app_copy as it was: this installer did not put it there. Open Cobalt with 'kobo ui'."
    else
        APP_COPY_NEW=$applications/.Cobalt.app.new.$$
        rm -rf "$APP_COPY_NEW"
        if mkdir -p "$applications" &&
            cp -pR "$HOST_DIR/Cobalt.app" "$APP_COPY_NEW" &&
            rm -rf "$app_copy" &&
            mv "$APP_COPY_NEW" "$app_copy"; then
            printf '%s\n' "$app_copy" > "$app_record"
            APP_TO_OPEN=$app_copy
            say "Cobalt.app is in $applications."
        else
            say "Could not put Cobalt.app in $applications. Open Cobalt with 'kobo ui'."
        fi
        rm -rf "$APP_COPY_NEW"
        APP_COPY_NEW=
    fi
    support="$HOME/Library/Application Support/Cobalt"
    { mkdir -p "$support" &&
        printf '%s\n' "$ROOT/launcher/kobo" > "$support/kobo-launcher"; } 2>/dev/null || true
fi

if [ "$HOST_UPDATE" != true ]; then
    COMMAND_NEW=$INSTALL_DIR/.kobo.new.$$
    rm -f "$COMMAND_NEW"
    ln -s "$COMMAND_DESTINATION" "$COMMAND_NEW" ||
        fail "cannot stage the kobo command link"
    mv -f "$COMMAND_NEW" "$TARGET" || fail "cannot activate the kobo command link"
    COMMAND_NEW=

    STATE_NEW=$ROOT/install-state.new.$$
    {
        printf 'cobalt-kobo-install 1\n'
        printf 'binary %s\n' "$TARGET"
        printf 'release %s\n' "$RELEASE"
        printf 'version %s\n' "$VERSION"
        printf 'channel %s\n' "$SETUP_CHANNEL"
        printf 'host-channel %s\n' "$CHANNEL"
        printf 'platform %s\n' "$PLATFORM"
        printf 'source %s\n' "$manifest_source"
    } > "$STATE_NEW"
    mv "$STATE_NEW" "$STATE"
fi

if [ "$NO_PATH" != true ]; then
    case ":${PATH:-}:" in
        *:"$INSTALL_DIR":*) ;;
        *)
            shell_name=$(basename "${SHELL:-sh}")
            case "$shell_name" in
                zsh) rc=$HOME/.zshrc ;;
                bash)
                    if [ "$uname_s" = Darwin ]; then rc=$HOME/.bash_profile; else rc=$HOME/.bashrc; fi
                    ;;
                *) rc=$HOME/.profile ;;
            esac
            begin='# >>> Cobalt kobo installer >>>'
            if ! grep -F "$begin" "$rc" >/dev/null 2>&1; then
                {
                    printf '\n%s\n' "$begin"
                    printf '%s\n' "export PATH=\"$INSTALL_DIR:\$PATH\""
                    printf '%s\n' '# <<< Cobalt kobo installer <<<'
                } >> "$rc"
            fi
            say "Added $INSTALL_DIR to PATH in $rc (idempotent marked block)."
            say "Open a new shell, or run: export PATH=\"$INSTALL_DIR:\$PATH\""
            ;;
    esac
fi

if [ "$HOST_UPDATE" = true ]; then
    say "Updated kobo to $VERSION ($CHANNEL) at $TARGET."
    exit 0
fi
say "Installed kobo $VERSION at $TARGET."
if [ "$WSL" = true ]; then
    say "WSL detected. Kobo drives normally appear below /mnt; eject them from Windows, not WSL."
fi

# On a Mac the window is where a reader is set up: it shows the reader it
# found, what installing changes, and each step as it happens, where this
# terminal can only wait and ask. So the installer opens it and stops there.
# Setting up here as well would be two programs writing to one reader. A
# scripted install has nobody to look at a window, and a Mac with no screen
# to open one on fails the open, and both set up here as before.
open_app() {
    if [ "${KOBO_INSTALLER_TESTING:-0}" = 1 ] && [ -z "${KOBO_INSTALLER_OPEN:-}" ]; then
        return 1
    fi
    "${KOBO_INSTALLER_OPEN:-open}" "$1" >/dev/null 2>&1
}

if [ "$NO_SETUP" = false ] && [ "$NONINTERACTIVE" = false ] &&
    [ -n "$APP_TO_OPEN" ] && open_app "$APP_TO_OPEN"; then
    say "Opened Cobalt. Plug in your Kobo with a cable that carries data and set it up in the window."
    say "To set it up in this terminal instead, run: kobo setup"
    exit 0
fi

# Setup turns on the reader's SSH server with this computer's key as the only
# way in, then waits for the reader on Wi-Fi and saves it, so the apps that
# take files from a computer work without a second run or a pairing step.
if [ "$NO_SETUP" = false ]; then
    say "Setting up the reader: Cobalt, SSH with this computer's key, and saving it for kobo commands."
    if [ "$NONINTERACTIVE" = true ]; then
        "$TARGET" setup --release-dir "$RELEASE" --non-interactive --yes
    else
        "$TARGET" setup --release-dir "$RELEASE" --wait-for-reader
    fi
else
    say "Run 'kobo setup' later with the charged reader connected by USB. It also saves the reader for kobo commands."
fi
