import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parent / "memory-scope"
# Sem /proc (macOS) não há cgroup a comparar: a saída fixa só prova que o comando rodou.
CGROUP = "cat /proc/self/cgroup 2>/dev/null || echo sem-proc; exit 7"
OWN = Path("/proc/self/cgroup").read_text() if Path("/proc/self/cgroup").exists() else "sem-proc\n"


def _run(env=None, command=CGROUP):
    return subprocess.run(
        ["bash", str(SCRIPT), "bash", "-c", command],
        env={**os.environ, **(env or {})},
        capture_output=True,
        text=True,
    )


def _systemd_user():
    return bool(
        shutil.which("systemd-run")
        and subprocess.run(
            ["systemd-run", "--user", "--scope", "--quiet", "--collect", "true"],
            capture_output=True,
        ).returncode
        == 0
    )


HAS_SYSTEMD_USER = _systemd_user()


class MemoryScopeTests(unittest.TestCase):
    @unittest.skipUnless(HAS_SYSTEMD_USER, "sem o systemd do usuário")
    def test_command_runs_in_its_own_capped_scope(self):
        result = _run(
            {"HANGAR_BUILD_SWAP_MAX": "1G"},
            'g=$(cut -d: -f3 /proc/self/cgroup); echo "$g"; cat "/sys/fs/cgroup$g/memory.swap.max" '
            '"/sys/fs/cgroup$g/memory.high"; exit 7',
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        cgroup, swap_max, high = result.stdout.split()
        # O Node tira o heap do menor teto do grupo: um MemoryHigh o deixa curto para o svelte-check.
        self.assertEqual(high, "max")
        self.assertNotEqual(cgroup, Path("/proc/self/cgroup").read_text().strip().rsplit(":", 1)[-1])
        self.assertTrue(cgroup.endswith(".scope") and "/run-" in cgroup)
        self.assertEqual(swap_max, str(1 << 30))

    @unittest.skipUnless(HAS_SYSTEMD_USER, "sem o systemd do usuário")
    def test_memory_high_on_request(self):
        result = _run(
            {"HANGAR_BUILD_MEMORY_HIGH": "4G"},
            'cat "/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/memory.high"; exit 7',
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(result.stdout.strip(), str(4 << 30))

    @unittest.skipUnless(HAS_SYSTEMD_USER, "sem o systemd do usuário")
    def test_available_leaves_room_below_what_is_free(self):
        result = _run(
            {"HANGAR_BUILD_MEMORY_HIGH": "available"},
            'cat "/sys/fs/cgroup$(cut -d: -f3 /proc/self/cgroup)/memory.high"; exit 7',
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        available = (
            int(
                next(
                    line.split()[1]
                    for line in Path("/proc/meminfo").read_text().splitlines()
                    if line.startswith("MemAvailable:")
                )
            )
            * 1024
        )
        # Piso de 4 GB; acima dele, abaixo do disponível (com folga para o que mudou entre as leituras).
        self.assertGreaterEqual(int(result.stdout), 4 << 30)
        self.assertLessEqual(int(result.stdout), max(4 << 30, available))

    @unittest.skipUnless(HAS_SYSTEMD_USER, "sem o systemd do usuário")
    def test_bound_to_the_callers_unit_keeps_the_cap(self):
        unit = OWN.strip().rsplit("/", 1)[-1]
        if "/user@" not in OWN or not unit.endswith((".scope", ".service")):
            self.skipTest("quem roda o teste não está numa unidade do systemd do usuário")
        result = _run(
            {"HANGAR_BUILD_BIND_TO": unit, "HANGAR_BUILD_MEMORY_HIGH": "4G"},
            'g=$(cut -d: -f3 /proc/self/cgroup); echo "$g"; cat "/sys/fs/cgroup$g/memory.high"; exit 7',
        )
        self.assertEqual(result.returncode, 7, result.stderr)
        cgroup, high = result.stdout.split()
        self.assertNotEqual(cgroup, OWN.strip().rsplit(":", 1)[-1])
        self.assertEqual(high, str(4 << 30))

    @unittest.skipUnless(HAS_SYSTEMD_USER, "sem o systemd do usuário")
    def test_unit_that_does_not_exist_runs_in_place(self):
        result = _run({"HANGAR_BUILD_BIND_TO": "nao-existe-xyz.scope"})
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(result.stdout, OWN)

    def test_without_systemd_runs_in_place(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            (tmp_path / "bash").symlink_to(shutil.which("bash"))
            (tmp_path / "cat").symlink_to(shutil.which("cat"))
            result = _run({"PATH": str(tmp_path)})
            self.assertEqual(result.returncode, 7, result.stderr)
            self.assertEqual(result.stdout, OWN)

    def test_opt_out_runs_in_place(self):
        result = _run({"HANGAR_NO_MEMORY_SCOPE": "1"})
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertEqual(result.stdout, OWN)


if __name__ == "__main__":
    unittest.main()
