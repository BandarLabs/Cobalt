#!/usr/bin/env python3
"""Check Frame planning, album names and repeated imports in a private shelf."""
import argparse
import json
import os
from pathlib import Path
import struct
import subprocess
import tempfile
import zlib


def png(shade):
    def chunk(kind, data):
        return struct.pack('>I', len(data))+kind+data+struct.pack('>I', zlib.crc32(kind+data))
    return (b'\x89PNG\r\n\x1a\n'+chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 1, 8, 0, 0, 0, 0))
            +chunk(b'IDAT', zlib.compress(bytes([0, shade, 255-shade])))+chunk(b'IEND', b''))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--cli', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    transcript = []
    with tempfile.TemporaryDirectory(prefix='cobalt-frame-plan-', dir='/tmp') as temp:
        root = Path(temp)
        env = dict(os.environ, TMPDIR=str(root), KOBO_SIM_PROFILE='clara-bw-391')
        first, second = root/'first.png', root/'second.png'
        first.write_bytes(png(0))
        second.write_bytes(png(80))

        def run(*arguments):
            result = subprocess.run([str(args.cli.resolve()), 'frame', *map(str, arguments)],
                                    env=env, capture_output=True, text=True, timeout=45)
            transcript.append({'arguments': [str(a).replace(temp, '<fixture>') for a in arguments],
                               'output': (result.stdout+result.stderr).replace(temp, '<fixture>'),
                               'exit_code': result.returncode})
            assert result.returncode == 0, transcript[-1]
            return result.stdout

        initial = run('plan', first, '--sim', '--album', 'Summer holiday')
        shelf = root/'cobalt-sim-data/frame'
        assert not shelf.exists(), 'Planning created or changed the shelf'
        assert '1 new' in initial and 'Summer holiday' in initial
        assert 'Frame transfer verified:' in run('push', first, '--sim', '--album', 'Summer holiday')
        assert 'Summer holiday' in run('ls', '--sim')
        before = {p.name: p.read_bytes() for p in shelf.iterdir()}
        repeated = run('plan', first, '--sim', '--album', 'Summer holiday')
        assert '0 new, 1 already present' in repeated
        removal = run('plan', second, '--sim', '--replace', '--album', 'Autumn')
        assert 'Remove: Summer holiday / first.png' in removal
        assert 'Add: Autumn / second.png' in removal
        assert before == {p.name: p.read_bytes() for p in shelf.iterdir()}, 'Plan changed the shelf'
        repeated_push = run('push', first, '--sim', '--album', 'Summer holiday')
        assert '0 new, 1 already present' in repeated_push
        assert before == {p.name: p.read_bytes() for p in shelf.iterdir()}, 'Repeated import changed content'
        # A second push adds: the first album stays, and the push ends by
        # naming every album now on the reader.
        added = run('push', second, '--sim', '--album', 'Autumn')
        assert 'Now on the reader: 2 photos in 2 albums.' in added, added
        assert 'Summer holiday: 1' in added and 'Autumn: 1' in added
        listed = run('ls', '--sim')
        assert 'Summer holiday' in listed and 'Autumn' in listed
        run('restore', '--sim')
        assert before == {p.name: p.read_bytes() for p in shelf.iterdir() if p.is_file() and not p.name.startswith('.')}, 'Restore did not undo the added album'
        # `--delete`, the old spelling of `--replace`, still replaces.
        run('push', second, '--sim', '--delete', '--album', 'Autumn')
        assert 'Summer holiday' not in run('ls', '--sim')
        run('restore', '--sim')
        assert before == {p.name: p.read_bytes() for p in shelf.iterdir() if p.is_file() and not p.name.startswith('.')}, 'Restore did not recover original shelf'
        first_id = run('ls', '--sim').split('\t')[0]
        run('rm', first_id, '--sim')
        assert 'empty' in run('ls', '--sim')
        run('restore', '--sim')
        assert 'Summer holiday' in run('ls', '--sim')
        assert len(list(shelf.glob('.recovery-?'))) <= 2, 'Recovery grew beyond two slots'
        # If the next recovery copy cannot finish, do not apply the replacement.
        active_before = (shelf/'.recovery-current').read_text()
        current_before = (shelf/'manifest.v1').read_bytes()
        # A missing original is repairable. Block the pointer update instead
        # so a real copy failure cannot displace the last working backup.
        blocked = shelf/'.recovery-pointer.writing'
        blocked.mkdir()
        failed = subprocess.run([str(args.cli.resolve()), 'frame', 'push', str(second), '--sim', '--replace'],
                                env=env, capture_output=True, text=True, timeout=45)
        assert failed.returncode != 0 and 'preserve' in failed.stderr
        assert (shelf/'manifest.v1').read_bytes() == current_before
        assert (shelf/'.recovery-current').read_text() == active_before
        blocked.rmdir()
        run('restore', '--sim')
        # A missing recovery photo must fail before replacing the current manifest.
        active = (shelf/'.recovery-current').read_text()
        backup = next((shelf/f'.recovery-{active}').glob('*.png'))
        current = {p.name: p.read_bytes() for p in shelf.iterdir() if p.is_file()}
        backup.write_bytes(b'')
        for damage in ('empty', 'missing'):
            if damage == 'missing':
                backup.unlink()
            refused = subprocess.run([str(args.cli.resolve()), 'frame', 'restore', '--sim'],
                                     env=env, capture_output=True, text=True, timeout=45)
            assert refused.returncode != 0 and damage in refused.stderr, refused
            assert {p.name: p.read_bytes() for p in shelf.iterdir() if p.is_file()} == current
        # A missing original can be sent again from the computer.
        (shelf/f'{first_id}.png').unlink()
        repair = run('push', first, '--sim', '--album', 'Summer holiday')
        assert '1 new' in repair and (shelf/f'{first_id}.png').read_bytes() == before[f'{first_id}.png']

    (args.output/'transcript.json').write_text(json.dumps(transcript, indent=2)+'\n')
    (args.output/'result.json').write_text(json.dumps({'status': 'passed', 'physical_hardware': False,
        'checks': ['plan does not create shelf', 'push reports success only after shelf readback', 'album name survives push and list',
                   'repeated import explicitly reuses photo', 'concrete deletion list',
                   'a second push adds and names every album on the reader', 'delete still replaces',
                   'plan leaves existing shelf unchanged', 'repeated push preserves image bytes', 'replacement and removal can be restored',
                   'recovery limited to two slots', 'failed recovery copy refuses replacement', 'incomplete recovery refused before manifest change']}, indent=2)+'\n')


if __name__ == '__main__':
    main()
