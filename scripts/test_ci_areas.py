"""Confere as decisões do CI pela interface que os workflows chamam."""

import subprocess
import sys
import unittest
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parent


def areas(*paths: str, flags: tuple[str, ...] = ()) -> dict[str, str]:
    output = subprocess.check_output(
        [sys.executable, "-I", SCRIPTS / "gate-areas.py", *flags],
        input=("\0" if "--ci" in flags else "\n").join(paths),
        text=True,
    )
    return dict(line.split("=", 1) for line in output.splitlines())


class WorkflowAreas(unittest.TestCase):
    def test_beta_exercises_pr_gate_when_its_implementation_changes(self):
        self.assertEqual(areas("scripts/rust-pr-tests.py").get("gate_changed"), "true")
        self.assertEqual(areas("crates/hangar-server/src/lib.rs").get("gate_changed"), "false")

    def test_ci_skips_desktop_only_and_keeps_shared_inputs(self):
        for paths, omp, frontend, statusline in (
            (("desktop-native/src/main.rs",), "false", "false", "false"),
            (("frontend/src/app.css",), "false", "true", "false"),
            (("scripts/omp/claude-bridge.ts",), "true", "false", "false"),
            (("scripts/tests/claude-bridge-driver.ts",), "true", "false", "false"),
            (("plugins/hangar/hooks/contextRefs.ts",), "true", "true", "false"),
            (("crates/hangar-api/tests/fixtures/status.json",), "false", "true", "false"),
            (("scripts/configure-statusline.cjs",), "false", "false", "true"),
            (("messages/pt.json",), "false", "true", "false"),
            ((".github/workflows/ci.yml",), "true", "true", "true"),
        ):
            with self.subTest(paths=paths):
                selected = areas(*paths, flags=("--ci",))
                self.assertEqual(selected.get("omp"), omp)
                self.assertEqual(selected.get("frontend"), frontend)
                self.assertEqual(selected.get("statusline"), statusline)
        selected = areas(flags=("--ci", "--all"))
        self.assertTrue(all(selected.get(name) == "true" for name in ("omp", "frontend", "statusline")))

    def test_orq_skill_scripts_trigger_hangar_server(self):
        selected = areas("skills/orquestrar/scripts/orq")
        self.assertEqual(selected.get("server"), "true")
        self.assertIn("hangar-server", selected.get("rust_packages", "").split())

    def test_client_sources_run_the_telemetry_code_lists(self):
        for path in ("mobile/src/net/diag.ts", "mobile/app/index.tsx", "packages/core/src/diag.ts", "desktop-native/src/main.rs"):
            with self.subTest(path=path):
                selected = areas(path)
                self.assertEqual(selected.get("server"), "true")
                self.assertIn("hangar-telemetry", selected.get("rust_packages", "").split())

    def test_search_fixtures_run_the_crate_that_also_reads_them(self):
        selected = areas("crates/hangar-server/tests/fixtures/search/index_lifecycle.json").get("rust_packages", "").split()
        self.assertIn("hangar-search", selected)
        self.assertIn("hangar-server", selected)

    def test_usage_limit_fixtures_run_the_crate_that_also_reads_them(self):
        selected = areas("crates/hangar-server/tests/it/fixtures/usage_limit/claude_old_cli.jsonl").get("rust_packages", "").split()
        self.assertIn("hangar-limit-switch", selected)
        self.assertIn("hangar-server", selected)

    def test_mobile_shards_only_full_suite(self):
        self.assertEqual(areas("mobile/src/app/index.tsx").get("mobile_full"), "false")
        self.assertEqual(areas("messages/en.json").get("mobile_full"), "true")
        self.assertEqual(areas("mobile/vitest.config.ts").get("mobile_full"), "true")


if __name__ == "__main__":
    unittest.main()
