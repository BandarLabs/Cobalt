#!/usr/bin/env python3
"""Build and drive catalog apps in fresh simulators; fail if any app fails."""
import argparse
import json
import os
from pathlib import Path
import re
import shlex
import signal
import socket
import sqlite3
import contextlib
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent


def stop_group(process):
    if process is None:
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError):
        # Already over. A Mac says "not permitted" for a group whose last
        # process has ended and not yet been waited for.
        pass
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()


def seed(app, state, kobo, env, log):
    def run(*args):
        subprocess.run([str(kobo), *args], cwd=ROOT, env=env,
                       stdout=log, stderr=log, timeout=30, check=True)
    if app == 'deck':
        home = str(Path(state) / 'deck-config')
        run('deck', 'init', '--home', home)
        run('deck', 'set', '1', '--label', 'Todo', '--launch', 'todo', '--home', home)
        run('deck', 'set', '2', '--label', 'Example', '--url', 'https://example.com', '--home', home)
        run('deck', 'push', '--sim', '--home', home)
    # Seeding goes through the owner's own commands wherever one exists, so
    # the sweep checks the companion and the app agree on what a push leaves
    # on the reader, not just that the app can read a hand-placed file.
    elif app == 'frame':
        run('frame', 'push', str(ROOT / 'apps/frame/sample-photo.jpg'), '--sim')
    elif app == 'needles':
        run('needles', 'push', str(ROOT / 'apps/needles/fixtures/pattern.md'), '--sim')
    elif app == 'birds':
        shelf = Path(state) / 'cobalt-sim-data' / 'birds'
        shelf.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / 'scripts/fixtures/birds/current.json', shelf / 'current.json')
        shutil.copyfile(ROOT / 'scripts/fixtures/birds/current.png', shelf / 'current.png')
    elif app == 'fieldbook':
        run('fieldbook', 'push', str(ROOT / 'scripts/fixtures/fieldbook/packs.v1'), '--sim')
    elif app == 'vault':
        run('vault', 'push', str(ROOT / 'scripts/fixtures/vault'), '--sim')
    elif app == 'stash':
        run('stash', 'push', str(ROOT / 'scripts/fixtures/stash'), '--sim')
    elif app == 'chat':
        store = Path(state) / 'cobalt-sim-state' / 'chat'
        store.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / 'scripts/fixtures/chat/conversation', store / 'conversation')
    elif app == 'books':
        # The simulator's library folder stands in for the reader's storage.
        # A route for the empty shelf runs with --bare instead.
        library = Path(state) / 'cobalt-sim-data' / 'library'
        library.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / 'apps/calibre-web/fixtures/river.epub', library / 'River.epub')
        seed_stock_library(library)
    elif app == 'parser':
        run('parser', 'push', str(ROOT / 'apps/parser/fixtures/lamplight.z3'), '--sim')
    elif app == 'audiobook':
        # The simulator's library folder stands in for the reader's card:
        # one book as a file, one as a folder of numbered parts, which is
        # how a ripped set of discs arrives.
        shelf = Path(state) / 'cobalt-sim-data' / 'library' / 'Audiobooks'
        parts = shelf / 'Two Tones'
        parts.mkdir(parents=True, exist_ok=True)
        fixtures = ROOT / 'crates/kobo-audio/fixtures'
        shutil.copyfile(fixtures / 'chapters.m4b', shelf / 'The Quiet Shelf.m4b')
        shutil.copyfile(fixtures / 'pcm.wav', parts / '01 - A Low Tone.wav')
        shutil.copyfile(fixtures / 'lossless.flac', parts / '02 - A Higher Tone.flac')
    elif app == 'launcher':
        # A reader whose owner has read the What's new notes. Without this
        # every route opens on the sheet from the day the workspace version
        # is the one the notes are for. A route about the sheet itself runs
        # with --bare, which is a reader that has not read them.
        subprocess.run([sys.executable, str(ROOT / 'scripts/sim-notes-read.py'), state],
                       cwd=ROOT, env=env, stdout=log, stderr=log, timeout=30, check=True)


