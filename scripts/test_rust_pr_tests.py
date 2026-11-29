"""Exercita as fatias do Portão com o formato que o libtest entrega."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


@unittest.skipUnless(os.name == "posix", "as fatias do Portão executam no Linux")
class ArchivedRustTests(unittest.TestCase):
    def test_each_slice_runs_its_tests_without_cargo(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            runner = root / "scripts" / "rust-pr-tests.py"
            runner.parent.mkdir()
            shutil.copyfile(Path(__file__).with_name(runner.name), runner)
            crates = root / "crates"
            (crates / "hangar-server").mkdir(parents=True)
            target = crates / "target"
            target.mkdir()

            tests = {"lib:hangar_server": "target/unit", "test:it": "target/integration",
                     "test:small": "target/small"}
            for relative in tests.values():
                binary = crates / relative
                binary.write_text(
                    f"#!{sys.executable}\n"
                    "import pathlib, sys\n"
                    "assert pathlib.Path.cwd().name == 'hangar-server'\n"
                    "if '--list' in sys.argv:\n"
                    "    print('zeta: test\\nalpha: test\\ngamma: test')\n"
                    "else:\n"
                    "    print('fixture:', pathlib.Path(sys.argv[0]).name, *sys.argv[1:])\n",
                    encoding="utf-8",
                )
                binary.chmod(0o700)
            (target / "pr-test-binaries.json").write_text(
                json.dumps({"workspace": str(crates), "tests": tests}), encoding="utf-8",
            )

            for shard, name in enumerate(("zeta", "alpha", "gamma")):
                with self.subTest(shard=shard):
                    result = subprocess.run(
                        [sys.executable, "-I", runner, "server", str(shard), "3"],
                        cwd=root, env={"PATH": ""}, capture_output=True, text=True,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    selected = {line for line in result.stdout.splitlines() if line.startswith("fixture:")}
                    expected = {f"fixture: unit --exact {name}", f"fixture: integration --exact {name}"}
                    if shard == 0:
                        expected.add("fixture: small")
                    self.assertEqual(selected, expected)


if __name__ == "__main__":
    unittest.main()
