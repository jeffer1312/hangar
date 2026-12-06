"""Exercita as fatias do Portão com o formato que o libtest entrega."""

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import zlib
from pathlib import Path


@unittest.skipUnless(os.name == "posix", "as fatias do Portão executam no Linux")
class ArchivedRustTests(unittest.TestCase):
    def test_each_slice_shards_all_integration_binaries_without_cargo(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            runner = root / "scripts" / "rust-pr-tests.py"
            runner.parent.mkdir()
            shutil.copyfile(Path(__file__).with_name(runner.name), runner)
            crates = root / "crates"
            (crates / "hangar-server").mkdir(parents=True)
            target = crates / "target"
            target.mkdir()

            catalog = {
                "test:it": ("target/it", ["zeta", "alpha", "gamma", "delta"]),
                "test:it_domain": ("target/it_domain", ["one", "two", "three", "four"]),
            }
            tests = {k: v[0] for k, v in catalog.items()}
            tests["bin:helper"] = "target/helper"

            for key, (relative, names) in catalog.items():
                binary = crates / relative
                listing = "\\n".join(f"{name}: test" for name in names)
                binary.write_text(
                    f"#!{sys.executable}\n"
                    "import pathlib, sys\n"
                    "assert pathlib.Path.cwd().name == 'hangar-server'\n"
                    "if '--list' in sys.argv:\n"
                    f"    print('{listing}')\n"
                    "else:\n"
                    "    print('fixture:', pathlib.Path(sys.argv[0]).name, *sys.argv[1:])\n",
                    encoding="utf-8",
                )
                binary.chmod(0o700)

            helper = crates / tests["bin:helper"]
            helper.write_text(
                f"#!{sys.executable}\n"
                "import pathlib, sys\n"
                "assert pathlib.Path.cwd().name == 'hangar-server'\n"
                "print('fixture:', pathlib.Path(sys.argv[0]).name, *sys.argv[1:])\n",
                encoding="utf-8",
            )
            helper.chmod(0o700)

            (target / "pr-test-binaries.json").write_text(
                json.dumps({"workspace": str(crates), "tests": tests}), encoding="utf-8",
            )

            seen_tests: set[tuple[str, str]] = set()
            for shard in range(3):
                with self.subTest(shard=shard):
                    result = subprocess.run(
                        [sys.executable, "-I", runner, "server", str(shard), "3"],
                        cwd=root, env={"PATH": ""}, capture_output=True, text=True,
                    )
                    self.assertEqual(result.returncode, 0, result.stderr)
                    selected = {line for line in result.stdout.splitlines() if line.startswith("fixture:")}
                    expected = set()
                    for key, (relative, names) in catalog.items():
                        mine = [n for n in names if zlib.crc32(f"{key}:{n}".encode()) % 3 == shard]
                        if mine:
                            expected.add(f"fixture: {Path(relative).name} --exact {' '.join(mine)}")
                            seen_tests.update((key, n) for n in mine)
                    if shard == 0:
                        expected.add("fixture: helper")
                    self.assertEqual(selected, expected)

            all_tests = {(key, n) for key, (_, names) in catalog.items() for n in names}
            self.assertEqual(seen_tests, all_tests)


if __name__ == "__main__":
    unittest.main()