def write_epub(path, title, author, words):
    """The smallest EPUB a reader accepts: a stored mimetype, a container,
    a package and one chapter."""
    package = (
        '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">'
        f'<dc:title>{title}</dc:title><dc:creator>{author}</dc:creator></metadata>'
        '<manifest><item id="one" href="one.xhtml" media-type="application/xhtml+xml"/></manifest>'
        '<spine><itemref idref="one"/></spine></package>')
    container = (
        '<?xml version="1.0"?><container version="1.0" '
        'xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles>'
        '<rootfile full-path="OEBPS/book.opf" media-type="application/oebps-package+xml"/>'
        '</rootfiles></container>')
    with zipfile.ZipFile(path, 'w') as book:
        book.writestr(zipfile.ZipInfo('mimetype'), 'application/epub+zip',
                      compress_type=zipfile.ZIP_STORED)
        book.writestr('META-INF/container.xml', container, compress_type=zipfile.ZIP_DEFLATED)
        book.writestr('OEBPS/book.opf', package, compress_type=zipfile.ZIP_DEFLATED)
        book.writestr('OEBPS/one.xhtml',
                      f'<html><body><h1>{title}</h1><p>{words}</p></body></html>',
                      compress_type=zipfile.ZIP_DEFLATED)


def seed_stock_library(card):
    """A stock reader's database on the simulated card, as the reader keeps one.

    Books lists Kobo Store titles from it on a shelf of their own: one whose
    file is on the card, kept where the stock reader keeps downloads, and one
    that is in the account but not downloaded. The same table holds store
    recommendations and previews that do not belong on that shelf.
    """
    kobo = card / '.kobo'
    if (kobo / 'KoboReader.sqlite').exists():
        # A kept --state-dir, or a --seed-root that brought its own database.
        return
    kepubs = kobo / 'kepub'
    kepubs.mkdir(parents=True, exist_ok=True)
    kepub = kepubs / '5f1c7e2a-0d3b-4a8e-9c61-7b2d4e8f9a10'
    write_epub(kepub, 'The Lighthouse Keeper', 'A. Keeper',
               'The lamp was lit at dusk, as it had been every night for forty years.')
    with sqlite3.connect(kobo / 'KoboReader.sqlite') as database:
        database.execute(
            'CREATE TABLE content (ContentID TEXT, Title TEXT, MimeType TEXT, '
            'IsDownloaded TEXT, ___FileSize INTEGER, ContentType TEXT, Accessibility INTEGER)')
        database.executemany('INSERT INTO content VALUES (?, ?, ?, ?, ?, ?, ?)', [
            (f'file://{kepub.resolve()}', 'The Lighthouse Keeper',
             'application/x-kobo-epub+zip', 'true', kepub.stat().st_size, '6', 1),
            ('7a866127-8d49-4541-ac08-4a279e0f07cd', 'A Winter Crossing',
             'application/x-kobo-epub+zip', 'false', 0, '6', 1),
            ('suggestion', 'A Store Suggestion', 'application/x-kobo-epub+zip', 'false', 0, '6', 4),
            ('preview', 'A Store Preview', 'application/x-kobo-epub+zip', 'false', 0, '6', 6),
        ])


