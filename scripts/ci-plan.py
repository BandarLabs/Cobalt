#!/usr/bin/env python3
"""Decide what one CI run checks, and print why.

A pull request used to run every suite whatever it changed, and the
workspace's tests alone took most of an hour, so a one-line change to one
app waited as long as a change to the runtime every app is built on. This
reads the files a pull request changes, finds the workspace packages they
belong to or are read by, adds every package that depends on those, and
narrows each job to that set.

Narrowing is only safe because something else checks everything before a
change reaches beta. A merge group, a push to a channel branch and a tag are
always planned in full, and so is a pull request into beta while beta has no
merge queue to run that full check before the merge. Anything this cannot
place, it plans in full too: a file it does not recognise is a reason to
check more, never less.
"""
import argparse
import json
import math
import os
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parent.parent

# Each of these is read by every build, or decides how the checks run, so
# none of them can be traced to the packages it affects.
FULL_RUN_FILES = {
    'Cargo.lock',
    'Cargo.toml',
    'rust-toolchain.toml',
    'clippy.toml',
    'rustfmt.toml',
    '.node-version',
    '.gitattributes',
    '.github/workflows/ci.yml',
    'scripts/ci-plan.py',
}
FULL_RUN_PREFIXES = ('.cargo/', '.config/', '.github/actions/')

# Files the host job's own first steps check on every run (formatting, the
# installer, the Node tests and the generated pages), and which no other job
# reads. A change confined to these needs nothing more than those steps.
PRELUDE_ONLY_PREFIXES = (
    'docs/',
    'guides/',
    'licenses/',
    'templates/',
    'tools/',
    '.github/ISSUE_TEMPLATE/',
    '.github/PULL_REQUEST_TEMPLATE',
)
PRELUDE_ONLY_FILES = {
    'install.sh',
    'LICENSE',
    '.gitignore',
    '.github/CODEOWNERS',
    '.github/dependabot.yml',
}

# The other workflows run themselves when they change; release-train-policy
# answers the `route` check on every pull request whatever it changes.
OTHER_WORKFLOW = re.compile(r'^\.github/workflows/(?!ci\.yml$)[^/]+\.ya?ml$')

# Scripts and tools that particular jobs run, beyond the prelude.
SIMULATOR_PREFIXES = ('scripts/',)
REGISTRY_FILES = {
    'apps/catalog.json',
    'tools/app-registry.mjs',
    'tools/collect-app-registry.mjs',
    'tools/check-app-versions.mjs',
    'tools/app-catalog-channel.mjs',
}
RELEASE_BUILD_FILES = {'tools/build-bundled-doctor.sh', 'tools/build-host-release.sh'}
MAC_APP_PREFIXES = ('desktop/',)
MAC_APP_FILES = {'tools/build-macos-shell.sh'}
ADVISORY_FILES = {
    'fuzz/Cargo.lock',
    'crates/kobo-flashcards-import/Cargo.lock',
    'tools/advisory-db-fallback.mjs',
    'tools/advisory-db-fallback.json',
}
# The fuzz targets build only in fuzz.yml, which runs on its own schedule.
FUZZ_PREFIX = 'fuzz/'
IMPORTER_PREFIX = 'crates/kobo-flashcards-import/'

# The catalog crate's build script reads every app's manifest, so an app's
# manifest is an input of the catalog and of what is built from it. That is
# data the catalog's own tests and its dependents' tests check; it changes no
# code, so on its own it does not re-drive every app through the simulator or
# rebuild the release binaries, as a change to their code does. Almost every
# app change bumps its manifest's version, which would otherwise do both.
APP_MANIFEST = re.compile(r'^(apps|examples)/[^/]+/cobalt-app\.json$')
CATALOG_PACKAGE = 'kobo-catalog'

# The suites device-emulated runs under qemu-arm.
DEVICE_PACKAGES = ('kobo-abi', 'kobo-hal', 'kobod', 'kobo-tap', 'kobo-guard',
                   'kobo-handoff', 'kobo-smoke')
