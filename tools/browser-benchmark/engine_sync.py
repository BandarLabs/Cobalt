"""Check shared engine updates against two committed browser checkouts."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[2]
CORE = ('kobo-dom', 'kobo-flow', 'kobo-js', 'kobo-page', 'kobo-paint')
# The last pair reviewed together. Desktop carries additional capabilities
# (e.g. WebGL and video), so comparing just the two tips would hide drift.
BROWSE = '1356a156dfb41f857e1fe63de0b9900a29dfd82a'
SMALT = '287bd942199afcccd149610a831e18303be043d5'


def git(repo, *args, **kwargs):
    return subprocess.check_output(['git', *args], cwd=repo, **kwargs)


def linked(repo, mac):
    manifest = 'desktop/browse-macos/engine' if mac else 'apps/browser'
    target = 'aarch64-apple-darwin' if mac else 'armv7-unknown-linux-musleabihf'
    tree = subprocess.check_output([
        'cargo', 'tree', '--manifest-path', manifest + '/Cargo.toml', '--locked',
        '--target', target, '--edges', 'normal', '--prefix', 'none',
        '--no-dedupe', '--format', '{p}|{f}'], cwd=repo, text=True)
    result = {}
    for line in tree.splitlines():
        package, _, features = line.partition('|')
        name = package.split()[0]
        if name in CORE:
            expected = repo / 'crates' / name
            if not package.endswith(f'({expected})'):
                raise ValueError(f'{name} resolved outside the shared engine: {package}')
            result[name] = sorted(set(features.split(',')) - {''})
    if set(result) != set(CORE):
        raise ValueError(f'Missing engine dependencies: {set(CORE) - result.keys()}')
    return result


def compare(browse, smalt, base, desktop_base, names=CORE):
    paths = ['crates/' + name for name in names]
    # Some shared sources are included by path, outside the five linked crates.
    paths.extend(('vendor/html5ever', 'crates/kobo-web-document',
                  'crates/kobo-net/src/zstd.rs', 'apps/browser/src/fresh.rs'))
    for repo in (browse, smalt):
        if git(repo, 'status', '--porcelain', '--', *paths):
            raise ValueError(f'Uncommitted engine edits in {repo}')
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
    parser.add_argument('smalt', type=Path, help='Smalt checkout')
    parser.add_argument('--base', default=BROWSE)
    parser.add_argument('--desktop-base', default=SMALT)
    args = parser.parse_args()
    desktop = args.smalt.resolve()
    files = compare(ROOT, desktop, args.base, args.desktop_base)
    print(json.dumps({
        'shared_updates_verified': files,
        'browse': git(ROOT, 'rev-parse', 'HEAD').decode().strip(),
        'smalt': git(desktop, 'rev-parse', 'HEAD').decode().strip(),
        'browse_features': linked(ROOT, False),
        'smalt_features': linked(desktop, True),
        'baseline': [args.base, args.desktop_base],
    }, indent=2))