def route_directive(route):
    """How an extra route asks to be run, from a `# sweep:` first line.

    A route such as an empty first run or a conversation cut short needs a
    different starting state from the app's main route. Saying so in the
    route itself keeps the instruction next to the steps that depend on it,
    where a table in this script would drift from them.
    """
    first = route.read_text().splitlines()[:1]
    match = re.match(r'#\s*sweep:\s*(.*)$', first[0]) if first else None
    options = dict(offline=False, bare=False, seed_root=None, after_main=False, skip=False,
                   articles=False, paired=False, computer=False, new_reader=False, needs=[])
    if match is None:
        return options
    words = shlex.split(match.group(1))
    index = 0
    while index < len(words):
        word = words[index]
        if word == 'offline':
            options['offline'] = True
        # A reader Cobalt was only just put on, which starts at the welcome.
        elif word == 'new-reader':
            options['new_reader'] = True
        elif word == '--bare':
            options['bare'] = True
        elif word == '--seed-root' and index + 1 < len(words):
            options['seed_root'] = ROOT / words[index + 1]
            index += 1
        elif word == 'after-main':
            options['after_main'] = True
        elif word == 'skip':
            options['skip'] = True
        # A site the route reads live, by the address it reads.
        elif word == 'needs' and index + 1 < len(words):
            if not words[index + 1].startswith('https://'):
                raise ValueError(f'{route}: needs takes an https address, not {words[index + 1]!r}')
            options['needs'].append(words[index + 1])
            index += 1
        # Books' Articles shelf: articles on the card, a pairing with a
        # computer that is not there, or a Sidekick helper that is.
        elif word in ('articles', 'paired', 'computer'):
            options[word] = True
        else:
            raise ValueError(f'{route}: unknown sweep directive {word!r}')
        index += 1
    if options['offline'] and options['needs']:
        raise ValueError(f'{route}: an offline route cannot need a live site')
    return options


ARTICLE_PAGES = (
    ('crates/kobo-article/fixtures/synthetic-blog.html', 'https://blog.example.org/rivers'),
    ('crates/kobo-article/fixtures/synthetic-news.html', 'https://news.example.org/harbour'),
    ('crates/kobo-article/fixtures/synthetic-magazine.html', 'https://magazine.example.org/tides'),
)


def free_port():
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        return probe.getsockname()[1]


def seed_articles(state, kobo, env, log):
    """Articles on the simulated card, made the way an owner makes them."""
    folder = Path(state) / 'cobalt-sim-data' / 'library' / 'Articles'
    folder.mkdir(parents=True, exist_ok=True)
    for page, url in ARTICLE_PAGES:
        subprocess.run([str(kobo), 'clip', str(ROOT / page), '--url', url, '--no-pictures',
                        '--out', str(folder)], cwd=ROOT, env=env, stdout=log, stderr=log,
                       timeout=60, check=True)
        # A second apart, so the shelf's newest-first order is the same on
        # every run: the last page clipped is the first row.
        time.sleep(1.1)


def pair_books(state, address):
    folder = Path(state) / 'cobalt-sim-state' / 'books'
    folder.mkdir(parents=True, exist_ok=True)
    (folder / 'computer').write_text(f'{address}|abc234')


def start_computer(state, kobo, env, log):
    """A Sidekick helper on ports of its own, paired with Books, whose
    companion keeps its queue inside this run's state."""
    home = Path(state) / 'sidekick-config'
    helper = kobo.with_name('kobo-sidekickd')
    env.update(KOBO_SIDEKICK_CONFIG_DIR=str(home), KOBO_SIM_TRUST_DIR=str(home / 'trust'),
               KOBO_CONFIG_DIR=str(Path(state) / 'companion-config'),
               KOBO_SIDEKICK_HOOK_PORT=str(free_port()),
               KOBO_SIDEKICK_READER_PORT=str(free_port()), KOBO_COMPANION=str(kobo))
    subprocess.run([str(helper), 'init', '--host', '127.0.0.1'], env=env, stdout=log,
                   stderr=log, timeout=60, check=True)
    code = (home / 'sidekick' / 'pairing').read_text().strip()
    process = subprocess.Popen([str(helper), 'run'], env=env, stdout=log, stderr=log,
                               start_new_session=True)
    port = int(env['KOBO_SIDEKICK_READER_PORT'])
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        with contextlib.suppress(OSError), socket.create_connection(('127.0.0.1', port), 0.2):
            break
        time.sleep(0.1)
    folder = Path(state) / 'cobalt-sim-state' / 'books'
    folder.mkdir(parents=True, exist_ok=True)
    (folder / 'computer').write_text(f'127.0.0.1:{port}|{code}')
    return process


