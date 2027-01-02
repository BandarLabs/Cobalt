#!/usr/bin/env python3
"""Drive Panels against original local fixtures in isolated simulator storage."""
import argparse
import io
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time
import urllib.request
import zipfile

from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]


def comic_bytes(colour=False):
    archive = io.BytesIO()
    with zipfile.ZipFile(archive, 'w', compression=zipfile.ZIP_DEFLATED) as volume:
        for number in (10, 2, 1):
            page = Image.new('RGB' if colour else 'L', (800, 1100), (255, 255, 255) if colour else 255)
            draw = ImageDraw.Draw(page)
            # Original geometric panels, with no external artwork or story text.
            font = ImageFont.load_default(size=40)
            draw.text((50, 35), f'Fixture page {number}', fill=0, font=font)
            for index, box in enumerate(((45, 120, 755, 410), (45, 435, 385, 1030), (410, 435, 755, 1030))):
                draw.rectangle(box, outline=0, width=5)
                draw.ellipse((box[0]+40, box[1]+45, box[0]+170, box[1]+175), fill=((210, 45, 70), (40, 155, 95), (30, 100, 220))[index] if colour else 64 + index*64)
            encoded = io.BytesIO()
            page.save(encoded, format='PNG')
            volume.writestr(f'{number}.png', encoded.getvalue())
    return archive.getvalue()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--scale', default='default')
    parser.add_argument('--profile', default='clara-bw-391')
    parser.add_argument('--reader-tools', action='store_true', help='Exercise shared controls, RTL, spreads and process restart')
    parser.add_argument('--server-setup', action='store_true', help='Check address save recovery and private account entry without contacting a server')
    parser.add_argument('--onboarding', action='store_true', help='Exercise USB help and the bundled sample, including restart')
    parser.add_argument('--shelf-previews', action='store_true', help='Check saved shelf progress and cover-cache eviction with the original sample; requires --onboarding')
    parser.add_argument('--download-recovery', action='store_true', help='Recover a completed original CBZ checkpoint offline, including storage failure')
    parser.add_argument('--cbr', action='store_true', help='Check explicit CBR refusal')
    parser.add_argument('--sent', action='store_true', help='Push two comics with the real CLI while Panels runs, then --replace')
    parser.add_argument('--colour', action='store_true', help='Inspect original RGB artwork on color and grayscale profiles')
    args = parser.parse_args()
    if args.shelf_previews and not args.onboarding:
        parser.error('--shelf-previews requires --onboarding')
    args.output.mkdir(parents=True, exist_ok=True)
    target = Path(os.environ.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    binary = target / 'debug/kobo'
    if not binary.is_file():
        parser.error('Build kobo-cli before running this check.')
    process = None
    with tempfile.TemporaryDirectory(prefix='cq-comic-', dir='/tmp') as private:
        env = dict(os.environ, TMPDIR=private, CARGO_TARGET_DIR=str(target),
                   CARGO_PROFILE_DEV_DEBUG='0', CARGO_INCREMENTAL='0',
                   KOBO_SIM_PROFILE=args.profile, KOBO_TEXT_SCALE=args.scale,
                   KOBO_SIM_FIXTURE="original-geometric-comic", KOBO_SIM_SEED="0",
                   KOBO_SIM_CLOCK_MILLIS="1788850860000", KOBO_SIM_UTC_OFFSET_MINUTES="0")
        storage = Path(private)/'cobalt-sim-data/panels'
        storage.mkdir(parents=True)
        fixture = b'Rar!\x1a\x07\x01\x00' if args.cbr else comic_bytes(args.colour)
        if not args.sent:
            (storage/'volume.cbz').write_bytes(fixture)
        comic_key = hashlib.sha256(fixture).hexdigest()
        if args.download_recovery:
            completed = (ROOT/'apps/panels/assets/a-small-garden.cbz').read_bytes()
            completed_key = hashlib.sha256(completed).hexdigest()
            (storage/'partial-a.cbz').write_bytes(completed)
            state = Path(private)/'cobalt-sim-state/panels'
            state.mkdir(parents=True)
            (state/'partial').write_text(json.dumps(dict(schema='panels.download', version=1, payload=dict(
                key='garden.cbz', title='A small garden', url='https://example.com/garden.cbz',
                slot='0', bytes=str(len(completed)), digest=completed_key, complete=True))))
        log_path = args.output/'simulator.log'
        with log_path.open('w') as log:
            try:
                def start():
                    nonlocal process
                    log.seek(0)
                    log.truncate()
                    process = subprocess.Popen([str(binary), 'dev', '127.0.0.1:0'], cwd=ROOT/'apps/panels',
                                               env=env, stdout=log, stderr=log, start_new_session=True)
                    deadline = time.monotonic() + 120
                    address = None
                    while time.monotonic() < deadline:
                        if process.poll() is not None:
                            raise RuntimeError('Simulator exited: ' + log_path.read_text()[-2000:])
                        match = re.search(r'Kobo app simulator: http://(127\.0\.0\.1:\d+)', log_path.read_text())
                        if match:
                            address = match.group(1)
                            break
                        time.sleep(.1)
                    if address is None:
                        raise RuntimeError('Simulator startup timed out')

                    return address

                address = start()

                def get(endpoint):
                    with urllib.request.urlopen(f'http://{address}/{endpoint}', timeout=5) as response:
                        return response.read()

                def drive(step):
                    subprocess.run([str(binary), 'drive', '--address', address, '--shots', str(args.output/'cli-shots'), '--step', step], cwd=ROOT,
                                   env=env, check=True, timeout=20, stdout=log, stderr=log)

                def wait_for(text):
                    deadline = time.monotonic() + 30
                    while time.monotonic() < deadline:
                        if text in get('layout').decode():
                            return
                        if process.poll() is not None:
                            raise RuntimeError('Simulator stopped while waiting for ' + text)
                        time.sleep(.1)
                    raise RuntimeError('Timed out waiting for ' + text + ': ' + get('layout').decode()[-1800:])

                def wait_for_page(number, count=4):
                    # A page fills the screen, so its number is in the menu a
                    # tap in the middle brings up.
                    drive('wait-for-id comic-next')
                    drive('wait-idle')
                    size = json.loads(get('simulation'))['profile']
                    middle = f'tap-at {size["width"]//2},{size["height"]//2}'
                    drive(middle)
                    wait_for(f'Page {number} of {count}')
                    drive('tap Back to the page')
                    drive('wait-idle')

                def capture(label):
                    # Await application responses, then check frame reads themselves do not mutate history.
                    drive('wait-idle')
                    for method in ('post', 'put', 'patch'):
                        drive(f'expect-state /activity#/effects/{method} 0')
                    drive('expect-state /activity#/effects/fetch 0')
                    before = json.loads(get('simulation'))
                    for _ in range(8):
                        get('frame')
                        raw = get('ideal-frame')
                    after = json.loads(get('simulation'))
                    assert before == after, 'Screenshot requests changed simulation state'
                    layout = json.loads(get('layout'))
                    diagnostics = json.loads(get('diagnostics'))
                    width, height = before['profile']['width'], before['profile']['height']
                    Image.frombytes('L', (width, height), raw).save(args.output/(label+'.png'))
                    drive('shot '+label)
                    with Image.open(args.output/'cli-shots'/(label+'.png')) as cli_image:
                        assert cli_image.size == (width, height), 'CLI screenshot used different panel dimensions'
                    provenance = json.loads((args.output/'cli-shots'/(label+'.json')).read_text())
                    assert provenance['app'] == 'panels' and provenance['mode'] == 'single-app'
                    assert provenance['source']['fixture'] == 'original-geometric-comic'
                    assert len(provenance['source']['binarySha256']) == 64
                    assert provenance['fonts'], 'Capture has no installed font provenance'
                    assert provenance['simulation']['profile'] == after['profile']
                    data = dict(simulation=after, layout=layout, diagnostics=diagnostics)
                    (args.output/(label+'.json')).write_text(json.dumps(data, indent=2)+'\n')
                    errors = [issue for issue in diagnostics['issues'] if issue['severity'] == 'error']
                    assert not errors, f'{label}: {errors}'
                    return '\n'.join(' '.join(node.get('lines', [])) for node in layout['nodes'])

                if args.sent:
                    def push(*names, replace=False):
                        command = [str(binary), 'panels', 'push', *map(str, names), '--sim']
                        if replace:
                            command.append('--replace')
                        result = subprocess.run(command, cwd=ROOT, env=env, capture_output=True,
                                                text=True, timeout=60)
                        assert result.returncode == 0, result.stdout + result.stderr
                        return result.stdout
                    garden = Path(private)/'Garden Walk.cbz'
                    garden.write_bytes((ROOT/'apps/panels/assets/a-small-garden.cbz').read_bytes())
                    shapes = Path(private)/'Shapes at Night.cbz'
                    shapes.write_bytes(fixture)
                    third = Path(private)/'Third Volume.cbz'
                    third.write_bytes(comic_bytes(True))
                    wait_for('Add comic')
                    first = push(shapes)
                    assert 'Waiting in Panels: 1 comic.' in first, first
                    drive('lifecycle background')
                    drive('lifecycle foreground')
                    # A pushed comic goes on the shelf on return by itself.
                    drive('wait-for-id kept-' + hashlib.sha256(fixture).hexdigest())
                    wait_for('Shapes at Night')
                    capture('50-first-on-shelf')
                    second = push(garden)
                    assert 'Shapes at Night' not in second, 'an added comic is still listed as waiting'
                    assert 'Waiting in Panels: 1 comic.' in second, second
                    drive('lifecycle background')
                    drive('lifecycle foreground')
                    drive('wait-for-id kept-' + hashlib.sha256(garden.read_bytes()).hexdigest())
                    layout = capture('51-both-on-shelf')
                    assert 'Shapes at Night' in layout, 'the second push lost the first comic'
                    assert 'Added comic' not in layout, 'a sent title was lost'
                    assert not list(storage.glob('sent-*.cbz')), 'added comics left their sent files'
                    drive('tap-id load-sideload')
                    wait_for('Sent from your computer')
                    layout = capture('52-sent-list')
                    # The first comic's sent file went once it was added, so
                    # the second push dropped it from the list; the second
                    # is listed as already on the shelf.
                    assert layout.count('On your shelf') == 1 and 'A small garden' in layout, layout
                    drive('tap Back')
                    replaced = push(third, replace=True)
                    assert 'Waiting in Panels: 1 comic.' in replaced and 'Third Volume' in replaced, replaced
                    drive('lifecycle background')
                    drive('lifecycle foreground')
                    drive('wait-for-id kept-' + hashlib.sha256(third.read_bytes()).hexdigest())
                    capture('53-third-on-shelf')
                    (args.output/'result.json').write_text(json.dumps(dict(status='passed', profile=args.profile,
                        scale=args.scale, sent=True, checks=[
                            'a comic pushed while Panels runs goes on the shelf on return without a restart',
                            'a second push keeps the first comic, each under its own title',
                            'added comics leave no sent files behind and are marked on the shelf in the list',
                            '--replace sends only the new comic, which is added on return']), indent=2)+'\n')
                    return
                if args.download_recovery:
                    drive('wait-for-id retry')
                    wait_for('Download complete')
                    capture('40-completed-download')
                    drive('scenario storage-full')
                    drive('tap-id retry')
                    drive('wait-for-id import-retry')
                    capture('41-download-save-failed')
                    assert (state/'partial').read_bytes(), 'Failed copy erased the completed checkpoint'
                    drive('scenario normal')
                    drive('tap-id import-retry')
                    wait_for('Available on this reader')
                    capture('42-download-receipt')
                    assert (storage/completed_key).read_bytes() == completed
                    assert not (state/'partial').read_bytes(), 'Acknowledged import left an active checkpoint'
                    assert not (storage/'partial-a.cbz').exists()
                    drive('tap Back')
                    drive('wait-for-id kept-' + completed_key)
                    capture('43-recovered-library')
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)
                    address = start()
                    drive('wait-for-id kept-' + completed_key)
                    drive('tap-id kept-' + completed_key)
                    wait_for('Page 1 of 4')
                    capture('44-recovered-after-restart')
                    (args.output/'result.json').write_text(json.dumps(dict(status='passed', profile=args.profile,
                        scale=args.scale, download_recovery=True, original_fixture=True,
                        fetched=0, posted=0, completed_sha256=completed_key), indent=2)+'\n')
                    return
                wait_for('Add comic')
                drive('wait-for-id load-sideload')
                drive('wait-idle')
                if args.server_setup:
                    drive('tap-id browse-komga')
                    drive('wait-for-id provider.address')
                    capture('20-server-setup')
                    drive('tap-id provider.address')
                    drive('type https')
                    drive('tap-id kb.layer')
                    drive('type ://')
                    drive('tap-id kb.layer')
                    drive('type library')
                    drive('tap-id kb.layer')
                    drive('type .')
                    drive('tap-id kb.layer')
                    drive('type example')
                    drive('scenario storage-full')
                    drive('tap-id kb.enter')
                    wait_for('Address not saved')
                    capture('21-server-save-failed')
                    drive('scenario normal')
                    drive('tap-id server-retry')
                    drive('wait-for-id provider.account')
                    drive('expect https://library.example')
                    drive('tap-id provider.account')
                    drive('tap-id credential.enter')
                    drive('type reader')
                    capture('22-account-username')
                    drive('tap-id kb.enter')
                    drive('type fixture password')
                    assert 'fixture password' not in capture('23-account-password')
                    drive('tap-id kb.enter')
                    wait_for('Account details saved')
                    capture('24-account-saved')
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)
                    address = start()
                    wait_for('Add comic')
                    drive('tap-id browse-komga')
                    drive('wait-for-id provider.account')
                    drive('expect https://library.example')
                    capture('25-server-reopened')
                    drive('tap Back')
                    wait_for('Add comic')
                if args.onboarding:
                    (storage/'volume.cbz').unlink()
                    drive('tap-id load-sideload')
                    wait_for('Connect by USB')
                    capture('30-import-guide-connect')
                    drive('tap-id import-help-next')
                    wait_for('Open this folder')
                    capture('31-import-guide-folder')
                    drive('tap-id import-help-next')
                    wait_for('Copy your CBZ file')
                    capture('31-import-guide-copy')
                    drive('tap-id import-help-next')
                    wait_for('Return to Panels')
                    capture('32-import-guide-return')
                    drive('tap-id load-sideload')
                    wait_for('No volume.cbz in')
                    for heading in ('Copy your CBZ file', 'Open this folder', 'Connect by USB'):
                        drive('tap Back')
                        wait_for(heading)
                    drive('tap-id sample-comic')
                    wait_for('Keep a copy')
                    capture('33-sample-preview')
                    drive('scenario storage-full')
                    drive('tap-id import-confirm')
                    drive('wait-idle')
                    capture('34-sample-save-failed')
                    drive('scenario normal')
                    drive('tap-id import-retry')
                    wait_for('Available on this reader')
                    drive('tap-id import-open')
                    wait_for_page(1)
                    capture('35-sample-first-page')
                    profile = json.loads(get('simulation'))['profile']
                    drive(f'tap-at {profile["width"]*9//10},{profile["height"]//2}')
                    wait_for_page(2)
                    drive('wait-idle')
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=5)
                    address = start()
                    wait_for('Add comic')
                    sample_key = hashlib.sha256((ROOT/'apps/panels/assets/a-small-garden.cbz').read_bytes()).hexdigest()
                    if args.shelf_previews:
                        wait_for('Saved page 2 of 4')
                        capture('37-shelf-position-restored')
                        covers = [node['kind'] for node in json.loads(get('layout'))['nodes'] if node['kind'].startswith('FramedPicture(')]
                        assert covers, 'Saved cover did not load'
                        os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=5)
                        state = Path(private)/'cobalt-sim-state/panels'
                        cache_name = 'cache.t-' + hashlib.sha256(('panels.cover.v2\0'+sample_key).encode()).hexdigest()[:56]
                        (state/cache_name).unlink()
                        address = start()
                        wait_for('Saved page 2 of 4')
                        capture('38-shelf-cover-evicted')
                        covers = [node['kind'] for node in json.loads(get('layout'))['nodes'] if node['kind'].startswith('FramedPicture(')]
                        assert covers, 'Missing cover was not set from the title'
                    drive('tap-id kept-' + sample_key)
                    wait_for_page(2)
                    capture('36-sample-reopened')
                    drive('tap-id 4294967295')
                    wait_for('Add comic')
                    if args.shelf_previews:
                        wait_for('Saved page 2 of 4')
                        capture('39-shelf-cover-regenerated')
                        covers = [node['kind'] for node in json.loads(get('layout'))['nodes'] if node['kind'].startswith('FramedPicture(')]
                        assert covers, 'Opening did not rebuild the cover'
                        assert (state/cache_name).is_file(), 'The rebuilt cover was not kept'
                    (storage/'volume.cbz').write_bytes(fixture)
                drive('expect-state /clock#/mode "manual"')
                drive('clock advance 60000')
                drive('expect-state /clock#/monotonicMillis "60000"')
                drive('clock set 1788850920000 330')
                drive('expect-state /clock#/utcOffsetMinutes 330')
                drive('device battery 18 charging')
                drive('expect-state /device#/batteryPercent 18')
                drive('expect-state /device#/charging true')
                drive('device frontlight 39')
                drive('expect-state /device#/frontlightPercent 39')
                drive('device cover closed')
                drive('expect-state /device#/coverClosed true')
                drive('device cover open')
                drive('device battery 72 unplugged')
                drive('panel hold')
                held_frame = get('frame')
                drive('clock advance 60000')
                drive('expect-state /panel#/status "busy"')
                drive('expect-state /panel#/contentsKnown false')
                for _ in range(8):
                    assert get('frame') == held_frame, 'Pending refresh changed visible pixels'
                drive('device battery 44 charging')
                drive('expect-state /panel#/queued true')
                drive('panel complete')
                drive('expect-state /panel#/status "busy"')
                drive('panel fail')
                drive('expect-state /panel#/status "failed"')
                capture('00-panel-refresh-failed')
                request = urllib.request.Request(f'http://{address}/touch', data=b'x=500&y=500', method='POST')
                try:
                    urllib.request.urlopen(request, timeout=5)
                    raise AssertionError('An uncertain panel accepted a tap')
                except urllib.error.HTTPError as error:
                    assert error.code == 409
                drive('panel retry')
                drive('expect-state /panel#/contentsKnown false')
                drive('panel complete')
                drive('expect-state /panel#/status "idle"')
                drive('expect-state /panel#/contentsKnown true')
                drive('panel auto')
                drive('device battery 72 unplugged')

                drive('expect-state /clock#/monotonicMillis "120000"')
                drive('input touch 0 3 0;0 0 0')
                drive('expect-state /input#/needsResynchronization true')
                drive('expect-state /input#/quiescent false')
                drive('input resync unknown')
                drive('input touch 0 0 0')
                drive('input resync released')
                drive('expect-state /input#/quiescent true')
                capture('01-library')
                drive('tap-id load-sideload')
                if not args.cbr:
                    wait_for('Keep a copy')
                    capture('01-import-preview')
                    drive('tap-id import-confirm')
                    wait_for('Available on this reader')
                    capture('01-import-receipt')
                    drive('tap-id import-open')
                if args.cbr:
                    wait_for('CBR is not supported yet')
                else:
                    wait_for_page(1, 3)
                text = capture('02-opened')
                if args.cbr:
                    assert 'CBR is not supported yet' in text, 'Missing CBR explanation'
                    assert 'CBZ copy' in text, 'Missing recovery action'
                else:
                    if args.colour:
                        before_colour = json.loads(get('simulation'))
                        drive('shot-colour 02-original-colour')
                        assert before_colour == json.loads(get('simulation')), 'Color capture advanced the panel'
                        colour_path = args.output/'cli-shots/02-original-colour.png'
                        with Image.open(colour_path) as picture:
                            assert picture.mode == 'RGB'
                            has_colour = any(r != g or g != b for r, g, b in picture.getdata())
                            assert has_colour == before_colour['profile']['colourPanel'], 'Color profile output mismatch'
                        colour_metadata = json.loads(colour_path.with_suffix('.json').read_text())
                        assert colour_metadata['frame']['format'] == 'rgb24'
                        assert colour_metadata['frame']['view'] == 'ideal'
                        assert 'uncalibrated' in colour_metadata['frame']['colourAppearance']
                    shown = get('frame')
                    drive('lifecycle background')
                    drive('wait-idle')
                    drive('expect-state /simulation#/lifecycle "background"')
                    drive('input gpio 1 194 1')
                    assert get('frame') == shown, 'Background page key reached the app'
                    drive('lifecycle foreground')
                    drive('wait-idle')
                    drive('tasks cancel')
                    drive('expect-state /activity#/connected true')
                    drive('input gpio 4 3 24')
                    drive('input gpio 1 194 1')
                    drive('input gpio 1 194 0')
                    # Letting go of the key must not turn another page.
                    wait_for_page(2, 3)
                    capture('02-page-key-next')
                    drive('input gpio 1 193 1')
                    drive('input gpio 1 193 0')
                    wait_for_page(1, 3)

                    profile = json.loads(get('simulation'))['profile']
                    x, y = profile['width']*9//10, profile['height']//2
                    drive(f'tap-at {x},{y}')
                    wait_for_page(2, 3)
                    capture('03-next')
                    drive(f'tap-at {profile["width"]//10},{y}')
                    wait_for_page(1, 3)
                    capture('04-previous')
                    if args.reader_tools:
                        drive('scenario storage-full')
                        drive(f'tap-at {x},{y}')
                        wait_for('Position not saved')
                        capture('15-position-save-failed')
                        drive('tap-id comic-controls')
                        drive('scenario normal')
                        drive('tap-id comic-save-retry')
                        wait_for('Read')
                        drive('tap-id comic-read')
                        wait_for('Page 2 of 3')
                        assert 'Position not saved' not in capture('16-position-retry-saved')
                        drive(f'tap-at {profile["width"]//10},{y}')
                        wait_for('Page 1 of 3')
                        drive('tap-id comic-controls')
                        capture('05-reading-controls')
                        drive('tap-id comic-jump')
                        capture('06-page-keypad')
                        drive('tap 2')
                        drive('tap Go')
                        wait_for('Page 2 of 3')
                        drive('tap-id comic-controls')
                        drive('tap-id comic-zoom-in')
                        drive('tap-id comic-pan')
                        drive('tap-id comic-down')
                        capture('07-pan')
                        drive('tap-id comic-read')
                        drive('tap-id comic-controls')
                        drive('tap-id comic-pages')
                        capture('08-page-previews')
                        drive('tap-id comic-read')
                        drive('tap-id comic-controls')
                        drive('tap-id comic-options')
                        drive('tap-id comic-direction')
                        capture('09-reading-options')
                        drive('tap-id comic-read')
                        drive(f'tap-at {profile["width"]//10},{y}')
                        wait_for('Page 3 of 3')
                        drive(f'tap-at {x},{y}')
                        wait_for('Page 2 of 3')
                        drive('tap-id comic-controls')
                        drive('tap-id comic-options')
                        drive('tap-id comic-spreads')
                        drive('tap-id comic-rotate')
                        wait_for('Pages 2')
                        capture('10-rtl-spread')
                        drive('tap-id comic-controls')
                        drive('tap-id comic-options')
                        drive('tap-id comic-rotate')
                        wait_for('Page 2 of 3')
                        capture('11-before-restart')
                        # This process group was created above solely for this fixture.
                        # Force exit without orderly SDK shutdown, then reuse its storage.
                        os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=5)
                        address = start()
                        wait_for('Add comic')
                        drive('tap-id kept-' + comic_key)
                        wait_for('Page 2 of 3')
                        capture('12-reopened')
                        drive('tap-id comic-controls')
                        assert '125%' in capture('13-restored-zoom')
                        drive('tap-id comic-options')
                        restored = capture('14-restored-direction')
                        assert 'Right to left' in restored and 'Two-page spreads' in restored
                        drive('tap-id comic-read')
                    drive('tap-id 4294967295')
                    wait_for('Add comic')
                    assert 'On this reader' in capture('05-library-return') or 'Add comic' in get('layout').decode(), 'Back did not return to library'
                (args.output/'result.json').write_text(json.dumps(dict(status='passed', profile=args.profile,
                    scale=args.scale, cbr=args.cbr, colour=args.colour, reader_tools=args.reader_tools, server_setup=args.server_setup, onboarding=args.onboarding, shelf_previews=args.shelf_previews, original_fixture=True), indent=2)+'\n')
            finally:
                if process is not None and process.poll() is None:
                    os.killpg(process.pid, signal.SIGTERM)
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        os.killpg(process.pid, signal.SIGKILL)
                        process.wait(timeout=5)


if __name__ == '__main__':
    main()
