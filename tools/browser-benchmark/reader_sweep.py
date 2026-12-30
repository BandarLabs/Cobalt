"""Observe live pages in an already open Browse on a reserved physical reader.

    python reader_sweep.py --device "$READER" --build "$REV" --out trial \
        --lock-dir "$LOCK" --lock-owner "$OWNER" --ids 1 2 10

Omit --ids for the full list except manual PDF 095. Repeat to resume. Use a
clean test profile. The local PNGs can contain personal information. Review
them manually. Observation times include polling and are unsuitable for speed
comparisons. Neither a picture nor a Reload button establishes a usable page.
"""
import argparse
import hashlib
import json
import re
import secrets
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from run import read_cases


class Stop(Exception):
    """An observation needs the operator's attention."""


def digest(data):
    return hashlib.sha256(data).hexdigest()


def fields(panel, kind):
    return [parts[3] for line in panel.splitlines()
            if len(parts := line.split(' ', 3)) == 4 and parts[0] == kind]


class Reader:
    def __init__(self, args):
        self.args = args
        self.size = None

    def check(self):
        lock = self.args.lock_dir
        owner = lock / 'owner'
        if (not self.args.lock_owner.strip() or owner.is_symlink() or not owner.is_file()
                or owner.read_text().strip() != self.args.lock_owner):
            raise Stop('Reader lock missing or owner changed')

    def command(self, *args):
        self.check()
        if args[0] == 'shell':
            argv = ['kobo', 'shell', '--device', self.args.device, *args[1:]]
        else:
            argv = ['kobo', *args, '--device', self.args.device]
        try:
            result = subprocess.run(argv, capture_output=True, check=True, timeout=55, text=True)
        except (OSError, subprocess.SubprocessError, UnicodeError):
            # The command can contain the reader address and individual keystrokes.
            raise Stop('Reader command failed or timed out') from None
        self.check()
        return result.stdout

    def status(self):
        lines = self.command('shell', """pidof kobod >/dev/null || exit 1
cut -d, -f3 /mnt/onboard/.kobo/version
cat /sys/class/power_supply/*/capacity 2>/dev/null""").splitlines()
        if (len(lines) < 2 or not re.fullmatch(r'\d+\.\d+\.\d+', lines[0])
                or any(not n.isdecimal() or int(n) > 100 for n in lines[1:])):
            raise Stop('Cannot verify Cobalt firmware and battery')
        battery = min(map(int, lines[1:]))
        if battery < 18:
            raise Stop('Battery below 18%')
        return lines[0], battery

    def screen(self):
        panel = self.command('dev', 'screen')
        header = re.fullmatch(r'screen \d+ of browser, panel (\d+) by (\d+)', panel.partition('\n')[0])
        if not header:
            raise Stop('Browse is no longer in front')
        size = tuple(map(int, header.groups()))
        if self.size and size != self.size:
            raise Stop('Panel dimensions changed')
        self.size = size
        return panel

    def page(self):
        panel = self.screen()
        glyphs = fields(panel, 'BarGlyph')
        if 'Close keyboard' in glyphs or 'Close browser' not in glyphs:
            raise Stop('Expected the Browse page toolbar with the keyboard closed')
        return panel

    def editor(self, expected=None):
        for _ in range(12):
            panel = self.screen()
            if 'Close keyboard' in fields(panel, 'BarGlyph'):
                # Address fields belong to the top bar. Never type into a page form.
                bar = re.search(r'^TopBar \S+ (\d+)$', panel, re.M)
                if not bar or not re.search(rf'^Field \S+ {bar[1]}$', panel, re.M):
                    raise Stop('Unexpected editor')
                value = re.findall(rf'^FieldValue \S+ {bar[1]} (.*)$', panel, re.M)
                if len(value) == 1:
                    draft = value[0]
                    if expected is None or draft == expected + '|':
                        return
                    # Long addresses show only their tail. Check every chunk
                    # before continuing, including all newly typed characters.
                    if (draft.startswith('…') and draft.endswith('|') and len(draft) >= 18
                            and expected.endswith(draft[1:-1])):
                        return
            elif expected is not None:
                raise Stop('Address editor closed')
            time.sleep(.35)
        raise Stop('Address not confirmed, submission cancelled')

    def load(self, address):
        self.page()
        self.command('dev', 'key', 'ctrl+l')
        self.editor()
        self.command('dev', 'key', 'ctrl+a')
        for i in range(0, len(address), 16):
            self.editor(address[:i] if i else None)
            self.command('dev', 'key', *address[i:i + 16])
        self.editor(address)
        start = time.monotonic()
        self.command('dev', 'key', 'enter')
        return start

    def observe(self, row, battery):
        from PIL import Image

        start = self.load(row['url'])
        time.sleep(1.75)
        while True:
            panel = self.page()
            glyphs = fields(panel, 'BarGlyph')
            elapsed = time.monotonic() - start
            ready = 'Reload' in glyphs and 'Stop' not in glyphs
            if ready or elapsed >= 24:
                break
            time.sleep(.9)
        with tempfile.TemporaryDirectory(dir=self.args.out) as folder:
            shot = Path(folder) / 'page.png'
            self.command('shot', '--out', str(shot))
            self.page()
            with Image.open(shot) as image:
                if image.format != 'PNG' or image.size != self.size:
                    raise Stop('Capture does not match the panel')
                image.verify()
            data = shot.read_bytes()
        record = dict(id=row['id'], observed_s=round(elapsed, 2), battery=battery,
                      reload_available=ready, has_picture='\nPicture ' in panel,
                      link_targets=panel.count('\nQuietLink '), sha256=digest(data))
        return record, data


