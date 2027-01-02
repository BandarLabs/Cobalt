"""Verify that Browse, Smalt and Rust hosts use the same local engine crates."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CORE = ('kobo-dom', 'kobo-flow', 'kobo-js', 'kobo-page', 'kobo-paint')


def git(repo, *args, **kwargs):
    return subprocess.check_output(['git', *args], cwd=repo, **kwargs)


DESKTOP = 'desktop/browse-macos/engine'
CONSUMERS = {
    'browse': ('apps/browser', 'armv7-unknown-linux-musleabihf'),
    'macos': (DESKTOP, 'aarch64-apple-darwin'),
    'ubuntu': (DESKTOP, 'x86_64-unknown-linux-gnu'),
    'embed': ('crates/kobo-page', 'x86_64-unknown-linux-gnu'),
}


def linked(repo, consumer):
    manifest, target = CONSUMERS[consumer]
    # A device build must not pull in a desktop host, even via a build script.
    edges = 'normal,build' if consumer == 'browse' else 'normal'
    tree = subprocess.check_output([
        'cargo', 'tree', '--manifest-path', manifest + '/Cargo.toml', '--locked',
        '--target', target, '--edges', edges, '--prefix', 'none',
        '--no-dedupe', '--format', '{p}|{f}'], cwd=repo, text=True)
    result = {}
    for line in tree.splitlines():
        package, _, features = line.partition('|')
        name = package.split()[0]
        if consumer == 'browse' and (
            f'({repo / "desktop"}/' in package
            or name in {'browse-engine', 'gtk', 'gtk-sys', 'gtk4', 'gtk4-sys'}
        ):
            raise ValueError(f'Desktop dependency in Kobo Browse: {package}')
        if name in CORE:
            expected = repo / 'crates' / name
            if not package.endswith(f'({expected})'):
                raise ValueError(f'{name} resolved outside the shared engine: {package}')
            result[name] = sorted(set(features.split(',')) - {''})
    if set(result) != set(CORE):
        raise ValueError(f'Missing engine dependencies: {set(CORE) - result.keys()}')
    return result


def snapshot(repo, paths):
    """Compare Git object IDs and file modes, including files absent in a sparse checkout."""
    tree = git(repo, 'ls-tree', '-r', '-z', 'HEAD', '--', *paths)
    files = {}
    for entry in tree.split(b'\0'):
        if entry:
            mode_and_hash, name = entry.split(b'\t', 1)
            files[os.fsdecode(name)] = mode_and_hash
    return files


def compare(browse, smalt, base=None, desktop_base=None, names=CORE):
    if (base is None) != (desktop_base is None):
        raise ValueError('Supply both historical revisions or neither')
    paths = ['crates/' + name for name in names]
    # Some shared sources are included by path, outside the five linked crates.
    paths.extend(('vendor/html5ever', 'crates/kobo-web-document',
                  'crates/kobo-net/src/zstd.rs', 'apps/browser/src/fresh.rs'))
    if base is None:
        paths.extend(('crates/kobo-faces', 'crates/kobo-text/fonts',
                      'crates/kobo-avif', 'crates/kobo-web-layout',
                      'crates/kobo-wasm/src', 'crates/kobo-wasm/Cargo.toml',
                      'vendor/tiny-skia-path', 'vendor/heifer-av1-dec', 'vendor/zune-jpeg'))
    for repo in (browse, smalt):
        if git(repo, 'status', '--porcelain', '--', *paths):
            raise ValueError(f'Uncommitted engine edits in {repo}')
    if base is None:
        left, right = snapshot(browse, paths), snapshot(smalt, paths)
        changed = sorted(p for p in left.keys() | right.keys() if left.get(p) != right.get(p))
        if changed:
            raise ValueError('Unmatched engine paths:\n' + '\n'.join(changed))
        if not left:
            raise ValueError('No shared engine files found')
        return sorted(left)
    # Replay the entire shared delta in an isolated index in the desktop
    # repository. This also works when the checkouts are separate clones.
    patch = git(browse, 'diff', '--no-ext-diff', '--no-textconv', '--binary',
                '--no-renames', base, 'HEAD', '--', *paths)
    with tempfile.TemporaryDirectory() as folder:
        env = dict(os.environ, GIT_INDEX_FILE=str(Path(folder) / 'index'))
        git(smalt, 'read-tree', desktop_base, env=env)
        if patch:
            git(smalt, 'apply', '--cached', '--whitespace=nowarn', env=env, input=patch)
        changed = git(smalt, 'diff', '--cached', '--name-only', 'HEAD', '--',
                      *paths, env=env).decode().splitlines()
        if changed:
            raise ValueError('Unmatched engine paths:\n' + '\n'.join(changed))
    return git(browse, 'diff', '--name-only', base, 'HEAD', '--', *paths).decode().splitlines()


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('smalt', nargs='?', type=Path, help='Optional historical Smalt checkout')
    parser.add_argument('--base', help='Historical Browse revision for delta comparison')
    parser.add_argument('--desktop-base', help='Paired historical Smalt revision')
    parser.add_argument('--source-only', action='store_true', help='Skip Cargo dependency checks')
    args = parser.parse_args()
    desktop = ROOT if args.smalt is None else args.smalt.resolve()
    result = {'browse': git(ROOT, 'rev-parse', 'HEAD').decode().strip()}
    if args.smalt is None:
        if args.source_only or args.base or args.desktop_base:
            parser.error('Source comparison requires a second checkout')
        result['smalt'] = result['browse']
        result['embed_features'] = linked(ROOT, 'embed')
    else:
        files = compare(ROOT, desktop, args.base, args.desktop_base)
        result['smalt'] = git(desktop, 'rev-parse', 'HEAD').decode().strip()
        if args.base is None:
            result['shared_files_verified'] = len(files)
        else:
            result['shared_updates_verified'] = files
            result['baseline'] = [args.base, args.desktop_base]
    if not args.source_only:
        result['browse_features'] = linked(ROOT, 'browse')
        result['smalt_features'] = linked(desktop, 'macos')
        result['ubuntu_features'] = linked(desktop, 'ubuntu')
    print(json.dumps(result, indent=2))