# What host-release-build compiles, the doctor through the script that
# bundles it into kobo.
RELEASE_PACKAGES = ('kobo-cli', 'kobo-sidekickd', 'kobo-doctor')
# What the simulator sweep drives every app with. A change to either, or to
# anything either is built from, can change how any app's route plays.
SIMULATOR_PACKAGES = ('kobo-cli', 'kobo-sidekickd')
# The runtime the device build links to prove its C dependencies resolve.
RUNTIME_PACKAGE = 'kobod'
# app-check runs through kobo-cli. When only kobo-cli changed, one app shows
# the check still builds a package; which app does not matter.
APP_CHECK_DRIVER = 'kobo-cli'

RELEASE_PLATFORMS = [
    dict(platform='macos-x86_64', runner='macos-15-intel', target='x86_64-apple-darwin', cc=''),
    dict(platform='macos-arm64', runner='macos-15', target='aarch64-apple-darwin', cc=''),
    dict(platform='linux-x86_64', runner='ubuntu-22.04', target='x86_64-unknown-linux-musl',
         cc='musl-gcc'),
    dict(platform='linux-arm64', runner='ubuntu-22.04-arm', target='aarch64-unknown-linux-musl',
         cc='musl-gcc'),
]
# A pull request builds the release binaries on one Mac and one Linux runner;
# the other two differ from these only in processor, and the full run that
# every change meets before beta builds all four.
PULL_REQUEST_RELEASE_PLATFORMS = ('macos-arm64', 'linux-x86_64')

# The long sweeps are split across parallel jobs, a full run's and a pull
# request's alike: a change to the SDK reaches every app, and one job driving
# all of them ran into its half-hour limit. A simulator slice aims at about
# ten minutes of recorded route time, an app-check slice at about seventeen
# apps, and neither sweep is split more ways than these.
SIMULATOR_SHARDS = 5
SIMULATOR_SHARD_SECONDS = 600
APP_CHECK_SHARDS = 3
APP_CHECK_SHARD_PACKAGES = 17

# A string literal holding a parent step names a file outside the source
# file's own directory, by include_str!/include_bytes! or at run time.
PARENT_PATH = re.compile(r'"(/?(?:\.\./)+[^"\s{}]*)"')


class Workspace:
    """The workspace's packages, where they live and what each depends on."""

    def __init__(self, packages):
        # packages: name -> dict(dir=repo-relative directory, deps=set of names)
        self.packages = packages
        self.dependents = {name: set() for name in packages}
        for name, package in packages.items():
            for dependency in package['deps']:
                if dependency in self.dependents:
                    self.dependents[dependency].add(name)
        # Deepest directory first, so a package nested in another's
        # directory claims its own files.
        self.by_directory = sorted(((package['dir'], name) for name, package in packages.items()),
                                   key=lambda entry: -len(entry[0]))

    @classmethod
    def from_metadata(cls, metadata, root):
        root = Path(root).resolve()
        by_manifest = {}
        for package in metadata['packages']:
            directory = Path(package['manifest_path']).resolve().parent
            by_manifest[directory] = package['name']
        packages = {}
        for package in metadata['packages']:
            directory = Path(package['manifest_path']).resolve().parent
            deps = set()
            for dependency in package['dependencies']:
                if dependency.get('path'):
                    named = by_manifest.get(Path(dependency['path']).resolve())
                    if named:
                        deps.add(named)
            packages[package['name']] = dict(dir=directory.relative_to(root).as_posix(),
                                             deps=deps)
        return cls(packages)

    def owner(self, path):
        for directory, name in self.by_directory:
            if path.startswith(directory + '/'):
                return name
        return None

    def with_dependents(self, names):
        seen = set(names)
        queue = list(names)
        while queue:
            for dependent in self.dependents.get(queue.pop(), ()):
                if dependent not in seen:
                    seen.add(dependent)
                    queue.append(dependent)
        return seen


