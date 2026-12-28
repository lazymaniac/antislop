"""Resource contract tests; run with python3 -B tests/test_resources.py."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch
sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).parent / 'support'))
from resources import DAY, SOURCE, external, process, prune_diagnostics, resources


class ResourcesTest(unittest.TestCase):
    def test_parallel_cleanup_and_failure_diagnostics(self):
        def run(_):
            with resources() as (active, diagnostic, env):
                self.assertLess(len(os.fsencode(active / 's/core.sock')), 100)
                (active / 'raw.log').write_text('raw failure')
                self.assertNotEqual(env['ANTISLOP_CONFIG_DIR'], os.environ.get('ANTISLOP_CONFIG_DIR'))
            self.assertFalse(active.exists())
            self.assertEqual((diagnostic / 'remaining/raw.log').read_text(), 'raw failure')
            return active
        with ThreadPoolExecutor(max_workers=8) as pool:
            self.assertEqual(len(set(pool.map(run, range(16)))), 16)

    def test_error_reaps_process_before_directory_cleanup(self):
        child = None
        with self.assertRaisesRegex(RuntimeError, 'readiness failed'):
            with resources() as (active, diagnostic, env):
                (active / 'failure.stderr').write_text('readiness failed')
                with process([sys.executable, '-c', 'import sys; sys.stdin.read()'],
                             stdin=-1, env=env) as child:
                    raise RuntimeError('readiness failed')
        self.assertIsNotNone(child.poll())
        self.assertFalse(active.exists())
        self.assertEqual((diagnostic / 'remaining/failure.stderr').read_text(), 'readiness failed')

    def test_source_alias_and_long_root_are_rejected_before_writes(self):
        for name in ('ANTISLOP_TEST_TEMP_ROOT', 'ANTISLOP_TEST_DIAGNOSTICS'):
            with patch.dict(os.environ, {name: ''}):
                with self.assertRaisesRegex(ValueError, 'empty'):
                    with resources():
                        self.fail('empty root accepted')
        with self.assertRaises(ValueError):
            external(SOURCE / 'must-not-be-created', strict=False)
        with resources() as (active, _, _):
            alias = active / 'alias'
            alias.symlink_to(SOURCE, target_is_directory=True)
            with self.assertRaises(ValueError):
                external(alias)
            long_root = active / ('long' * 30)
            long_root.mkdir()
            with patch.dict(os.environ, ANTISLOP_TEST_TEMP_ROOT=str(long_root)):
                with self.assertRaisesRegex(ValueError, 'shorter'):
                    with resources():
                        self.fail('long root accepted')
        self.assertFalse((SOURCE / 'must-not-be-created').exists())

    def test_setup_and_diagnostic_failures_keep_an_actionable_result(self):
        import shutil
        import tempfile
        allocations = []
        original_allocate = tempfile.mkdtemp
        original_mkdir = Path.mkdir
        def allocate(**kwargs):
            path = original_allocate(**kwargs)
            allocations.append(Path(path))
            return path
        def mkdir(path, *args, **kwargs):
            if path.name == 'config':
                raise OSError('fixture mkdir failed')
            return original_mkdir(path, *args, **kwargs)
        with patch('resources.Path.mkdir', new=mkdir), patch('resources.tempfile.mkdtemp', side_effect=allocate):
            with self.assertRaisesRegex(OSError, 'fixture mkdir failed'):
                with resources():
                    self.fail('setup failure ignored')
        self.assertFalse(allocations[-1].exists())
        self.assertIn('fixture mkdir failed', (allocations[-2] / 'exception.log').read_text())
        active = None
        with patch('resources.preserve_logs', side_effect=OSError('diagnostic copy failed')):
            with self.assertRaisesRegex(OSError, 'diagnostic copy failed'):
                with resources() as (active, diagnostic, _):
                    (active / 'failure.log').write_text('retain me')
        self.assertTrue(active.exists())
        self.assertEqual((active / 'failure.log').read_text(), 'retain me')
        # This test, and only this test, owns this exact retained directory.
        shutil.rmtree(active)

    def test_runner_sets_environment_before_start_and_cleans_after_nonzero_exit(self):
        import json
        import subprocess
        with resources() as (_, diagnostic, env):
            env['ANTISLOP_TEST_EXTERNAL_CWD'] = '1'
            env.update(GIT_DIR='outside/.git', GIT_WORK_TREE='outside', GIT_INDEX_FILE='outside/index')
            code = """
