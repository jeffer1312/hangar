"""Confere as decisões do CI pela interface que os workflows chamam."""

import subprocess
import sys
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent


def areas(script: str, *paths: str) -> dict[str, str]:
    output = subprocess.check_output(
        [sys.executable, "-I", SCRIPTS / script],
        input="\n".join(paths),
        text=True,
    )
    return dict(line.split("=", 1) for line in output.splitlines())


class WorkflowAreas(unittest.TestCase):
    def test_beta_exercises_pr_gate_when_its_implementation_changes(self):
        self.assertEqual(areas("gate-areas.py", "scripts/rust-pr-tests.py").get("gate_changed"), "true")
        self.assertEqual(areas("gate-areas.py", "crates/hangar-server/src/lib.rs").get("gate_changed"), "false")


if __name__ == "__main__":
    unittest.main()