def shard_of(apps, shard):
    """The apps one CI job runs when the sweep is split across several.

    Every route of every app takes most of an hour on one runner, so CI runs
    the sweep as a few jobs at once. `shard` is "K/N": the Kth of N jobs takes
    every Nth app starting at the Kth, which spreads the slow games and readers
    across the jobs instead of handing one job a run of them.
    """
    if shard is None:
        return apps
    match = re.fullmatch(r'(\d+)/(\d+)', shard)
    if match is None:
        raise ValueError(f'--shard must be K/N, not {shard!r}')
    index, count = int(match.group(1)), int(match.group(2))
    if not 1 <= index <= count:
        raise ValueError(f'--shard {shard}: K must be between 1 and N')
    return apps[index - 1::count]


def app_directory(app):
    return next((ROOT / group / app for group in ('apps', 'examples')
                 if (ROOT / group / app).is_dir()), None)


ANSWERED = {}

# What the simulator writes when a site answers a fetch with "too many
# requests" (see kobo-sim's task log line).
RATE_LIMITED = re.compile(r'^task \d+ failed: RateLimited\(', re.MULTILINE)

# What `kobo drive` writes when a wait for the app to settle runs out, with
# the app's own account of the work still open.
UNSETTLED = re.compile(r'app did not become idle within \d+ ms: (\{.*\})')


def reads_a_site(route):
    """Whether the route names a live site it reads on its first line.

    Read from the route itself, so a route is judged the same however it
    came to run: as the main route, after it, beside it, or asked for by
    name.
    """
    if route is None or route.suffix != '.kobo':
        return False
    try:
        return bool(route_directive(route)['needs'])
    except (OSError, ValueError):
        return False


def waited_on_a_site(log):
    """Whether a failed run ran out of time with only a fetch still open.

    A live site that is turning callers away slowly rather than saying so
    leaves the app's request open past the route's patience. Nothing in the
    app is wrong and nothing here can mend it, as with a site that answers
    "too many requests". The app's account has to show that the open work
    can only be a fetch: none sleeping, no callback queued, and fetches the
    only kind of effect it asked for. Any other open work is the app's own
    and stays a failure.
    """
    unsettled = UNSETTLED.findall(log)
    if not unsettled:
        return False
    try:
        state = json.loads(unsettled[-1])
    except ValueError:
        return False
    effects = state.get('effects') or {}
    others = sum(count for kind, count in effects.items() if kind != 'fetch')
    return (state.get('activeWork', 0) > 0 and effects.get('fetch', 0) > 0 and others == 0
            and state.get('sleepingTasks', 0) == 0 and state.get('pendingCallbacks', 0) == 0)


def answering(address, patience=15):
    """Whether a site a route reads live is there to be read.

    A route that browses somebody else's catalog is a check of this code
    only while that catalog is up. When the site is down for maintenance the
    route fails on its first screen, and with it every pull request and the
    release that waits on this sweep, for a reason nothing here can mend.
    So the address is asked first, once a run. An answer of any kind short
    of a server fault counts: a site that refuses this script is still one
    the app can reach.
    """
    if address not in ANSWERED:
        request = urllib.request.Request(address, headers={'User-Agent': 'Mozilla/5.0 (Cobalt simulator sweep)'})
        try:
            with urllib.request.urlopen(request, timeout=patience) as answer:
                ANSWERED[address] = answer.status < 500
        except urllib.error.HTTPError as error:
            ANSWERED[address] = error.code < 500
        except (OSError, urllib.error.URLError):
            ANSWERED[address] = False
    return ANSWERED[address]


def absent(options):
    """The first site the route needs that is not answering, or None."""
    return next((address for address in options['needs'] if not answering(address)), None)


def without(label, route, address):
    """The result for a route left out because a site it reads is down."""
    return dict(app=label, launched=False, status='skipped', route=str(route.relative_to(ROOT)),
                reason=f'{address} is not answering')


def painted(address):
    """Whether the app has put its first screen on the simulated panel.

    Asked of the simulator's layout rather than of the words on screen: a
    screen that is all picture, as Birds is once its art has loaded, has no
    text at all, and waiting for some timed out whenever the art arrived
    before the first look.
    """
    try:
        with urllib.request.urlopen(f'http://{address}/layout', timeout=10) as answer:
            layout = json.loads(answer.read())
    except (OSError, ValueError):
        return False
    return layout.get('paints', 0) > 0 and bool(layout.get('nodes'))


