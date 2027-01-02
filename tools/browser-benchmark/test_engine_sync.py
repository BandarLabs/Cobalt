import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from engine_sync import CORE, compare, git, linked


class EngineSync(unittest.TestCase):
    def test_platform_delta_is_preserved_and_unmatched_edits_fail(self):
        with tempfile.TemporaryDirectory() as folder:
            browse, smalt = [Path(folder) / k for k in ('browse', 'smalt')]

            def save(repo, source):
                path = repo / 'crates/kobo-page/src/shared.rs'
                path.write_text(source)
                git(repo, 'add', 'crates')
                git(repo, '-c', 'user.name=Test', '-c', 'user.email=test@example.org',
                    '-c', 'commit.gpgsign=false', 'commit', '-qm', 'Test snapshot')
                return git(repo, 'rev-parse', 'HEAD').decode().strip()

            for repo in (browse, smalt):
                repo.mkdir()
                git(repo, 'init', '-q')
                (repo / 'crates/kobo-page/src').mkdir(parents=True)
            base = save(browse, 'one')
            save(smalt, 'one')
            self.assertEqual(compare(browse, smalt), ['crates/kobo-page/src/shared.rs'])
            with self.assertRaisesRegex(ValueError, 'both historical'):
                compare(browse, smalt, base)
            font = smalt / 'crates/kobo-text/fonts/face.ttf'
            font.parent.mkdir(parents=True)
            font.write_bytes(b'font')
            with self.assertRaisesRegex(ValueError, 'Uncommitted'):
                compare(browse, smalt)
            save(smalt, 'one')
            with self.assertRaisesRegex(ValueError, 'face.ttf'):
                compare(browse, smalt)
            font.unlink()
            (smalt / 'crates/kobo-page/src/desktop.rs').write_text('desktop')
            mac = save(smalt, 'one')
            with self.assertRaisesRegex(ValueError, 'desktop.rs'):
                compare(browse, smalt)
            save(browse, 'two')
            with self.assertRaisesRegex(ValueError, 'shared.rs'):
                compare(browse, smalt)
            with self.assertRaisesRegex(ValueError, 'shared.rs'):
                compare(browse, smalt, base, mac)
            save(smalt, 'two')
            self.assertEqual(compare(browse, smalt, base, mac), ['crates/kobo-page/src/shared.rs'])
            decoder = browse / 'crates/kobo-net/src/zstd.rs'
            decoder.parent.mkdir(parents=True)
            decoder.write_text('changed')
            save(browse, 'two')
            with self.assertRaisesRegex(ValueError, 'zstd.rs'):
                compare(browse, smalt, base, mac)
            (smalt / 'crates/kobo-page/src/desktop.rs').write_text('uncommitted')
            with self.assertRaisesRegex(ValueError, 'Uncommitted'):
                compare(browse, smalt)
            with self.assertRaisesRegex(ValueError, 'Uncommitted'):
                compare(browse, smalt, base, mac)

    def test_path_alias_cannot_hide_a_second_engine(self):
        repo = Path('/test')
        tree = ''.join(f'{name} v1 (/test/crates/{name})|one,two\n' for name in CORE)
        with patch.object(subprocess, 'check_output', return_value=tree) as call:
            self.assertEqual(linked(repo, 'macos')['kobo-page'], ['one', 'two'])
            call.return_value += 'kobo-js v2 (/another/copy)|\n'
            with self.assertRaisesRegex(ValueError, 'outside'):
                linked(repo, 'macos')

    def test_desktop_dependencies_are_excluded_from_the_reader(self):
        root = Path('/work')
        tree = ''.join(f'{name} v1 (/work/crates/{name})|\n' for name in CORE)
        with patch.object(subprocess, 'check_output') as call:
            for extra in ('shell v1 (/work/desktop/linux)', 'gtk4-sys v0.9', 'browse-engine v1'):
                call.return_value = tree + extra + '|\n'
                with self.assertRaisesRegex(ValueError, 'Desktop dependency'):
                    linked(root, 'browse')
                self.assertIn('normal,build', call.call_args.args[0])
                linked(root, 'ubuntu')

    def test_every_consumer_resolves_the_local_crates(self):
        root = Path('/work')
        tree = ''.join(f'{name} v1 (/work/crates/{name})|\n' for name in CORE)
        with patch.object(subprocess, 'check_output', return_value=tree) as call:
            for host, target, manifest in [
                ('browse', 'armv7-unknown-linux-musleabihf', 'apps/browser'),
                ('macos', 'aarch64-apple-darwin', 'desktop/browse-macos/engine'),
                ('ubuntu', 'x86_64-unknown-linux-gnu', 'desktop/browse-macos/engine'),
                ('embed', 'x86_64-unknown-linux-gnu', 'crates/kobo-page'),
            ]:
                linked(root, host)
                cmd = call.call_args.args[0]
                self.assertIn('--locked', cmd)
                self.assertIn(manifest + '/Cargo.toml', cmd)
                self.assertIn(target, cmd)
            call.return_value = tree.replace('kobo-page v1 (/work/crates/kobo-page)|\n', '')
            with self.assertRaisesRegex(ValueError, 'Missing engine dependencies'):
                linked(root, 'embed')
