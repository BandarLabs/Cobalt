"""Build the same page-check driver with the Smalt branch's engine features."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

from engine_sync import ROOT, git, linked


def prepare(desktop, folder):
    # Only include tracked driver inputs. Never copy a Cargo build directory.
    folder.mkdir(parents=True)
    # The driver also includes the response decoder directly by relative path.
    (folder / "crates").symlink_to(desktop / "crates", target_is_directory=True)
    project = Path('tools/page-check')
    inputs = (project, 'apps/browser/src/fresh.rs', 'apps/browser/examples/browse_visual.rs')
    for item in git(ROOT, 'ls-files', '-z', *inputs).decode().split('\0'):
        if item:
            (folder / item).parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(ROOT / item, folder / item)
    features = linked(desktop, 'macos')
    manifest = folder / project / 'Cargo.toml'
    text = manifest.read_text()
    for name in ('crates', 'vendor'):
        # Keep absolute paths so Cargo sees the original workspace package settings.
        prefix = json.dumps((desktop / name).as_posix() + '/', ensure_ascii=False)[:-1]
        text = text.replace(f'path = "../../{name}/', 'path = ' + prefix)
    manifest.write_text(text)
    flags = [f'{name}/{feature}' for name, enabled in features.items() for feature in enabled]
    (folder / 'build.json').write_text(json.dumps({
        'driver': git(ROOT, 'rev-parse', 'HEAD').decode().strip(),
        'engine': git(desktop, 'rev-parse', 'HEAD').decode().strip(),
        'desktop_features': flags,
        'additional_driver_features': ['kobo-page/rare-keys', 'kobo-paint/compare']
    }, indent=2))
    return manifest, flags


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('smalt', type=Path)
    parser.add_argument('folder', type=Path, help='new folder for driver sources and Cargo.lock')
    args = parser.parse_args()
    manifest, flags = prepare(args.smalt.resolve(), args.folder.resolve())
    target = Path(os.environ.get('CARGO_TARGET_DIR', ROOT / 'target')).resolve()
    subprocess.run(['cargo', 'build', '--offline', '--target-dir', target, '--manifest-path', manifest,
                    '--features', ','.join(flags), '--profile', 'checked',
                    '--bin', 'page-check', '--example', 'browse_visual'], check=True)
