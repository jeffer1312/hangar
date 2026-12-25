"""Confere o scripts/check-rules.py num repositório descartável.

Uso: python3 -I scripts/test_check_rules.py
"""
import hashlib
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).resolve().parent / "check-rules.py"
ENV = {
    **{k: v for k, v in os.environ.items() if not k.startswith("GIT_")},
    "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "t", "GIT_AUTHOR_EMAIL": "t@t", "GIT_COMMITTER_NAME": "t", "GIT_COMMITTER_EMAIL": "t@t",
}


class CheckRules(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.repo = Path(folder.name)
        self.git("init", "-q", "-b", "main")
        self.put("backend/app/x.py", "a = 1\nb = 2\n")
        self.put("crates/hangar-server/Cargo.toml", '[package]\nname = "hangar-server"\n')
        self.put("crates/hangar-core/Cargo.toml", '[package]\nname = "hangar-core"\n[dependencies]\nserde = "1"\n')
        self.put("desktop-native/Cargo.toml", '[package]\nname = "hangar-native"\n')
        self.commit("base")
        self.base = self.git("rev-parse", "HEAD").strip()

    def git(self, *args):
        return subprocess.run(["git", *args], cwd=self.repo, env=ENV, check=True, capture_output=True, text=True).stdout

    def put(self, name, text):
        path = self.repo / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "--no-verify", "-m", message)

    def check(self):
        done = subprocess.run([sys.executable, "-I", str(CHECK), self.base, "HEAD"], cwd=self.repo, env=ENV, capture_output=True, text=True)
        return done.returncode, done.stdout + done.stderr

    def test_a_clean_change_passes(self):
        self.put("docs/x.md", "oi\n")
        self.commit("docs")
        self.assertEqual(self.check()[0], 0)

    def test_the_dependency_rule_reads_the_head_not_the_working_tree(self):
        self.put("docs/x.md", "oi\n")
        self.commit("docs")
        self.put("crates/hangar-core/Cargo.toml", '[dependencies]\nhangar-server = { path = "../hangar-server" }\n')
        self.assertEqual(self.check()[0], 0)

    def test_an_agents_md_over_the_antigravity_limit_is_refused(self):
        self.put("AGENTS.md", "a" * 24_000)
        self.commit("at the limit")
        self.assertEqual(self.check()[0], 0)
        self.put("AGENTS.md", "a" * 24_001)
        self.commit("over")
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn("AGENTS.md: 24001 bytes", output)

    def test_a_new_python_line_in_the_backend_is_refused(self):
        self.put("backend/app/x.py", "a = 1\nb = 2\nc = 3\n")
        self.commit("add")
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn("backend/app/x.py", output)

    def test_a_python_file_moved_into_the_backend_is_refused(self):
        self.put("tools/y.py", "a = 1\nb = 2\n")
        self.commit("outside")
        self.base = self.git("rev-parse", "HEAD").strip()
        self.git("mv", "tools/y.py", "backend/app/y.py")
        self.commit("move")
        self.assertEqual(self.check()[0], 1)

    def test_deleting_python_passes(self):
        self.put("backend/app/x.py", "a = 1\n")
        self.commit("remove")
        self.assertEqual(self.check()[0], 0)

    def test_comments_and_blank_lines_do_not_count(self):
        self.put("backend/app/x.py", "a = 1\n\n# por que\nb = 2\n")
        self.commit("comment")
        self.assertEqual(self.check()[0], 0)

    def test_the_mark_with_a_reason_authorizes_python(self):
        self.put("backend/app/x.py", "a = 1\nb = 2\nc = 3\n")
        self.commit("add\n\nHANGAR_PYTHON_AUTORIZADO: pedido do dono")
        self.assertEqual(self.check()[0], 0)

    def test_the_mark_without_a_reason_does_not_authorize(self):
        self.put("backend/app/x.py", "a = 1\nb = 2\nc = 3\n")
        self.commit("add\n\nHANGAR_PYTHON_AUTORIZADO:")
        self.assertEqual(self.check()[0], 1)

    def test_the_base_moving_on_does_not_count_as_the_branch(self):
        self.git("checkout", "-q", "-b", "branch")
        self.put("docs/x.md", "oi\n")
        self.commit("docs")
        self.git("checkout", "-q", "main")
        self.put("backend/app/x.py", "a = 1\n")
        self.commit("main removes")
        self.base = self.git("rev-parse", "HEAD").strip()
        self.git("checkout", "-q", "branch")
        self.assertEqual(self.check()[0], 0)

    def test_a_crate_depending_on_the_server_is_refused_in_every_form(self):
        forms = [
            '[dependencies]\nhangar-server = { path = "../hangar-server" }\n',
            '[dependencies]\nhangar-server.workspace = true\n',
            '[dev-dependencies]\nsrv = { package = "hangar-server", path = "../hangar-server" }\n',
            '[target."cfg(unix)".build-dependencies]\nhangar-server = "1"\n',
        ]
        for form in forms:
            with self.subTest(form):
                self.put("crates/hangar-core/Cargo.toml", '[package]\nname = "hangar-core"\n' + form)
                self.commit("dep " + form)
                code, output = self.check()
                self.assertEqual(code, 1, output)
                self.assertIn("crates/hangar-core/Cargo.toml", output)

    def test_the_desktop_depending_on_the_server_is_refused(self):
        self.put("desktop-native/Cargo.toml", '[dependencies]\nhangar-server = { path = "../crates/hangar-server" }\n')
        self.commit("dep")
        self.assertEqual(self.check()[0], 1)

    def refused(self, name, text, mark):
        """A linha nova é recusada, a que já existia não, e a marca com motivo libera."""
        self.put(name, text)
        self.commit("add")
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn(f"HANGAR_{mark}_AUTORIZADO", output)
        self.assertIn(name, output)
        self.put("docs/x.md", "oi\n")
        self.commit(f"more\n\nHANGAR_{mark}_AUTORIZADO: pedido do dono")
        self.assertEqual(self.check()[0], 0)
        self.base = self.git("rev-parse", "HEAD").strip()
        self.put("docs/x.md", "oi de novo\n")
        self.put(name, text + "\n")
        self.commit("touch")
        self.assertEqual(self.check()[0], 0)

    def passes(self, name, text):
        self.put(name, text)
        self.commit("add")
        code, output = self.check()
        self.assertEqual(code, 0, output)

    def test_a_new_web_screen_is_refused_and_an_edited_one_passes(self):
        self.refused("frontend/src/components/New.svelte", "<p>oi</p>\n" * 5, "WEB")
        self.passes("frontend/src/components/New.svelte", "<p>tchau</p>\n")

    def test_a_moved_web_screen_passes(self):
        self.put("frontend/src/Old.svelte", "".join(f"<p>{n}</p>\n" for n in range(20)))
        self.commit("old")
        self.base = self.git("rev-parse", "HEAD").strip()
        (self.repo / "frontend/src/screens").mkdir()
        self.git("mv", "frontend/src/Old.svelte", "frontend/src/screens/Old.svelte")
        self.commit("move")
        self.assertEqual(self.check()[0], 0)

    def test_the_old_name_in_code_is_refused(self):
        self.refused("crates/hangar-core/src/lib.rs", 'const DIR: &str = ".claude-pocket";\n', "NOME_ANTIGO")

    def test_the_old_name_in_docs_comments_and_tests_passes(self):
        self.passes("docs/x.md", "era claude-pocket\n")
        self.passes("crates/hangar-core/src/lib.rs", "// vem do claude-pocket\n")
        self.passes("crates/hangar-core/tests/old.rs", 'let x = ".claude_pocket";\n')

    def test_the_react_native_keyboard_is_refused_in_one_or_many_lines(self):
        self.refused("mobile/app/a.tsx", "import { View, KeyboardAvoidingView } from 'react-native';\n", "TECLADO")
        self.git("rm", "-q", "mobile/app/a.tsx")
        self.commit("remove")
        self.base = self.git("rev-parse", "HEAD").strip()
        self.refused("mobile/app/b.tsx", "import {\n  View,\n  KeyboardAvoidingView,\n} from 'react-native';\n", "TECLADO")

    def test_the_keyboard_controller_passes(self):
        self.passes("mobile/app/a.tsx", "import { View } from 'react-native';\nimport { KeyboardAvoidingView } from 'react-native-keyboard-controller';\n")

    def test_vibration_outside_the_haptics_module_is_refused(self):
        self.refused("mobile/src/a.tsx", "import * as Haptics from 'expo-haptics';\n", "VIBRACAO")

    def test_a_new_vibration_call_in_a_file_that_already_imports_it_is_refused(self):
        self.refused("mobile/src/a.tsx", "void Haptics.selectionAsync();\n", "VIBRACAO")

    def test_vibration_in_the_haptics_module_and_in_tests_passes(self):
        self.passes("mobile/src/ui/haptics.ts", "import * as Haptics from 'expo-haptics';\nHaptics.selectionAsync();\n")
        self.passes("mobile/src/a.test.tsx", "vi.mock('expo-haptics', () => ({}));\n")
        self.passes("mobile/src/b.tsx", "haptics.selection();\n")

    def test_a_call_with_a_raw_base_url_is_refused_in_every_form(self):
        forms = [
            "fetch(`${s.baseUrl}/api/x`);\n",
            "fetch(s.baseUrl + '/api/x');\n",
            "new URL('/api/x', server.baseUrl);\n",
        ]
        for number, form in enumerate(forms):
            with self.subTest(form):
                self.refused(f"mobile/src/net/a{number}.ts", form, "ENDERECO")

    def test_a_base_url_that_is_identity_or_label_passes(self):
        self.passes("mobile/src/a.tsx", "key={`${s.id}:${s.baseUrl}:${s.token}`}\nconst u = `${getBaseUrl()}/api/x`;\n")

    def test_a_session_opened_outside_the_launcher_is_refused(self):
        self.refused("crates/hangar-server/src/other.rs", 'args = vec!["new-session", "-d"];\n', "LANCADOR")
        self.refused("crates/hangar-terminal-launch/src/other.rs", 'args = vec!["new-session", "-d"];\n', "LANCADOR")

    def test_the_launcher_and_its_tests_pass(self):
        self.passes("crates/hangar-server/src/session_open/tests.rs", 'args = vec!["new-session", "-d"];\n')
        self.passes("crates/hangar-session-base/src/session_open/terminal.rs", 'args = vec!["new-session", "-d"];\n')
        self.passes("crates/hangar-terminal-launch/src/lib.rs", 'args = vec!["new-session", "-d"];\n')
        self.passes("crates/hangar-antigravity/src/call.rs", 'args(["new-session", "-d"])\n')
        self.refused("crates/hangar-antigravity/src/other.rs", 'args(["new-session", "-d"])\n', "LANCADOR")
        self.passes("crates/hangar-server/src/accounts/tests.rs", 'assert_eq!(args[0], "new-session");\n')

    def test_the_mark_copied_from_the_help_does_not_authorize(self):
        self.put("frontend/src/New.svelte", "<p>oi</p>\n")
        self.commit("add\n\nHANGAR_WEB_AUTORIZADO: <motivo>")
        self.assertEqual(self.check()[0], 1)

    def rebase_on(self, name, text):
        self.put(name, text)
        self.commit("before")
        self.base = self.git("rev-parse", "HEAD").strip()

    def test_a_reformatted_old_line_is_not_new(self):
        self.rebase_on("mobile/src/a.tsx", "import * as Haptics from 'expo-haptics';\n")
        self.passes("mobile/src/a.tsx", 'import * as Haptics from "expo-haptics";\n')

    def test_a_file_that_already_imported_the_keyboard_passes_an_edit(self):
        self.rebase_on("mobile/app/a.tsx", "import { KeyboardAvoidingView } from 'react-native';\n<View />\n")
        self.passes("mobile/app/a.tsx", "import { KeyboardAvoidingView } from 'react-native';\n<KeyboardAvoidingView />\n")

    def test_a_content_line_that_looks_like_a_header_keeps_the_file_name(self):
        self.put("backend/app/x.py", "a = 1\nb = 2\n++ x\nc = 3\n")
        self.commit("add")
        code, output = self.check()
        self.assertEqual(code, 1, output)
        self.assertIn("backend/app/x.py: c = 3", output)

    def test_a_local_base_already_resolved_passes(self):
        self.passes("packages/core/src/a.ts", "const baseUrl = baseOf(s);\nfetch(`${baseUrl}/api/x`);\n")

    def test_a_raw_base_url_joined_to_a_path_is_refused(self):
        for number, form in enumerate(["fetch(`${s.baseUrl}${path}`);\n", "fetch(s.baseUrl + path);\n", "new URL(path, server.baseUrl);\n"]):
            with self.subTest(form):
                self.refused(f"packages/core/src/b{number}.ts", form, "ENDERECO")

    def test_a_session_opened_by_a_whole_command_string_is_refused(self):
        self.refused("crates/hangar-core/src/a.rs", 'let c = format!("tmux new-session -d -s {n}");\n', "LANCADOR")

    def test_an_id_that_only_contains_new_session_passes(self):
        self.passes("crates/hangar-core/src/a.rs", 'let id = "launcher__new-session-sync";\nlet t = "new-session-x";\n')

    def test_a_raw_base_url_call_over_many_lines_is_refused(self):
        self.refused("packages/core/src/c.ts", "const u = new URL(\n  path,\n  server.baseUrl,\n);\n".replace(",\n);", "\n);"), "ENDERECO")

    def test_removing_one_vibration_does_not_pay_for_another(self):
        self.rebase_on("mobile/src/a.tsx", "import * as Haptics from 'expo-haptics';\n")
        self.put("mobile/src/a.tsx", "Vibration.vibrate();\n")
        self.commit("swap")
        self.assertEqual(self.check()[0], 1)

    def test_an_old_call_renamed_with_its_file_is_not_new(self):
        self.rebase_on("mobile/src/a.tsx", "import * as Haptics from 'expo-haptics';\n")
        self.git("mv", "mobile/src/a.tsx", "mobile/src/b.tsx")
        self.put("mobile/src/b.tsx", "import * as Haptics from 'expo-haptics';\nexport {};\n")
        self.commit("move")
        self.assertEqual(self.check()[0], 0)

    def test_a_call_copied_from_a_test_into_production_is_new(self):
        self.rebase_on("mobile/src/a.test.tsx", "import * as Haptics from 'expo-haptics';\n")
        self.git("mv", "mobile/src/a.test.tsx", "mobile/src/a.tsx")
        self.commit("move")
        self.assertEqual(self.check()[0], 1)

    def test_editing_the_rest_of_an_old_line_keeps_it_old(self):
        self.rebase_on("packages/core/src/a.ts", "fetch(`${s.baseUrl}/api/x`);\n")
        self.passes("packages/core/src/a.ts", "await fetch(`${s.baseUrl}/api/x`, { signal }); // longo\n")

    def test_a_new_session_in_a_rust_test_module_passes(self):
        self.passes("crates/hangar-core/src/a.rs", 'fn f() {}\n#[cfg(test)]\nmod tests {\n    const N: &str = "new-session";\n}\n')

    def test_another_vibration_method_is_new(self):
        self.rebase_on("mobile/src/a.tsx", "void Haptics.selectionAsync();\n")
        self.put("mobile/src/a.tsx", "void Haptics.successAsync();\n")
        self.commit("swap")
        self.assertEqual(self.check()[0], 1)

    def test_removing_the_old_name_in_one_file_does_not_pay_for_another(self):
        self.rebase_on("crates/hangar-core/src/old.rs", 'const D: &str = ".claude-pocket";\n')
        self.put("crates/hangar-core/src/old.rs", "\n")
        self.put("crates/hangar-core/src/new.rs", 'const D: &str = ".claude-pocket";\n')
        self.commit("swap")
        self.assertEqual(self.check()[0], 1)

    def test_a_private_field_is_not_a_comment_in_typescript(self):
        self.refused("packages/core/src/p.ts", "class C {\n  #url = server.baseUrl + '/api/x';\n}\n", "ENDERECO")

    def test_a_call_inside_the_first_argument_still_counts(self):
        self.refused("mobile/src/net/q.ts", "new URL(encodeURI(p), s.baseUrl);\n", "ENDERECO")

    def test_a_keyboard_file_renamed_from_a_test_is_new(self):
        self.rebase_on("mobile/src/k.test.tsx", "import { KeyboardAvoidingView } from 'react-native';\n")
        self.git("mv", "mobile/src/k.test.tsx", "mobile/src/k.tsx")
        self.commit("move")
        self.assertEqual(self.check()[0], 1)

    def test_a_commented_keyboard_import_passes(self):
        self.passes("mobile/app/c.tsx", "// import { KeyboardAvoidingView } from 'react-native';\n")

    def test_an_unreadable_base_is_an_error_and_not_a_pass(self):
        self.base = "0" * 40
        self.assertEqual(self.check()[0], 2)

    def test_real_clock_in_js_test_without_fake_timers_is_refused(self):
        self.refused("frontend/src/a.test.ts", "const now = Date.now();\n", "TESTE_RELOGIO")

    def test_real_clock_in_js_test_with_fake_timers_passes(self):
        self.passes("frontend/src/b.test.ts", "vi.useFakeTimers();\nvi.setSystemTime(1000);\nconst now = Date.now();\n")

    def test_real_clock_in_rust_cfg_test_is_refused_but_production_passes(self):
        self.passes("crates/hangar-core/src/clock.rs", "fn prod() { let _ = chrono::Utc::now(); }\n")
        self.refused("crates/hangar-core/src/clock2.rs", "fn prod() {}\n#[cfg(test)]\nmod tests {\n    fn t() { let _ = chrono::Utc::now(); }\n}\n", "TESTE_RELOGIO")

    def test_thread_sleep_and_real_tokio_sleep_in_rust_tests_are_refused(self):
        self.refused("crates/hangar-core/tests/slow.rs", "fn t() { std::thread::sleep(Duration::from_millis(50)); }\n", "TESTE_SLEEP")
        self.refused("crates/hangar-core/tests/slow2.rs", "#[tokio::test]\nasync fn t() { tokio::time::sleep(Duration::from_millis(50)).await; }\n", "TESTE_SLEEP")

    def test_tokio_sleep_with_start_paused_passes(self):
        self.passes("crates/hangar-core/tests/fast.rs", "#[tokio::test(start_paused = true)]\nasync fn t() { tokio::time::sleep(Duration::from_secs(30)).await; }\n")

    def test_nonzero_set_timeout_without_fake_timers_is_refused_and_zero_passes(self):
        self.passes("mobile/src/a.test.tsx", "const flush = () => new Promise((r) => setTimeout(r, 0));\n")
        self.refused("mobile/src/b.test.tsx", "await new Promise((r) => setTimeout(r, 50));\n", "TESTE_SLEEP")

    def test_wall_clock_elapsed_assert_is_refused_outside_start_paused(self):
        self.refused("crates/hangar-core/tests/timing.rs", "assert!(started.elapsed() < Duration::from_secs(1));\n", "TESTE_WALL_CLOCK")

    def test_skipped_or_bare_ignored_tests_are_refused_but_reasoned_ignore_passes(self):
        self.refused("frontend/src/s.test.ts", "it.skip('broken', () => {});\n", "TESTE_SKIP")
        self.refused("crates/hangar-core/tests/ig.rs", "#[ignore]\n#[test]\nfn t() {}\n", "TESTE_SKIP")
        self.refused("crates/hangar-core/tests/ig2.rs", '#[ignore()]\n#[test]\nfn t() {}\n', "TESTE_SKIP")
        self.refused("crates/hangar-core/tests/ig3.rs", '#[ignore = ""]\n#[test]\nfn t() {}\n', "TESTE_SKIP")
        self.refused("scripts/test_skip.py", "@unittest.skip\ndef test_a(): pass\n", "TESTE_SKIP")
        self.passes("crates/hangar-core/tests/ig_ok.rs", '#[ignore = "sobe o Chromium real"]\n#[test]\nfn t() {}\n')
        self.passes("scripts/test_skip_ok.py", '@pytest.mark.skip(reason="só no Windows")\ndef test_a(): pass\n')

    def test_production_after_cfg_test_field_is_not_treated_as_test(self):
        self.passes("crates/hangar-core/src/mixed.rs",
                    "struct S {\n    #[cfg(test)]\n    flag: bool,\n}\nfn prod() { std::thread::sleep(Duration::from_millis(1)); }\n")

    def test_cfg_all_test_and_tests_prefix_files_are_checked(self):
        self.refused("crates/hangar-core/src/win.rs",
                     "#[cfg(all(test, windows))]\nmod t {\n    fn f() { let _ = chrono::Utc::now(); }\n}\n", "TESTE_RELOGIO")
        self.refused("crates/hangar-core/src/tests_extra.rs",
                     "fn f() { let _ = chrono::Utc::now(); }\n", "TESTE_RELOGIO")

    def test_tokio_pause_and_builder_start_paused_pass_and_mixed_file_still_checks_unpaused(self):
        self.passes("crates/hangar-core/tests/paused.rs",
                    "#[tokio::test]\nasync fn a() { tokio::time::pause(); tokio::time::sleep(Duration::from_secs(5)).await; }\n")
        self.passes("crates/hangar-core/tests/builder.rs",
                    "#[test]\nfn a() { let rt = Builder::new_current_thread().start_paused(true).build().unwrap(); rt.block_on(tokio::time::sleep(Duration::from_secs(5))); }\n")
        self.refused("crates/hangar-core/tests/mixed_tokio.rs",
                     "#[tokio::test(start_paused = true)]\nasync fn a() { tokio::time::sleep(Duration::from_secs(5)).await; }\n"
                     "#[tokio::test]\nasync fn b() { tokio::time::sleep(Duration::from_millis(50)).await; }\n", "TESTE_SLEEP")

    def test_multiline_and_comma_set_timeout_and_partial_to_fake(self):
        self.passes("mobile/src/zero.test.tsx", "setTimeout(() => emit('x', 1), 0);\n")
        self.refused("mobile/src/multi.test.tsx", "setTimeout(() => {\n  done();\n}, 50);\n", "TESTE_SLEEP")
        self.refused("mobile/src/comma.test.tsx", "setTimeout(() => fn(a, b), 50);\n", "TESTE_SLEEP")
        self.refused("frontend/src/partial.test.svelte.ts",
                     "vi.useFakeTimers({ toFake: ['setInterval'] });\nconst t = Date.now();\n", "TESTE_RELOGIO")
        self.passes("frontend/src/partial_ok.test.svelte.ts",
                    "vi.useFakeTimers({ toFake: ['Date'] });\nconst t = Date.now();\n")

    def test_while_elapsed_deadline_passes_and_vendor_is_excluded(self):
        self.passes("crates/hangar-core/tests/poll.rs", "while start.elapsed() < deadline { yield_now().await; }\n")
        self.passes("desktop-native/vendor/gpui/tests/a.rs", "fn t() { std::thread::sleep(Duration::from_millis(10)); }\n")

    def test_inline_comment_and_removing_safe_context_do_not_false_positive(self):
        self.passes("frontend/src/inline.test.ts", "const fixed = 1000; // sem Date.now()\n")
        self.rebase_on("frontend/src/rem.test.ts", "vi.useFakeTimers();\nconst a = Date.now();\n")
        self.passes("frontend/src/rem.test.ts", "const a = Date.now();\n")

    def test_multiline_assert_elapsed_is_refused_while_loop_still_passes(self):
        self.refused(
            "crates/hangar-core/tests/timing_multi.rs",
            "#[test]\nfn t() {\n    assert!(\n        started.elapsed() < Duration::from_secs(1)\n    );\n}\n",
            "TESTE_WALL_CLOCK",
        )
        self.passes(
            "crates/hangar-core/tests/timing_while.rs",
            "#[test]\nfn t() {\n    while started.elapsed() < deadline {\n        step();\n    }\n}\n",
        )

    def test_pytest_skipif_and_unittest_skip_unless_with_reason_pass(self):
        self.passes(
            "scripts/test_skipif.py",
            '@pytest.mark.skipif(True, reason="requer recurso opcional")\ndef test_a(): pass\n'
            '@unittest.skipUnless(True, "só no Linux")\ndef test_b(): pass\n',
        )

    def test_rust_char_literals_with_brace_or_quote_do_not_break_cfg_test(self):
        self.refused(
            "crates/hangar-core/src/char_brace.rs",
            "#[cfg(test)]\nmod t {\n    const C: char = '}';\n    fn f() { let _ = chrono::Utc::now(); }\n}\n",
            "TESTE_RELOGIO",
        )
        self.passes(
            "crates/hangar-core/src/char_quote.rs",
            "#[cfg(test)]\nmod t {\n    const Q: char = '\"';\n}\nfn prod() { let _ = chrono::Utc::now(); }\n",
        )

    def test_cfg_test_fn_with_commas_in_args_or_generics_still_checks_body(self):
        self.refused(
            "crates/hangar-core/src/sig_comma.rs",
            "#[cfg(test)]\nfn helper(a: u32, b: u32) -> HashMap<u32, u32> {\n    std::thread::sleep(Duration::from_millis(5));\n    HashMap::new()\n}\n",
            "TESTE_SLEEP",
        )

    def test_set_timeout_other_numeric_bases_and_local_constants(self):
        self.refused("mobile/src/hex.test.ts", "setTimeout(resolve, 0x64);\n", "TESTE_SLEEP")
        self.refused("mobile/src/sci.test.ts", "setTimeout(resolve, 1e2);\n", "TESTE_SLEEP")
        self.refused("mobile/src/const_delay.test.ts", "const DELAY = 50;\nsetTimeout(done, DELAY);\n", "TESTE_SLEEP")
        self.passes("mobile/src/zero_bases.test.ts", "const ZERO = 0;\nsetTimeout(resolve, 0x0);\nsetTimeout(done, ZERO);\n")

    def test_js_fake_timers_exemption_stays_scoped_to_test_or_before_each(self):
        self.refused(
            "frontend/src/scoped.test.ts",
            "describe('s', () => {\n"
            "  afterEach(() => vi.useRealTimers());\n"
            "  it('fake', () => { vi.useFakeTimers(); vi.setSystemTime(1000); expect(Date.now()).toBe(1000); });\n"
            "  it('real', () => { const t = Date.now(); expect(t).toBeGreaterThan(0); });\n"
            "});\n",
            "TESTE_RELOGIO",
        )
        self.passes(
            "frontend/src/scoped_before_each.test.ts",
            "describe('s', () => {\n"
            "  beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(1000); });\n"
            "  it('a', () => { expect(Date.now()).toBe(1000); });\n"
            "  it('b', () => { expect(Date.now()).toBe(1000); });\n"
            "});\n",
        )

    def test_rust_paused_test_does_not_exempt_following_helper(self):
        self.refused(
            "crates/hangar-core/tests/helper_after_paused.rs",
            "#[tokio::test(start_paused = true)]\n"
            "async fn paused() {\n"
            "    tokio::time::sleep(Duration::from_secs(5)).await;\n"
            "}\n"
            "async fn helper() {\n"
            "    tokio::time::sleep(Duration::from_millis(50)).await;\n"
            "}\n"
            "#[tokio::test]\n"
            "async fn real() {\n"
            "    helper().await;\n"
            "}\n",
            "TESTE_SLEEP",
        )

    def test_existing_paused_sleep_cannot_credit_a_new_unpaused_sleep(self):
        base_src = (
            "#[tokio::test(start_paused = true)]\n"
            "async fn paused() {\n"
            "    tokio::time::sleep(Duration::from_millis(50)).await;\n"
            "}\n"
        )
        self.rebase_on("crates/hangar-core/tests/no_credit_theft.rs", base_src)
        self.refused(
            "crates/hangar-core/tests/no_credit_theft.rs",
            base_src
            + "#[tokio::test]\n"
            + "async fn real_added() {\n"
            + "    tokio::time::sleep(Duration::from_millis(50)).await;\n"
            + "}\n",
            "TESTE_SLEEP",
        )

    def test_a_comment_in_the_middle_of_a_call_does_not_hide_it(self):
        self.refused("frontend/src/split.test.ts", "const t = new Date( // agora\n);\n", "TESTE_RELOGIO")
        self.refused("frontend/src/split2.test.ts", "setTimeout // espera\n(done, 50);\n", "TESTE_SLEEP")
        self.refused("crates/hangar-core/tests/split.rs",
                     "assert!(started.elapsed // parede\n    () < Duration::from_secs(1));\n", "TESTE_WALL_CLOCK")

    def test_binary_crlf_and_odd_names_are_read_like_any_other_file(self):
        self.passes("mobile/src/bin.ts", "\0void Haptics.selectionAsync();\n")
        self.refused("mobile/src/com espaço é.ts", "// a\r\nvoid Haptics.selectionAsync();\r\n", "VIBRACAO")
        self.refused("mobile/src/quebra\nde linha.ts", "void Haptics.selectionAsync();\n", "VIBRACAO")
        self.put("scripts/nome", "limpo\n")
        self.put("scripts/nome\r", "claude-pocket\n")
        self.commit("add")
        self.assertEqual(self.check()[0], 1)

    def test_a_damaged_file_is_unreadable_not_clean(self):
        filler = "".join(f"// {hashlib.sha256(str(i).encode()).hexdigest()}\n" for i in range(4000))
        self.put("mobile/src/x.ts", filler + "void Haptics.selectionAsync();\n")
        self.commit("add")
        oid = self.git("rev-parse", "HEAD:mobile/src/x.ts").strip()
        blob = self.repo / ".git/objects" / oid[:2] / oid[2:]
        data = blob.read_bytes()
        blob.unlink()
        blob.write_bytes(data[:len(data) // 2])
        self.assertEqual(self.check()[0], 2)


if __name__ == "__main__":
    unittest.main()
