"""Exercita a divisão dos testes Rust do Portão pelo comando que o workflow chama."""

import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


@unittest.skipUnless(os.name == "posix", "os testes do servidor no Portão executam no Linux")
class RustParts(unittest.TestCase):
    def run_parts(self, names: list[str], total: int, cargo_exit: int = 0, mode: str = "integration",
                  packages: tuple[str, ...] = ()) -> list[subprocess.CompletedProcess]:
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            runner = root / "scripts" / "rust-pr-tests.py"
            runner.parent.mkdir()
            shutil.copyfile(Path(__file__).with_name(runner.name), runner)
            server = root / "crates" / "hangar-server"
            server.mkdir(parents=True)
            (server / "Cargo.toml").write_text(
                "".join(f'[[test]]\nname = "{name}"\n' for name in names), encoding="utf-8",
            )
            cargo = root / "bin" / "cargo"
            cargo.parent.mkdir()
            cargo.write_text(f"#!{sys.executable}\nimport sys\nprint('cargo:', *sys.argv[1:])\nsys.exit({cargo_exit})\n",
                             encoding="utf-8")
            cargo.chmod(0o700)
            return [
                subprocess.run([sys.executable, "-I", runner, mode, str(part), str(total), *packages],
                               cwd=root, env={"PATH": str(cargo.parent)}, capture_output=True, text=True)
                for part in range(total)
            ]

    def test_every_integration_target_runs_in_exactly_one_part(self):
        names = ["it_surface", "it", "novo", "it_domain"]
        ran = []
        for result in self.run_parts(names, 3):
            self.assertEqual(result.returncode, 0, result.stderr)
            calls = [line.split() for line in result.stdout.splitlines() if line.startswith("cargo:")]
            executed = [call for call in calls if "--no-run" not in call]
            self.assertEqual(len(executed), 1)
            targets = [value for flag, value in zip(executed[0], executed[0][1:]) if flag == "--test"]
            ran += targets
        self.assertEqual(sorted(ran), sorted(names))

    def test_every_other_crate_runs_in_exactly_one_part(self):
        packages = ("hangar-core", "hangar-orq", "hangar-server", "hangar-voice")
        ran = []
        for result in self.run_parts([], 2, mode="rest", packages=packages):
            self.assertEqual(result.returncode, 0, result.stderr)
            call = next(line.split() for line in result.stdout.splitlines() if line.startswith("cargo:"))
            ran += [value for flag, value in zip(call, call[1:]) if flag == "-p"]
        self.assertEqual(sorted(ran), ["hangar-core", "hangar-orq", "hangar-voice"])
        self.assertTrue(all(r.returncode for r in self.run_parts([], 2, cargo_exit=101, mode="rest", packages=packages)))

    def test_a_failed_cargo_or_an_empty_part_fails_the_job(self):
        self.assertTrue(all(result.returncode for result in self.run_parts(["it"], 1, cargo_exit=101)))
        self.assertNotEqual(self.run_parts(["it"], 2)[1].returncode, 0)


if __name__ == "__main__":
    unittest.main()
