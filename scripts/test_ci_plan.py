"""The CI plan must never check less than a change can affect."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location('ci_plan', Path(__file__).with_name('ci-plan.py'))
ci_plan = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(ci_plan)


def package(directory, *deps):
    return dict(dir=directory, deps=set(deps))


# A small workspace shaped like the real one: an SDK every app builds on, two
# Store apps, the device runtime, the catalog every app's manifest feeds, and
# the companion that drives the simulator and is built for release.
WORKSPACE = ci_plan.Workspace({
    'kobo-abi': package('crates/kobo-abi'),
    'kobo-ui': package('crates/kobo-ui'),
    'kobo-sdk': package('crates/kobo-sdk', 'kobo-abi', 'kobo-ui'),
    'kobo-catalog': package('crates/kobo-catalog'),
    'kobo-sim': package('crates/kobo-sim', 'kobo-sdk', 'kobo-catalog'),
    'kobo-cli': package('crates/kobo-cli', 'kobo-sim', 'kobo-catalog'),
    'kobo-sidekickd': package('crates/kobo-sidekickd'),
    'kobo-doctor': package('crates/kobo-doctor', 'kobo-abi'),
    'kobod': package('crates/kobod', 'kobo-abi'),
    'kobo-doc': package('crates/kobo-doc'),
    'kobo-birds': package('apps/birds', 'kobo-sdk'),
    'kobo-verses': package('apps/verses', 'kobo-sdk', 'kobo-doc'),
    'kobo-launcher': package('examples/launcher', 'kobo-sdk'),
})
REGISTRY = [dict(id='birds', package='kobo-birds'), dict(id='verses', package='kobo-verses')]
INPUTS = [('licenses/WALLPAPERS.md', 'kobo-ui'), ('tools/protocol-minimums.json', 'kobo-sdk')]


def scoped(*changed, importer_deps=frozenset({'kobo-doc'})):
    return ci_plan.plan_scoped(list(changed), WORKSPACE, INPUTS, REGISTRY, set(importer_deps))


class ScopeTests(unittest.TestCase):
    def test_only_a_pull_request_into_a_branch_with_a_full_check_before_beta_is_narrowed(self):
        self.assertEqual(ci_plan.scope_allowed('pull_request', 'beta', 'on'), (True, None))
        self.assertEqual(ci_plan.scope_allowed('pull_request', 'feature/x', 'unknown'), (True, None))
        for event, base, queue in (('pull_request', 'beta', 'off'),
                                   ('pull_request', 'beta', 'unknown'),
                                   ('pull_request', 'main', 'on'),
                                   ('merge_group', '', 'on'),
                                   ('push', '', 'on'),
                                   ('workflow_dispatch', '', 'on')):
            allowed, reason = ci_plan.scope_allowed(event, base, queue)
            self.assertFalse(allowed, (event, base, queue))
            self.assertTrue(reason)


class PlanTests(unittest.TestCase):
    def test_a_change_to_one_app_checks_that_app_alone(self):
        plan, reason = scoped('apps/birds/src/main.rs')
        self.assertIsNone(reason)
        self.assertEqual(plan['packages'], ['kobo-birds'])
        self.assertEqual(plan['app_check'], ['kobo-birds'])
        self.assertEqual(plan['simulator'], ['birds'])
        self.assertEqual(plan['release'], [])
        self.assertFalse(plan['device_emulated'] or plan['runtime_link'] or plan['importer'])

    def test_a_shared_crate_reaches_every_package_built_on_it(self):
        plan, _ = scoped('crates/kobo-ui/src/lib.rs')
        self.assertEqual(set(plan['packages']), {
            'kobo-ui', 'kobo-sdk', 'kobo-sim', 'kobo-cli', 'kobo-birds', 'kobo-verses',
            'kobo-launcher'})
        self.assertEqual(plan['app_check'], ['kobo-birds kobo-verses'])
        # kobo-cli drives the simulator, so every app's route is played again.
        self.assertEqual(plan['simulator'], ['birds verses'])
        self.assertEqual([entry['platform'] for entry in plan['release']],
                         list(ci_plan.PULL_REQUEST_RELEASE_PLATFORMS))

    def test_a_file_another_package_reads_counts_as_that_package_changing(self):
        plan, _ = scoped('licenses/WALLPAPERS.md')
        self.assertIn('kobo-ui', plan['packages'])
        self.assertIn('kobo-birds', plan['packages'])
        plan, _ = scoped('tools/protocol-minimums.json')
        self.assertIn('kobo-sdk', plan['packages'])

    def test_an_app_manifest_tests_the_catalog_without_driving_every_app(self):
        plan, _ = scoped('apps/birds/cobalt-app.json')
        self.assertEqual(set(plan['packages']),
                         {'kobo-birds', 'kobo-catalog', 'kobo-sim', 'kobo-cli'})
        self.assertEqual(plan['simulator'], ['birds'])
        self.assertEqual(plan['release'], [])

    def test_the_runtime_brings_the_device_suites_and_its_link(self):
        plan, _ = scoped('crates/kobod/src/main.rs')
        self.assertTrue(plan['device_emulated'] and plan['runtime_link'])
        self.assertEqual(plan['simulator'], [])

    def test_a_change_only_kobo_cli_sees_still_builds_one_app_through_app_check(self):
        plan, _ = scoped('crates/kobo-cli/src/main.rs')
        self.assertEqual(plan['app_check'], ['kobo-birds'])
        self.assertEqual(plan['simulator'], ['birds verses'])

    def test_documentation_needs_only_the_host_jobs_first_steps(self):
        plan, reason = scoped('docs/index.html', 'README.md', 'guides/x.html', 'tools/x.test.mjs')
        self.assertIsNone(reason)
        self.assertFalse(plan['rust'])
        self.assertEqual((plan['app_check'], plan['simulator'], plan['release']), ([], [], []))
        self.assertFalse(plan['advisories'] or plan['importer'] or plan['device_emulated'])

    def test_the_mac_app_runs_on_a_mac_without_the_rust_release_build(self):
        plan, _ = scoped('desktop/macos/Sources/App.swift')
        self.assertFalse(plan['rust'])
        self.assertEqual([(entry['platform'], entry['cargo'], entry['mac_app'])
                          for entry in plan['release']], [('macos-arm64', False, True)])

    def test_registry_tools_check_every_app(self):
        plan, _ = scoped('tools/app-registry.mjs')
        self.assertEqual(plan['app_check'], ['kobo-birds kobo-verses'])
        self.assertEqual(plan['simulator'], ['birds verses'])

    def test_the_importer_follows_its_own_files_and_the_crates_it_takes_by_path(self):
        self.assertTrue(scoped('crates/kobo-flashcards-import/src/lib.rs')[0]['importer'])
        self.assertTrue(scoped('crates/kobo-doc/src/lib.rs')[0]['importer'])
        plan, _ = scoped('crates/kobo-flashcards-import/Cargo.lock')
        self.assertTrue(plan['importer'] and plan['advisories'])

    def test_lockfiles_toolchain_and_ci_itself_plan_in_full(self):
        for path in ('Cargo.lock', 'Cargo.toml', 'rust-toolchain.toml', '.cargo/config.toml',
                     '.github/workflows/ci.yml', 'scripts/ci-plan.py', '.config/nextest.toml',
                     '.github/actions/device-cc/action.yml'):
            plan, reason = scoped('apps/birds/src/main.rs', path)
            self.assertIsNone(plan, path)
            self.assertIn(path, reason)

    def test_a_file_the_plan_cannot_place_plans_in_full(self):
        for path in ('assets/new-wallpaper.png', 'third_party/x/y.c', 'extensions/new/a.js',
                     'apps/stray.txt', 'unknown-top-level-file'):
            plan, reason = scoped(path)
            self.assertIsNone(plan, path)
            self.assertIn(path, reason)

    def test_other_workflows_and_the_fuzz_targets_add_nothing_here(self):
        plan, _ = scoped('.github/workflows/pages.yml', 'fuzz/fuzz_targets/json_parse.rs')
        self.assertFalse(plan['rust'])
        self.assertFalse(plan['advisories'])

    def test_a_full_plan_checks_everything_and_splits_the_long_sweeps(self):
        plan = ci_plan.plan_full('because', WORKSPACE, REGISTRY, {'birds': 5})
        self.assertEqual(plan['mode'], 'full')
        self.assertEqual(plan['packages'], [])
        self.assertTrue(all(plan[key] for key in (
            'rust', 'device_check', 'runtime_link', 'device_emulated', 'importer', 'advisories')))
        self.assertEqual(sorted(' '.join(plan['app_check']).split()), ['kobo-birds', 'kobo-verses'])
        self.assertEqual(sorted(' '.join(plan['simulator']).split()), ['birds', 'verses'])
        self.assertEqual(len(plan['release']), len(ci_plan.RELEASE_PLATFORMS))
        self.assertTrue(all(entry['cargo'] for entry in plan['release']))


class ShardTests(unittest.TestCase):
    def test_a_pull_request_reaching_many_apps_splits_its_sweeps_like_a_full_run(self):
        apps = [f'app{n}' for n in range(49)]
        seconds = {app: 60 for app in apps}
        shards = ci_plan.simulator_shards(apps, seconds)
        self.assertEqual(len(shards), ci_plan.SIMULATOR_SHARDS)
        self.assertEqual(sorted(' '.join(shards).split()), sorted(apps))
        checks = ci_plan.app_check_shards([f'kobo-{app}' for app in apps])
        self.assertEqual(len(checks), ci_plan.APP_CHECK_SHARDS)

    def test_a_few_apps_stay_in_one_job(self):
        self.assertEqual(ci_plan.simulator_shards(['a', 'b'], {'a': 100, 'b': 120}), ['a b'])
        self.assertEqual(ci_plan.app_check_shards(['kobo-a']), ['kobo-a'])
        self.assertEqual(ci_plan.simulator_shards([], {}), [])
        self.assertEqual(ci_plan.app_check_shards([]), [])


class BalanceTests(unittest.TestCase):
    def test_the_slowest_items_are_spread_and_every_item_runs_once(self):
        weights = {'a': 10, 'b': 9, 'c': 2, 'd': 2, 'e': 1}
        shards = ci_plan.balance(list(weights), weights, 2)
        self.assertEqual(sorted(sum(shards, [])), sorted(weights))
        totals = sorted(sum(weights[item] for item in shard) for shard in shards)
        self.assertEqual(totals, [12, 12])

    def test_an_item_with_no_recorded_time_counts_as_a_typical_one(self):
        shards = ci_plan.balance(['a', 'b', 'new'], {'a': 4, 'b': 4}, 3)
        self.assertEqual(sorted(sum(shards, [])), ['a', 'b', 'new'])
        self.assertEqual(ci_plan.balance([], {}, 3), [])
        self.assertEqual(len(ci_plan.balance(['a'], {}, 3)), 1)


class InputTests(unittest.TestCase):
    def test_a_parent_path_in_a_source_file_names_an_input_outside_the_package(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            source = root / 'crates/kobo-ui/src/lib.rs'
            source.parent.mkdir(parents=True)
            source.write_text(
                'const A: &[u8] = include_bytes!("../../../licenses/WALLPAPERS.md");\n'
                'fn b() { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../kobo-doc/fixtures"); }\n'
                'fn c() { std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."); }\n')
            workspace = ci_plan.Workspace({'kobo-ui': package('crates/kobo-ui'),
                                           'kobo-doc': package('crates/kobo-doc')})
            inputs = ci_plan.referenced_inputs(root, workspace)
            self.assertIn(('licenses/WALLPAPERS.md', 'kobo-ui'), inputs)
            self.assertIn(('crates/kobo-doc/fixtures', 'kobo-ui'), inputs)
            # The workspace root is how a build finds its way, not an input.
            self.assertNotIn(('.', 'kobo-ui'), inputs)


if __name__ == '__main__':
    unittest.main()
