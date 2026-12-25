"""pr_watch.py (skill pr-review-auto): quando a vigia libera o PR, avisa e fica calada. Sem rede e com relógio falso."""
import importlib.util
import json
import os
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
spec = importlib.util.spec_from_file_location("pr_watch", ROOT / "skills/pr-review-auto/scripts/pr_watch.py")
pr_watch = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pr_watch)

GREEN = {"testes": "SUCCESS", "merge-gate": "SUCCESS", "ci-gate": "SUCCESS", "CodeRabbit": "SUCCESS"}


def pull(checks=GREEN, head="a" * 40, author="eu", threads=(), reviews=()):
    return {
        "state": "OPEN", "isDraft": False, "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN",
        "headRefOid": head, "url": "u", "viewerPermission": "WRITE", "comments": {"nodes": []},
        "reviewThreads": {"totalCount": len(threads), "nodes": [
            {"id": f"T{i}", "isResolved": False, "isOutdated": False, "path": "a.py", "line": 1,
             "root": {"nodes": [{"databaseId": i}]},
             "comments": {"nodes": [{"databaseId": i, "author": {"login": "coderabbitai"}, "url": "u", "body": "x"}]}}
            for i in threads]},
        "reviews": {"nodes": [{"databaseId": i, "author": {"login": "coderabbitai"}, "commit": {"oid": head},
                               "body": "x", "url": "u"} for i in reviews]},
        "commits": {"nodes": [{"commit": {"author": {"user": {"login": author}}, "statusCheckRollup": {"contexts": {
            "totalCount": len(checks), "nodes": [
                {"__typename": "CheckRun", "name": n, "status": "COMPLETED", "conclusion": c, "title": None}
                for n, c in checks.items()]}}}}]},
    }


class WatchTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        env = mock.patch.dict(os.environ, {"HOME": tmp.name, "USERPROFILE": tmp.name})
        env.start()
        self.addCleanup(env.stop)
        self.state = Path(tmp.name) / ".cache" / "hangar-pr-watch" / "o_r_1.json"
        self.now = 0

    def watch(self, pull_at, seconds):
        """Roda a vigia por `seconds` a partir de agora; devolve [(segundo, evento)] sem os de controle."""
        events, base = [], 1_000_000
        clock = SimpleNamespace(time=lambda: base + self.now, sleep=lambda s: setattr(self, "now", self.now + s))
        args = SimpleNamespace(pr=1, reset=False, interval=20, stable=90, window=seconds, duration=86400)
        with mock.patch.object(pr_watch, "time", clock), \
                mock.patch.object(pr_watch, "fetch", lambda *_: ("eu", pull_at(self.now))), \
                mock.patch.object(pr_watch, "emit", lambda e: events.append((self.now, e))):
            pr_watch.watch(args, "o", "r")
        return [(t, e) for t, e in events if "event" in e]

    def times(self, events, name):
        return [t for t, e in events if e["event"] == name]

    def test_quiet_pr_is_ready_on_the_first_green_poll(self):
        running = {**GREEN, "testes": "IN_PROGRESS"}
        events = self.watch(lambda t: pull(running if t < 600 else GREEN), 800)
        self.assertEqual(self.times(events, "ready"), [600])

    def test_recent_change_still_waits_to_settle(self):
        events = self.watch(lambda t: pull({**GREEN, "CodeRabbit": "PENDING"} if t < 600 else GREEN), 800)
        self.assertEqual(self.times(events, "ready"), [700])

    def test_state_of_an_earlier_version_starts_counting_now(self):
        self.state.parent.mkdir(parents=True)
        sig = pr_watch.wake_signature(pr_watch.snapshot("eu", pull()))
        self.state.write_text(json.dumps({"started": 1_000_000, "sig": sig, "bot_tails": {}}))
        self.assertEqual(self.times(self.watch(lambda t: pull(), 200), "ready"), [100])

    def test_ready_undone_for_a_moment_is_announced_again_unless_held(self):
        blip = {**pull(), "mergeable": "UNKNOWN"}
        self.assertEqual(self.times(self.watch(lambda t: blip if t == 200 else pull(), 300), "ready"), [100, 220])
        held = pr_watch.ready_signature(pr_watch.snapshot("eu", pull()))
        pr_watch.held_ready_file("o", "r", 1).write_text(json.dumps({"signature": held}))
        start = self.now
        self.assertEqual(self.times(self.watch(lambda t: blip if t == start + 100 else pull(), 300), "ready"), [])

    def test_missing_gate_never_releases_and_warns_once(self):
        for gate in pr_watch.GATES:
            with self.subTest(gate):
                self.state.unlink(missing_ok=True)
                self.now = 0
                checks = {n: c for n, c in GREEN.items() if n != gate}
                events = self.watch(lambda t: pull(checks), 1700) + self.watch(lambda t: pull(checks), 1700)
                self.assertEqual(self.times(events, "ready"), [])
                self.assertEqual([e["missing"] for _, e in events if e["event"] == "checks_missing"], [[gate]])

    def test_gates_are_jobs_of_the_workflows(self):
        jobs = "".join((ROOT / ".github/workflows" / f).read_text(encoding="utf-8") for f in ("gate.yml", "ci.yml"))
        for gate in pr_watch.GATES:
            self.assertIn(f"\n  {gate}:\n", jobs)

    def test_change_line_is_short_and_shows_the_failure(self):
        failed = {f"testes do servidor em fatias ({i}/4) no Windows": "FAILURE" for i in range(20)}
        s = pr_watch.snapshot("eu", pull({**GREEN, **failed}, threads=range(3_000_000_000, 3_000_000_040), reviews=[1]))
        line = json.dumps(pr_watch.change_event(1249, s, []), ensure_ascii=False)
        self.assertLessEqual(len(line), 450)
        self.assertIn("testes do servidor", line[:150])
        self.assertTrue(json.loads(line)["truncated"])
        self.assertEqual(json.loads(line)["open_threads"], 40)

    def test_change_with_nothing_to_do_is_saved_but_not_announced(self):
        self.watch(lambda t: pull(), 40)
        before = json.loads(self.state.read_text())["sig"]
        waiting = {"testes": "IN_PROGRESS", "CodeRabbit": "PENDING"}
        self.assertEqual(self.watch(lambda t: pull(waiting, head="b" * 40), 40), [])
        self.assertNotEqual(json.loads(self.state.read_text())["sig"], before)

    def test_change_with_something_to_do_is_announced(self):
        waiting = {"testes": "IN_PROGRESS", "CodeRabbit": "PENDING"}
        new = "b" * 40
        for name, changed in {
            "push de outra pessoa": pull(waiting, head=new, author="outra"),
            "falha": pull({**waiting, "testes": "FAILURE"}, head=new),
            "thread": pull(waiting, head=new, threads=[7]),
            "revisão": pull(waiting, head=new, reviews=[7]),
            "conflito": {**pull(waiting, head=new), "mergeable": "CONFLICTING"},
            "CodeRabbit sem cota": pull({**waiting, "CodeRabbit": "NEUTRAL"}, head=new),
        }.items():
            with self.subTest(name):
                self.state.unlink(missing_ok=True)
                self.watch(lambda t: pull(), 40)
                self.assertEqual(len(self.times(self.watch(lambda t: changed, 40), "change")), 1)


if __name__ == "__main__":
    unittest.main()