def run_routes(app, kobo, out, environment, timeout):
    """The main route, then every `drive-*.kobo` beside it as it asks."""
    directory = app_directory(app)
    # The main route always starts from the seeded state, so the one thing
    # its first line may select is the network condition.
    main = directory / 'drive.kobo' if directory else None
    down = None
    if main is not None and main.is_file():
        try:
            asked = route_directive(main)
        except ValueError as error:
            return [dict(app=app, launched=False, status='fail', error=str(error))]
        if any(asked[word] for word in ('bare', 'seed_root', 'after_main', 'skip',
                                        'articles', 'paired', 'computer')):
            return [dict(app=app, launched=False, status='fail',
                         error=f'{main}: a main route may only say what it needs')]
        down = absent(asked)
    results = [without(app, main, down) if down else run_app(app, kobo, out, environment, timeout)]
    for route in sorted(directory.glob('drive-*.kobo')) if directory else []:
        label = f'{app}:{route.stem}'
        try:
            options = route_directive(route)
        except ValueError as error:
            results.append(dict(app=label, launched=False, status='fail', error=str(error)))
            continue
        if options['skip']:
            results.append(dict(app=label, launched=False, status='skipped',
                                route=str(route.relative_to(ROOT))))
            continue
        down = absent(options)
        if down:
            results.append(without(label, route, down))
            continue
        if options['after_main']:
            with tempfile.TemporaryDirectory(prefix='cb-', dir='/tmp') as state:
                run_app(app, kobo, out, environment, timeout, state_dir=state,
                        label=f'{label}-main')
                results.append(run_app(app, kobo, out, environment, timeout, bare=True,
                                       route_override=route, state_dir=state, label=label))
            continue
        results.append(run_app(app, kobo, out, environment, timeout, bare=options['bare'],
                               route_override=route, seed_root=options['seed_root'],
                               label=label, books=options))
    return results


