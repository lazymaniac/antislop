"""Tests of `cargo.sh`."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent


class CargoTests(unittest.TestCase):
    def cargo(self, *arguments):
        """The arguments that `cargo.sh` starts cargo with."""
        with tempfile.TemporaryDirectory() as home:
            fake = Path(home) / "cargo"
            fake.write_text("#!/bin/sh\nprintf '%s\\n' \"$@\"\n")
            fake.chmod(0o755)
            environment = {"HOME": home, "PATH": f"{home}:{os.environ['PATH']}"}
            run = subprocess.run(
                [ROOT / "cargo.sh", *arguments], env=environment, capture_output=True, text=True, check=True
            )
        return run.stdout.splitlines()

    def test_every_way_to_start_the_tests_isolates_them(self):
        for arguments in (["test", "--lib"], ["t"], ["--locked", "test"], ["--color", "never", "test"]):
            config, runner, *rest = self.cargo(*arguments)
            self.assertEqual(config, "--config")
            self.assertIn("run_test.py", runner)
            self.assertEqual(rest, arguments)
        toolchain, config, *_ = self.cargo("+nightly", "test")
        self.assertEqual((toolchain, config), ("+nightly", "--config"))

    def test_other_commands_are_passed_on_as_they_are(self):
        for arguments in (["build"], ["run", "test"], ["--color", "test", "check"], []):
            self.assertEqual([line for line in self.cargo(*arguments) if line], arguments)


if __name__ == "__main__":
    unittest.main()