def referenced_inputs(root, workspace):
    """Paths outside a package's directory that its sources name.

    A test that reads `../../docs/quality/...`, or an include_bytes! of a
    font under another crate, makes that file one of the package's inputs
    although it is not in the package's directory. Every string literal with
    a parent step is resolved against both the source file's directory and
    the package's own, and whichever lands inside the repository is kept.
    Keeping both over-approximates, which only ever means testing more.
    """
    root = Path(root).resolve()
    inputs = []
    for name, package in workspace.packages.items():
        directory = root / package['dir']
        for source in directory.rglob('*.rs'):
            if 'target' in source.relative_to(directory).parts:
                continue
            try:
                text = source.read_text(errors='replace')
            except OSError:
                continue
            for literal in PARENT_PATH.findall(text):
                relative = literal.lstrip('/')
                for base in (source.parent, directory):
                    resolved = Path(os.path.normpath(base / relative))
                    try:
                        inside = resolved.relative_to(root).as_posix()
                    except ValueError:
                        continue
                    # The workspace root, or a whole group of packages, is a
                    # path a build is given to find its way around, not an
                    # input; every file under it would otherwise be one.
                    if inside in ('.', 'crates', 'apps', 'examples', 'tools'):
                        continue
                    inputs.append((inside, name))
    return sorted(set(inputs))


def read_registry(root):
    """The Store apps CI checks, as (catalog id, package, directory)."""
    output = subprocess.check_output([
        'node', '--input-type=module', '-e',
        'import { collectRegistry } from "./tools/app-registry.mjs";'
        ' console.log(JSON.stringify(collectRegistry()));'
    ], cwd=root, text=True)
    return [dict(id=app['id'], package=app['package']) for app in json.loads(output)['apps']]


def importer_dependencies(root):
    manifest = tomllib.loads((Path(root) / IMPORTER_PREFIX / 'Cargo.toml').read_text())
    return {name for name, spec in manifest.get('dependencies', {}).items()
            if isinstance(spec, dict) and 'path' in spec}