import json, os
print(json.dumps(dict(cwd=os.getcwd(), root=os.environ['ANTISLOP_TEST_ROOT'],
                      config=os.environ['ANTISLOP_CONFIG_DIR'],
                      git_selectors=[name for name in ('GIT_DIR', 'GIT_WORK_TREE', 'GIT_INDEX_FILE')
                                     if name in os.environ])))
raise SystemExit(7)
"""
            cmd = [sys.executable, '-B', str(SOURCE / 'tests/support/run_test.py'), sys.executable, '-c', code]
            result = subprocess.run(cmd, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 7, result.stderr)
            values = json.loads(result.stdout)
            self.assertEqual(values['git_selectors'], [])
            self.assertEqual(values['cwd'], values['root'])
            self.assertTrue(Path(values['config']).is_relative_to(values['root']))
            self.assertFalse(Path(values['root']).exists())
            child_diagnostic = next(diagnostic.glob('run-*'))
            self.assertIn('exit=7', (child_diagnostic / 'command.log').read_text())
            self.assertIn(values['root'], (child_diagnostic / 'output.log').read_text())

    def test_child_retention_marker_preserves_launcher_root_and_diagnostics(self):
        import shutil
        with resources() as (active, diagnostic, _):
            (active / 'retain-resources.log').write_text('daemon lock not released')
        try:
            self.assertTrue(active.exists())
            self.assertEqual((diagnostic / 'remaining/retain-resources.log').read_text(),
                             'daemon lock not released')
        finally:
            shutil.rmtree(active)

    def test_runner_isolates_git_configuration_before_initial_commit(self):
        import subprocess
        with resources() as (active, _, env):
            hooks = active / 'external-hooks'
            hooks.mkdir()
            hook = hooks / 'pre-commit'
            hook.write_text('#!/bin/sh\n: > "$HOOK_MARKER"\n')
            hook.chmod(0o700)
            marker = active / 'external-hook-ran'
            config = active / 'external.gitconfig'
            config.write_text(f'[core]\n\thooksPath = "{hooks}"\n')
            # A hostile inherited template: git init copies its hooks into the
            # fixture and the first commit would execute them. The runner must
            # replace this with an owned empty template.
            template = active / 'inherited-template'
            (template / 'hooks').mkdir(parents=True)
            template_hook = template / 'hooks' / 'pre-commit'
            template_hook.write_text('#!/bin/sh\n: >> "$HOOK_MARKER"\n')
            template_hook.chmod(0o700)
            env.update(ANTISLOP_TEST_EXTERNAL_CWD='1', HOOK_MARKER=str(marker),
                       GIT_CONFIG_GLOBAL=str(config), GIT_CONFIG_SYSTEM=str(config),
                       GIT_TEMPLATE_DIR=str(template))
            code = """
import subprocess

subprocess.run(['git', 'init', '-q', 'repo'], check=True)
subprocess.run(['git', '-C', 'repo', '-c', 'user.name=Fixture',
                '-c', 'user.email=fixture@example.invalid', 'commit',
                '--allow-empty', '-qm', 'initial'], check=True)