def run_app(app, kobo, out, environment, timeout, bare=False, route_override=None,
            seed_root=None, state_dir=None, label=None, books=None):
    label = label or app
    directory = app_directory(app)
    result = dict(app=label, launched=False, status='fail')
    if directory is None:
        return dict(result, error='catalog app has no source directory')
    route = route_override or next((directory / name for name in ('drive.kobo', 'drive.txt')
                                    if (directory / name).is_file()), None)
    result['route'] = (str(route.relative_to(ROOT)) if route and route.is_relative_to(ROOT)
                       else str(route) if route else None)
    process = None
    computer = None
    books = books or {}
    log_path = out / (label.replace(':', '-') + '.log')
    # Short paths are required by Unix sockets, independently of --out length.
    if state_dir is not None:
        kept = Path(state_dir)
        kept.mkdir(parents=True, exist_ok=True)
        context = contextlib.nullcontext(str(kept))
    else:
        context = tempfile.TemporaryDirectory(prefix='cb-', dir='/tmp')
    with context as state, log_path.open('w') as log:
        # The simulator otherwise hands apps the computer's own UTC offset, and
        # a route that names a day would pass in one zone and fail in another.
        env = dict(environment, TMPDIR=state, KOBO_INKLING_DAY='2026-09-01',
                   KOBO_UTC_OFFSET_MINUTES=environment.get('KOBO_UTC_OFFSET_MINUTES', '0'))
        env.pop('KOBO_SIM_DATA', None)
        if route and route.suffix == '.kobo' and route_directive(route)['offline']:
            env['KOBO_SIM_OFFLINE'] = '1'
        if route and route.suffix == '.kobo' and route_directive(route)['new_reader']:
            env['KOBO_SIM_NEW_READER'] = '1'
        if seed_root is not None and Path(seed_root).is_dir():
            shutil.copytree(seed_root, state, dirs_exist_ok=True,
                            ignore=shutil.ignore_patterns('*.sock'))
        if app == 'browser' and route and 'tap-id samples' in route.read_text():
            env['KOBO_BROWSER_SAMPLES'] = '1'
        if app == 'fanshelf':
            env['FANSHELF_DEMO'] = '1'
        if app == 'backgammon':
            # Real dice come from the operating system, so a route that says
            # what was rolled needs the fixture source rather than chance.
            env['KOBO_BACKGAMMON_SEED'] = '7'
        if app == 'draft':
            # The simulator models no Bluetooth unless asked, and puts no
            # keyboard within its reach unless asked for that too.
            env['KOBO_SIM_BACKENDS'] = ('network,battery-read,frontlight-control,wifi-control,'
                                        'cover-sensor,library,bluetooth-control')
            env['KOBO_SIM_KEYBOARD'] = '1'
        if app == 'audiobook':
            # The simulator models no audio or Bluetooth unless asked, and a
            # player with neither is a banner saying so.
            env['KOBO_SIM_BACKENDS'] = ('network,battery-read,frontlight-control,wifi-control,'
                                        'cover-sensor,library,audio,bluetooth-audio,bluetooth-control')
        try:
            if not bare:
                seed(app, state, kobo, env, log)
            if books.get('articles'):
                seed_articles(state, kobo, env, log)
            if books.get('paired'):
                pair_books(state, f'127.0.0.1:{free_port()}')
            if books.get('computer'):
                computer = start_computer(state, kobo, env, log)
            process = subprocess.Popen([str(kobo), 'dev', '127.0.0.1:0'], cwd=directory,
                                       env=env, stdout=log, stderr=log, start_new_session=True)
            deadline = time.monotonic() + timeout
            address = None
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(f'simulator exited with {process.returncode}; see {log_path}')
                ready = re.search(r'Kobo app simulator: http://(127\.0\.0\.1:\d+)', log_path.read_text())
                if ready:
                    address = ready.group(1)
                    if painted(address):
                        result['launched'] = True
                        break
                time.sleep(0.2)
            if not result['launched']:
                raise RuntimeError(f'no first screen within {timeout}s; see {log_path}')
            command = [str(kobo), 'drive', '--address', address, '--ideal', '--shots',
                       str(out / (label.replace(':', '-') + '-shots'))]
            command += ['--script', str(route)] if route else ['--step', 'dump']
            driven = subprocess.run(command, cwd=ROOT, env=env, stdout=log, stderr=log, timeout=timeout)
            result['exit_code'] = driven.returncode
            result['status'] = 'pass' if driven.returncode == 0 else 'fail'
            # A live site that answered "too many requests" during the route
            # turned it away for a reason nothing here can mend, as a site
            # that is down does (see `answering`). Such a run checked nothing,
            # so it is reported by name as not run rather than as a failure
            # that every pull request and the release waiting on this sweep
            # would inherit. Only a run that failed: a route that passed in
            # spite of a refusal still passed.
            told = log_path.read_text(errors='replace') if driven.returncode != 0 else ''
            if told and RATE_LIMITED.search(told):
                result['status'] = 'skipped'
                result['reason'] = 'a site it reads was refusing requests as too many'
            # Only a route that names the sites it reads: elsewhere an open
            # fetch is as likely the app's own.
            elif told and reads_a_site(route) and waited_on_a_site(told):
                result['status'] = 'skipped'
                result['reason'] = 'a site it reads was too slow to answer'
        except (OSError, RuntimeError, subprocess.SubprocessError) as error:
            result['error'] = str(error)
        finally:
            stop_group(process)
            stop_group(computer)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('apps', nargs='*', help='catalog IDs; default: all apps')
    parser.add_argument('--out', type=Path, default=ROOT / 'target/sim-check')
    parser.add_argument('--timeout', type=int, default=300)
    # scripts/e2e/run.py seeds through the real companion commands and then
    # asks for no default seed under this longer name.
    parser.add_argument('--bare', '--skip-default-seed', action='store_true',
                        help='skip seeding, for first-run scenarios')
    parser.add_argument('--seed-root', type=Path,
                        help='copy this prepared simulator state into the fresh simulator')
    parser.add_argument('--state-dir', type=Path,
                        help='keep simulator state here instead of deleting it after the run')
    parser.add_argument('--route', type=Path,
                        help='drive script to run instead of the app default')
    parser.add_argument('--shard', metavar='K/N',
                        help='run only the Kth of N even slices of the apps, for parallel CI jobs')
    parser.add_argument('--all-routes', action='store_true',
                        help='also run every drive-*.kobo, as its "# sweep:" first line asks')
    args = parser.parse_args()
    if args.route is not None:
        args.route = args.route.resolve()
    if args.timeout < 1:
        parser.error('--timeout must be positive')
    registry = json.loads(subprocess.check_output([
        'node', '--input-type=module', '-e',
        'import { collectRegistry } from "./tools/app-registry.mjs"; console.log(JSON.stringify(collectRegistry()));'
    ], cwd=ROOT, text=True))
    catalog = [app['id'] for app in registry['apps']]
    # Books, Store, Launcher, Settings and the other built-ins ship with the
    # runtime rather than the Store, so the registry does not list them. They
    # are checked when named, which is how their committed routes get run.
    built_ins = sorted(path.name for path in (ROOT / 'examples').iterdir()
                       if (path / 'Cargo.toml').is_file() and path.name not in catalog)
    unknown = set(args.apps) - set(catalog) - set(built_ins)
    if unknown:
        parser.error('unknown apps: ' + ', '.join(sorted(unknown)))
    try:
        apps = shard_of(list(dict.fromkeys(args.apps or catalog)), args.shard)
    except ValueError as error:
        parser.error(str(error))
    out = args.out.resolve()
    if out in ROOT.parents:
        parser.error('--out must not contain the repository')
    tracked = subprocess.check_output(['git', 'ls-files', '--', str(out)], cwd=ROOT, text=True) if out.is_relative_to(ROOT) else ''
    if tracked.strip():
        parser.error('--out must not contain tracked files')
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ)
    target = Path(env.get('CARGO_TARGET_DIR', str(ROOT / 'target'))).resolve()
    env['CARGO_TARGET_DIR'] = str(target)
    # The helper answers Sync on Books' Articles shelf in the routes that
    # bring a computer along.
    subprocess.run(['cargo', 'build', '--locked', '-p', 'kobo-cli', '-p', 'kobo-sidekickd'],
                   cwd=ROOT, env=env, check=True)
    kobo = target / 'debug/kobo'
    report = {
        'source_sha': subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip(),
        'dirty': bool(subprocess.check_output(['git', 'status', '--porcelain'], cwd=ROOT, text=True).strip()),
        'results': [],
    }
    if args.all_routes and (args.route or args.bare or args.seed_root or args.state_dir):
        parser.error('--all-routes chooses each route\'s state itself')
    for app in apps:
        if args.all_routes:
            results = run_routes(app, kobo, out, env, args.timeout)
        else:
            results = [run_app(app, kobo, out, env, args.timeout,
                               bare=args.bare, route_override=args.route,
                               seed_root=args.seed_root, state_dir=args.state_dir)]
        for result in results:
            report['results'].append(result)
            (out / 'results.json').write_text(json.dumps(report, indent=2) + '\n')
            print(json.dumps(result), flush=True)
    runs = [r for r in report['results'] if r['status'] != 'skipped']
    failed = [r['app'] for r in runs if r['status'] != 'pass']
    routes = sum(r.get('route') is not None for r in runs)
    print(f"{len(runs) - len(failed)}/{len(runs)} runs passed across {len(apps)} apps; "
          f"{routes} committed routes; report: {out / 'results.json'}")
    # Said last and by name, so a route that was not run is never mistaken
    # for one that passed.
    for result in report['results']:
        if result.get('reason'):
            print(f"not run: {result['app']} ({result['reason']})")
    return 1 if failed else 0


if __name__ == '__main__':
    def interrupted(_signum, _frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, interrupted)
    raise SystemExit(main())
