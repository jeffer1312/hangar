"""Confere as decisões do CI pela interface que os workflows chamam."""

import json
import shutil
import subprocess
import sys
import tempfile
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

    def test_client_sources_run_the_crates_that_read_them_without_the_server(self):
        for path, expected in (
            ("mobile/src/net/diag.ts", "hangar-telemetry"),
            ("mobile/app/index.tsx", "hangar-telemetry"),
            ("packages/core/src/diag.ts", "hangar-telemetry"),
            ("desktop-native/src/main.rs", "hangar-telemetry"),
            ("messages/pt.json", "hangar-core"),
            ("messages/en.json", "hangar-core"),
            ("packages/core/src/currentTool.fixtures.json", "hangar-api hangar-telemetry"),
            ("packages/core/src/letteredQuestions.fixtures.json", "hangar-api hangar-telemetry"),
            ("packages/core/src/childRequest.fixtures.json", "hangar-delegation hangar-telemetry"),
            ("packages/core/src/scheduledTasks.ts", "hangar-session-open-fields hangar-telemetry"),
            ("packages/core/src/workSummary.fixtures.json", "hangar-telemetry hangar-transcript"),
        ):
            with self.subTest(path=path):
                selected = areas(path)
                self.assertEqual(selected.get("server"), "true")
                self.assertEqual(selected.get("rust_packages"), expected)
                self.assertEqual(selected.get("rust_server"), "false")

    def test_client_file_read_by_a_server_test_runs_the_server(self):
        for path in ("packages/core/src/share.ts", "packages/core/src/installCode.fixtures.json",
                     "desktop-native/src/app/setup/report.rs"):
            with self.subTest(path=path):
                self.assertEqual(areas(path).get("rust_packages"), "hangar-server hangar-telemetry")

    def test_client_file_that_no_crate_reads_runs_every_crate(self):
        everything = areas("crates/Cargo.lock").get("rust_packages")
        self.assertEqual(areas("messages/es.json").get("rust_packages"), everything)

    def test_client_change_does_not_hide_the_dependents_of_a_changed_crate(self):
        both = areas("mobile/src/net/diag.ts", "crates/hangar-telemetry/src/events.rs")
        self.assertEqual(both.get("rust_packages"), areas("crates/hangar-telemetry/src/events.rs").get("rust_packages"))
        self.assertEqual(both.get("rust_server"), "true")

    def test_only_a_read_inside_test_code_leaves_the_dependents_out(self):
        read = 'const FILE: &str = include_str!("../../../messages/pt.json");\n'
        module = "mod tests {\n    " + read + "}\n"
        for label, file, source, expected in (
            ("produção", "src/lib.rs", read, "base user"),
            ("módulo de teste", "src/lib.rs", "#[cfg(test)]\n" + module, "base"),
            ("teste de integração", "tests/messages.rs", read, "base"),
            ("produção depois do módulo de teste", "src/lib.rs", "#[cfg(test)]\nmod tests {\n}\n" + read, "base user"),
            ("produção entre um item de teste e um módulo", "src/lib.rs",
             "#[cfg(test)]\n#[allow(unused)]\nuse x;\n" + read + "#[allow(unused)]\nmod real {\n}\n", "base user"),
            ("nos dois", "src/lib.rs", read + "#[cfg(test)]\n" + module, "base user"),
            ("módulo que uma feature também liga", "src/lib.rs", '#[cfg(any(test, feature = "test-support"))]\n' + module, "base user"),
            ("arquivo de teste em src", "src/tests.rs", read, "base user"),
            ("nome montado", "tests/messages.rs", 'format!("../../messages/{locale}.json")', "base"),
        ):
            with self.subTest(label), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                (root / "scripts").mkdir()
                shutil.copy(SCRIPTS / "gate-areas.py", root / "scripts")
                # Os três últimos são os que o RUN_DEPENDENTS nomeia.
                members = ("base", "user", "hangar-server", "hangar-cano", "hangar-integrations")
                manifests = {f"{name}/Cargo.toml": f'[package]\nname = "{name}"\n' for name in members}
                manifests["Cargo.toml"] = f"[workspace]\nmembers = {json.dumps(members)}\n"
                manifests["user/Cargo.toml"] += '[dependencies]\nbase = { path = "../base" }\n'
                for name, text in {**manifests, f"base/{file}": source}.items():
                    target = root / "crates" / name
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_text(text, encoding="utf-8")
                output = subprocess.check_output(
                    [sys.executable, "-I", root / "scripts" / "gate-areas.py", "--rust-packages"],
                    input="messages/pt.json\n", text=True,
                )
                self.assertEqual(output.split(), expected.split())

    def test_search_fixtures_run_the_crate_that_also_reads_them(self):
        for path in ("fixtures/search/index_lifecycle.json", "it/common/search_home.rs"):
            selected = areas(f"crates/hangar-server/tests/{path}").get("rust_packages", "").split()
            self.assertIn("hangar-search", selected)
            self.assertIn("hangar-server", selected)

    def test_usage_limit_fixtures_run_the_crate_that_also_reads_them(self):
        selected = areas("crates/hangar-server/tests/it/fixtures/usage_limit/claude_old_cli.jsonl").get("rust_packages", "").split()
        self.assertIn("hangar-limit-switch", selected)
        self.assertIn("hangar-server", selected)

    def test_orchestration_fixtures_run_the_crate_that_also_reads_them(self):
        selected = areas("crates/hangar-server/src/orchestration/fixtures/bigint.json").get("rust_packages", "").split()
        self.assertIn("hangar-accounts-service", selected)
        self.assertIn("hangar-server", selected)

    def test_open_cases_run_the_crates_that_also_read_them(self):
        selected = areas("crates/hangar-server/src/session_open/cases.rs").get("rust_packages", "").split()
        for package in ("hangar-terminal-launch", "hangar-runtime", "hangar-server"):
            self.assertIn(package, selected)

    def test_engine_environment_runs_the_launcher_that_reads_it(self):
        selected = areas("crates/hangar-accounts-service/src/engines/environment.rs").get("rust_packages", "").split()
        self.assertIn("hangar-terminal-launch", selected)

    def test_mobile_shards_only_full_suite(self):
        self.assertEqual(areas("mobile/src/app/index.tsx").get("mobile_full"), "false")
        self.assertEqual(areas("messages/en.json").get("mobile_full"), "true")
        self.assertEqual(areas("mobile/vitest.config.ts").get("mobile_full"), "true")


if __name__ == "__main__":
    unittest.main()
