"""Tests of the scripts for developers: `cargo.sh` and `render_captures.py`."""

import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
CAN_DRAW = all(importlib.util.find_spec(name) for name in ("PIL", "ijson"))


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


@unittest.skipUnless(CAN_DRAW, "needs Pillow and ijson")
class RenderTests(unittest.TestCase):
    def render(self, directory, *options):
        cell = {"x": 0, "y": 0, "text": "a", "fg": "Rgb(255, 0, 0)", "bg": "Rgb(0, 0, 255)", "modifiers": "BOLD"}
        sample = {"sample": "plan-view@large-160x50", "width": 2, "height": 1, "cells": [cell]}
        (directory / "final-renders.json").write_text(json.dumps({"renders": [sample]}))
        script = [sys.executable, ROOT / "scripts/render_captures.py", directory, "--out", directory]
        return subprocess.run([*script, *options], capture_output=True, text=True)

    def test_a_chosen_capture_becomes_an_image(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            run = self.render(directory, "--only", "tui-plan.png")
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertTrue((directory / "tui-plan.png").read_bytes().startswith(b"\x89PNG"))

    def test_an_unknown_name_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            run = self.render(Path(directory), "--only", "tui-plan")
            self.assertNotEqual(run.returncode, 0)
            self.assertIn("tui-plan.png", run.stderr)


if __name__ == "__main__":
    unittest.main()