"""
            cmd = [sys.executable, '-B', str(SOURCE / 'tests/support/run_test.py'),
                   sys.executable, '-c', code]
            result = subprocess.run(cmd, env=env, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr + result.stdout)
            self.assertFalse(marker.exists(), f'external Git hook ran: {marker}')

    def test_runner_hides_installed_agents_except_from_tests_run_by_hand(self):
        import subprocess
        with resources() as (active, diagnostic, env):
            installed = active / 'installed'
            installed.mkdir()
            agent = installed / 'agy'
            agent.write_text('#!/bin/sh\necho real\n')
            agent.chmod(0o700)
            env.update(ANTISLOP_TEST_EXTERNAL_CWD='1',
                       PATH=os.pathsep.join([str(installed), env['PATH']]))
            for arguments, status, output in [((), 127, ''), (('--ignored',), 0, 'real\n')]:
                result = subprocess.run(
                    [sys.executable, '-B', str(SOURCE / 'tests/support/run_test.py'),
                     '/bin/sh', '-c', 'exec agy --effort high', *arguments],
                    env=env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
                self.assertEqual(result.returncode, status)
                if output:
                    self.assertEqual(result.stdout, output)
                else:
                    self.assertIn('use a fixture CLI', result.stdout)
            uses = [path.read_text() for path in diagnostic.glob('run-*/agents.log')]
            self.assertEqual(len(uses), 1)
            self.assertIn('agy --effort high', uses[0])

    def test_old_diagnostics_are_pruned_once_a_day(self):
        import fcntl
        import time
        def run(root, name, days, exit_line):
            path = root / name
            path.mkdir()
            (path / 'command.log').write_text(f"['suite']\ncwd=/\n{exit_line}")
            os.utime(path, (time.time() - days * DAY,) * 2)
        with resources() as (active, _, _):
            root = active / 'diagnostics'
            root.mkdir()
            run(root, 'run-passed-old', 2, 'exit=0\n')
            run(root, 'run-passed-new', 0.5, 'exit=0\n')
            run(root, 'run-failed', 2, 'exit=101\n')
            run(root, 'run-failed-old', 8, 'exit=101\n')
            run(root, 'run-unfinished', 2, '')
            run(root, 'other', 30, 'exit=0\n')
            (root / 'run-link').symlink_to(root / 'other', target_is_directory=True)
            kept = {'.pruned', 'run-passed-new', 'run-failed', 'run-unfinished', 'other', 'run-link'}
            with (root / '.pruned').open('a') as other:
                fcntl.flock(other, fcntl.LOCK_EX)
                prune_diagnostics(root)
            self.assertTrue((root / 'run-failed-old').exists(), 'two processes pruned at once')
            prune_diagnostics(root)
            self.assertEqual({path.name for path in root.iterdir()}, kept)
            run(root, 'run-later', 8, 'exit=0\n')
            prune_diagnostics(root)
            self.assertTrue((root / 'run-later').exists(), 'pruned twice in a day')
            os.utime(root / '.pruned', (time.time() - 2 * DAY,) * 2)
            prune_diagnostics(root)
            self.assertEqual({path.name for path in root.iterdir()}, kept)

    def test_runner_prunes_only_the_default_diagnostics(self):
        import subprocess
        import time
        with resources() as (active, _, env):
            state = active / 'xdg'
            root = state / 'antislop/test-diagnostics'
            env.update(XDG_STATE_HOME=str(state), ANTISLOP_TEST_EXTERNAL_CWD='1')
            for chosen in (True, False):
                old = root / 'run-old'
                old.mkdir(parents=True)
                os.utime(old, (time.time() - 8 * DAY,) * 2)
                if chosen:
                    env['ANTISLOP_TEST_DIAGNOSTICS'] = str(root)
                else:
                    del env['ANTISLOP_TEST_DIAGNOSTICS']
                # Ends once the old run is gone, or after a second when it stays.
                code = ('import sys, time, pathlib\n'
                        f'end = time.monotonic() + {1 if chosen else 60}\n'
                        'while pathlib.Path(sys.argv[1]).exists() and time.monotonic() < end: time.sleep(0.01)')
                subprocess.run([sys.executable, '-B', str(SOURCE / 'tests/support/run_test.py'),
                                sys.executable, '-c', code, str(old)],
                               env=env, check=True, capture_output=True)
                self.assertEqual(old.exists(), chosen)
                if chosen:
                    old.rmdir()

    def test_missing_child_cleanup(self):
        with resources() as (active, _, env):
            with self.assertRaises(FileNotFoundError):
                with process([str(active / 'missing')], env=env):
                    self.fail('missing command started')
        self.assertFalse(active.exists())


if __name__ == '__main__':
    unittest.main()