def resume(args, rows, firmware, size):
    out = args.out
    out.mkdir(parents=True, exist_ok=True)
    manifest = out / 'run.json'
    salt = json.loads(manifest.read_text())['salt'] if manifest.exists() else secrets.token_hex(16)
    meta = dict(format=1, build=args.build, firmware=firmware, panel=list(size), salt=salt,
                reader=digest((salt + args.device).encode()),
                corpus=digest(json.dumps(rows, sort_keys=True).encode()), manual=['095'])
    if manifest.exists():
        if json.loads(manifest.read_text()) != meta:
            raise Stop('Build, device or corpus changed, use a new output folder')
    else:
        if any(out.iterdir()):
            raise Stop('Use a new output folder')
        with manifest.open('x') as stream:
            print(json.dumps(meta, indent=2), file=stream)
    log = out / 'pages.jsonl'
    done = set()
    if log.exists():
        for line in log.read_text().splitlines():
            record = json.loads(line)
            tag = record['id']
            if not re.fullmatch(r'\d{3}', tag) or tag in done or tag == '095':
                raise Stop('Invalid observation log')
            if digest((out / f'{tag}.png').read_bytes()) != record['sha256']:
                raise Stop('Saved capture changed')
            done.add(tag)
    if {p.stem for p in out.glob('*.png')} != done:
        raise Stop('Unrecorded capture, review the output folder')
    return log, done


def sweep(args):
    if not args.device.strip() or args.device.startswith('-'):
        raise Stop('Specify a paired reader address')
    if (not re.fullmatch(r'[a-zA-Z0-9_+.-]+', args.build)
            or re.search(r'\d+\.\d+\.\d+\.\d+', args.build)
            or args.device in args.build):
        raise Stop('Use a short build identifier')
    if args.out.resolve().is_relative_to(args.lock_dir.resolve()):
        raise Stop('Output must be outside the lock')
    rows = read_cases()
    selected = [r for r in rows if not args.ids or int(r['id']) in args.ids]
    if any(r['id'] == '095' for r in selected):
        print('095 requires manual PDF review')
    targets = [row for row in selected if row['id'] != '095']
    if not targets:
        return
    reader = Reader(args)
    firmware, _ = reader.status()
    reader.page()
    log, done = resume(args, rows, firmware, reader.size)
    for row in targets:
        tag = row['id']
        if tag in done:
            continue
        current, battery = reader.status()
        if current != firmware:
            raise Stop('Firmware changed')
        record, data = reader.observe(row, battery)
        reader.check()
        with (args.out / f'{tag}.png').open('xb') as stream:
            stream.write(data)
        with log.open('a') as stream:
            print(json.dumps(record), file=stream)
        print(tag, 'observed', record['observed_s'], 's', flush=True)
        if not record['reload_available']:
            raise Stop('No Reload control after waiting, inspect before resuming')


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument('--device', required=True)
    parser.add_argument('--out', required=True, type=Path)
    parser.add_argument('--build', required=True)
    parser.add_argument('--lock-owner', required=True)
    parser.add_argument('--lock-dir', required=True, type=Path)
    parser.add_argument('--ids', nargs='+', type=int, choices=range(1, 101), metavar='ID')
    try:
        sweep(parser.parse_args(argv))
    except Stop as exc:
        print(f'Stopped. {exc}', file=sys.stderr)
        return 1
    except ImportError:
        print('Stopped. Install Pillow for screenshot checks.', file=sys.stderr)
        return 1
    except (OSError, SyntaxError, ValueError, TypeError, KeyError):
        print('Stopped. Check the lock, metadata and PNG files.', file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
