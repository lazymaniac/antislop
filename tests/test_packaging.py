"""The packaging scripts, with a stand-in for `gh`; run with
python3 -B tests/test_packaging.py."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

PACKAGING = Path(__file__).resolve().parents[1] / 'packaging'
TARGETS = ('aarch64-apple-darwin', 'x86_64-apple-darwin',
           'aarch64-unknown-linux-gnu', 'x86_64-unknown-linux-gnu')
# `gh release download TAG --repo REPO --pattern PATTERN --dir DIR`: leaves a
# checksum for each target named in $TARGETS.
GH = '''#!/bin/sh
for target in $TARGETS; do
  echo "sum-of-$target  file" > "$9/antislop-$3-$target.tar.gz.sha256"
done
'''


class FormulaTest(unittest.TestCase):
    def formula(self, targets):
        with tempfile.TemporaryDirectory() as directory:
            gh = Path(directory) / 'gh'
            gh.write_text(GH)
            gh.chmod(0o700)
            env = dict(os.environ, PATH=f'{directory}:{os.environ["PATH"]}', TARGETS=' '.join(targets))
            return subprocess.run([PACKAGING / 'homebrew-formula.sh', 'v1.2.3'], env=env, capture_output=True, text=True)

    def test_each_archive_has_its_own_checksum(self):
        result = self.formula(TARGETS)
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = [line.strip() for line in result.stdout.splitlines()]
        for target in TARGETS:
            at = next(index for index, line in enumerate(lines) if line.endswith(f'{target}.tar.gz"'))
            self.assertEqual(lines[at + 1], f'sha256 "sum-of-{target}"')

    def test_a_missing_checksum_prints_no_formula(self):
        for missing in TARGETS:
            result = self.formula([target for target in TARGETS if target != missing])
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, '')
            self.assertIn(f'no checksum for {missing}', result.stderr)


class ChangelogTest(unittest.TestCase):
    def draft(self, directory):
        env = dict(os.environ, GIT_CONFIG_GLOBAL='/dev/null', GIT_CONFIG_SYSTEM='/dev/null')
        return subprocess.run([PACKAGING / 'changelog.sh'], cwd=directory, env=env, capture_output=True, text=True)

    def test_features_and_fixes_are_listed_and_a_breaking_one_says_so(self):
        with tempfile.TemporaryDirectory() as directory:
            git = ['git', '-C', directory, '-c', 'user.name=t', '-c', 'user.email=t@t']
            subprocess.run([*git, 'init', '-q'], check=True)
            for subject in ('feat(tui)!: drop a key', 'docs: explain it', 'fix: keep the draft'):
                subprocess.run([*git, 'commit', '-q', '--allow-empty', '-m', subject], check=True)
            result = self.draft(directory)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.splitlines(),
                         ['## Unreleased', '', '- keep the draft', '- BREAKING: drop a key'])

    def test_a_failure_of_git_prints_no_empty_draft(self):
        with tempfile.TemporaryDirectory() as directory:
            result = self.draft(directory)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, '')


if __name__ == '__main__':
    unittest.main()