def balance(items, weights, count):
    """Split items into at most `count` lists of about equal total weight.

    Longest first, each onto the lightest list so far. Items with no recorded
    weight count as the typical one, so a new app lands somewhere sensible.
    """
    if not items:
        return []
    known = sorted(weights.get(item) for item in items if item in weights)
    typical = known[len(known) // 2] if known else 1
    shards = [dict(weight=0, items=[]) for _ in range(min(count, len(items)))]
    for item in sorted(items, key=lambda item: (-weights.get(item, typical), item)):
        lightest = min(shards, key=lambda shard: shard['weight'])
        lightest['items'].append(item)
        lightest['weight'] += weights.get(item, typical)
    return [sorted(shard['items']) for shard in shards]


def simulator_shards(apps, sim_seconds):
    if not apps:
        return []
    known = sorted(sim_seconds[app] for app in apps if app in sim_seconds)
    # With nothing recorded, an app counts as a minute, about the median.
    typical = known[len(known) // 2] if known else 60
    total = sum(sim_seconds.get(app, typical) for app in apps)
    count = min(SIMULATOR_SHARDS, max(1, math.ceil(total / SIMULATOR_SHARD_SECONDS)))
    return [' '.join(shard) for shard in balance(apps, sim_seconds, count)]


def app_check_shards(packages):
    count = min(APP_CHECK_SHARDS, max(1, math.ceil(len(packages) / APP_CHECK_SHARD_PACKAGES)))
    return [' '.join(shard) for shard in balance(packages, {}, count)]


def plan_full(reason, workspace, registry, sim_seconds):
    apps = [app['id'] for app in registry]
    packages = [app['package'] for app in registry]
    return dict(
        mode='full',
        reason=reason,
        rust=True,
        packages=[],
        device_check=True,
        runtime_link=True,
        device_emulated=True,
        app_check=app_check_shards(packages),
        simulator=simulator_shards(apps, sim_seconds),
        importer=True,
        advisories=True,
        release=[dict(entry, cargo=True, mac_app=entry['runner'].startswith('macos'))
                 for entry in RELEASE_PLATFORMS],
        why=[],
    )


def plan_scoped(changed, workspace, inputs, registry, importer_deps, sim_seconds=None):
    sim_seconds = sim_seconds or {}
    """What a pull request changing `changed` has to check, and why."""
    why = []
    touched = set()
    # Packages reached only as readers of an app manifest; see APP_MANIFEST.
    catalog_data = set()
    sim_all = registry_changed = release_files = mac_app = advisories = importer = False

    for path in changed:
        owner = workspace.owner(path)
        readers = {name for prefix, name in inputs
                   if path == prefix or path.startswith(prefix + '/')}
        if path in FULL_RUN_FILES or path.startswith(FULL_RUN_PREFIXES):
            return None, f'{path} is read by every build or decides how CI runs'
        if APP_MANIFEST.match(path):
            catalog_data.add(CATALOG_PACKAGE)
            readers.add(CATALOG_PACKAGE)
        if owner or readers:
            found = sorted(({owner} if owner else set()) | readers)
            touched.update(({owner} if owner else set()) | (readers - {CATALOG_PACKAGE}))
            why.append(f'`{path}`: {", ".join(found)}')
            continue
        if path.startswith(IMPORTER_PREFIX):
            importer = True
            advisories = advisories or path in ADVISORY_FILES
            why.append(f'`{path}`: the standalone Flashcards importer')
            continue
        if path in ADVISORY_FILES:
            advisories = True
            why.append(f'`{path}`: the dependency audit')
            continue
        if path.startswith(FUZZ_PREFIX):
            why.append(f'`{path}`: built by the fuzz workflow, not here')
            continue
        if path in REGISTRY_FILES:
            registry_changed = sim_all = True
            why.append(f'`{path}`: every Store app\'s registry entry')
            continue
        if path in RELEASE_BUILD_FILES:
            release_files = True
            why.append(f'`{path}`: the release builds')
            continue
        if path.startswith(MAC_APP_PREFIXES) or path in MAC_APP_FILES:
            mac_app = True
            why.append(f'`{path}`: the Mac app')
            continue
        if path.startswith(SIMULATOR_PREFIXES):
            sim_all = True
            why.append(f'`{path}`: the simulator sweep')
            continue
        if OTHER_WORKFLOW.match(path):
            why.append(f'`{path}`: another workflow, which runs itself')
            continue
        if (path.startswith(PRELUDE_ONLY_PREFIXES) or path in PRELUDE_ONLY_FILES
                or ('/' not in path and path.endswith('.md'))):
            why.append(f'`{path}`: checked by the host job\'s first steps')
            continue
        return None, f'{path} is not a file this plan knows how to place'

    # `code` is what a change to source reaches; `affected` adds what reads
    # a changed app manifest as data. Tests cover both; the simulator's
    # harness and the release builds follow code alone.
    code = workspace.with_dependents(touched)
    affected = code | workspace.with_dependents(catalog_data - touched)
    in_registry = [app for app in registry if app['package'] in code]
    app_check = [app['package'] for app in in_registry]
    if registry_changed:
        app_check = [app['package'] for app in registry]
    elif not app_check and APP_CHECK_DRIVER in code and registry:
        app_check = [registry[0]['package']]
    harness = bool(code & set(SIMULATOR_PACKAGES))
    simulator = [app['id'] for app in (registry if sim_all or harness else in_registry)]
    release_cargo = release_files or bool(code & set(RELEASE_PACKAGES))
    release = []
    for entry in RELEASE_PLATFORMS:
        if entry['platform'] not in PULL_REQUEST_RELEASE_PLATFORMS:
            continue
        mac = entry['runner'].startswith('macos')
        if release_cargo or (mac_app and mac):
            release.append(dict(entry, cargo=release_cargo, mac_app=mac_app and mac))
    plan = dict(
        mode='scoped',
        reason='a pull request checks what its changes can affect',
        rust=bool(affected),
        packages=sorted(affected),
        device_check=bool(affected),
        runtime_link=RUNTIME_PACKAGE in affected,
        device_emulated=bool(affected & set(DEVICE_PACKAGES)),
        app_check=app_check_shards(app_check),
        simulator=simulator_shards(simulator, sim_seconds),
        importer=importer or bool(affected & importer_deps),
        advisories=advisories,
        release=release,
        why=why,
    )
    return plan, None


def scope_allowed(event, base_ref, queue):
    """Whether this run may check less than everything, and if not, why."""
    if event != 'pull_request':
        return False, f'a {event} run checks everything'
    if base_ref == 'main':
        return False, 'a pull request into main checks everything'
    if base_ref == 'beta' and queue != 'on':
        return False, ('beta has no merge queue to check everything before the merge, '
                       'so its pull requests do')
    return True, None


def summary(plan, changed):
    lines = [f"### CI plan: {plan['mode']}", '', plan['reason'] + '.', '']
    if plan['mode'] == 'scoped':
        lines.append(f'{len(changed)} changed files.')
        lines.append('')
        packages = plan['packages']
        lines.append('- Rust packages tested: ' + (', '.join(packages) if packages else 'none'))
    else:
        lines.append('- Rust packages tested: the whole workspace')
    lines.append(f"- Device emulation: {'yes' if plan['device_emulated'] else 'no'}")
    apps = sum(len(shard.split()) for shard in plan['app_check'])
    lines.append(f'- Store apps built for the device: {apps}')
    sims = sum(len(shard.split()) for shard in plan['simulator'])
    lines.append(f'- Apps driven in the simulator: {sims}'
                 + (f" ({', '.join(plan['simulator'])})" if 0 < sims <= 12 else ''))
    lines.append('- Release builds: ' + (', '.join(
        entry['platform'] + ('' if entry['cargo'] else ' (Mac app only)')
        for entry in plan['release']) or 'none'))
    lines.append(f"- Flashcards importer: {'yes' if plan['importer'] else 'no'}")
    lines.append(f"- Dependency audit: {'yes' if plan['advisories'] else 'no'}")
    if plan['why']:
        lines += ['', '<details><summary>Why each file was placed where it was</summary>', '']
        lines += [f'- {line}' for line in plan['why']]
        lines += ['', '</details>']
    return '\n'.join(lines) + '\n'


def changed_files(root, base):
    output = subprocess.check_output(['git', 'diff', '--name-only', '--no-renames', base, 'HEAD'],
                                     cwd=root, text=True)
    return [line for line in output.splitlines() if line]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--event', required=True)
    parser.add_argument('--base-ref', default='')
    parser.add_argument('--base-sha', default='',
                        help='the commit the pull request is compared with')
    parser.add_argument('--merge-queue', choices=('on', 'off', 'unknown'), default='unknown')
    parser.add_argument('--changed', type=Path,
                        help='a file listing the changed paths, instead of asking git')
    args = parser.parse_args(argv)

    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--no-deps', '--format-version', '1', '--locked'],
        cwd=ROOT, text=True))
    workspace = Workspace.from_metadata(metadata, ROOT)
    registry = read_registry(ROOT)
    sim_seconds = json.loads((ROOT / 'scripts/ci-sim-seconds.json').read_text())

    allowed, reason = scope_allowed(args.event, args.base_ref, args.merge_queue)
    changed = []
    plan = None
    if allowed:
        try:
            changed = (args.changed.read_text().split() if args.changed
                       else changed_files(ROOT, args.base_sha))
        except (OSError, subprocess.CalledProcessError) as error:
            reason = f'the changed files could not be listed ({error})'
        else:
            plan, reason = plan_scoped(changed, workspace, referenced_inputs(ROOT, workspace),
                                       registry, importer_dependencies(ROOT), sim_seconds)
    if plan is None:
        plan = plan_full(reason, workspace, registry, sim_seconds)

    text = summary(plan, changed)
    print(text)
    print(json.dumps(plan, indent=2))
    if 'GITHUB_STEP_SUMMARY' in os.environ:
        with open(os.environ['GITHUB_STEP_SUMMARY'], 'a') as handle:
            handle.write(text)
    if 'GITHUB_OUTPUT' in os.environ:
        test_args = (' '.join(f'-p {name}' for name in plan['packages'])
                     if plan['mode'] == 'scoped' else '--workspace')
        outputs = dict(
            mode=plan['mode'],
            rust=json.dumps(plan['rust']),
            test_args=test_args,
            device_check=json.dumps(plan['device_check']),
            runtime_link=json.dumps(plan['runtime_link']),
            device_emulated=json.dumps(plan['device_emulated']),
            app_check=json.dumps(plan['app_check']),
            simulator=json.dumps(plan['simulator']),
            importer=json.dumps(plan['importer']),
            advisories=json.dumps(plan['advisories']),
            release=json.dumps(plan['release']),
        )
        with open(os.environ['GITHUB_OUTPUT'], 'a') as handle:
            for key, value in outputs.items():
                handle.write(f'{key}={value}\n')
    return 0


if __name__ == '__main__':
    sys.exit(main())
