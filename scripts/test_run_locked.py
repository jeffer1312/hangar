"""run-locked.py: o segundo comando só começa depois que o primeiro solta a trava."""
import os
import signal
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

SCRIPT = Path(__file__).with_name("run-locked.py")


class RunLockedTests(unittest.TestCase):
    def test_second_command_waits_for_the_first(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            lock, log = tmp_path / "build.lock", tmp_path / "order.txt"
            first_code = (
                "import sys; open(sys.argv[1],'a').write('a+'); print('dentro', flush=True); "
                "sys.stdin.readline(); open(sys.argv[1],'a').write('a-')"
            )
            second_code = "import sys; open(sys.argv[1],'a').write('b+b-')"
            first = subprocess.Popen(
                [sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", first_code, str(log)],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
            second = None
            try:
                self.assertEqual(first.stdout.readline().strip(), "dentro", "o primeiro comando não pegou a trava")
                second = subprocess.Popen(
                    [sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", second_code, str(log)],
                    stderr=subprocess.PIPE,
                    text=True,
                )
                seen_wait = any("esperando a vez" in line for line in second.stderr)
                self.assertTrue(seen_wait, "o segundo comando não anunciou espera pela trava")
                first.stdin.close()
                self.assertEqual(first.wait(timeout=60), 0)
                self.assertEqual(second.wait(timeout=60), 0)
                self.assertEqual(log.read_text(), "a+a-b+b-")
            finally:
                if first.stdin and not first.stdin.closed:
                    first.stdin.close()
                for proc in (first, second):
                    if proc is not None and proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=15)

    def test_without_command_the_lock_is_held_until_stdin_closes(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            lock, log = tmp_path / "build.lock", tmp_path / "order.txt"
            holder = subprocess.Popen(
                [sys.executable, str(SCRIPT), str(lock)],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
            waiter = None
            try:
                self.assertEqual(holder.stdout.readline().strip(), "locked")
                write = "import sys; open(sys.argv[1],'a').write('b')"
                waiter = subprocess.Popen(
                    [sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", write, str(log)],
                    stderr=subprocess.PIPE,
                    text=True,
                )
                self.assertIn("esperando a vez", waiter.stderr.readline())
                log.write_text("a")
                holder.stdin.close()
                self.assertEqual(holder.wait(timeout=60), 0)
                self.assertEqual(waiter.wait(timeout=60), 0)
                self.assertEqual(log.read_text(), "ab")
            finally:
                if holder.stdin and not holder.stdin.closed:
                    holder.stdin.close()
                for proc in (holder, waiter):
                    if proc is not None and proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=15)

    @unittest.skipIf(os.name != "nt", "o flock do Linux não passa por aqui")
    def test_killing_the_lock_holder_kills_the_command(self):
        import ctypes

        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            kernel = ctypes.WinDLL("kernel32", use_last_error=True)
            kernel.OpenProcess.restype = ctypes.c_void_p
            child = "import os,sys; print(os.getpid(), flush=True); sys.stdin.read()"
            holder = subprocess.Popen(
                [sys.executable, str(SCRIPT), str(tmp_path / "x.lock"), sys.executable, "-c", child],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
            pid = int(holder.stdout.readline())
            handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
            self.assertTrue(handle, "o comando não abriu")
            try:
                holder.kill()
                holder.wait(timeout=60)
                self.assertEqual(
                    kernel.WaitForSingleObject(ctypes.c_void_p(handle), 30_000),
                    0,
                    "o comando sobreviveu sem a trava",
                )
            finally:
                kernel.CloseHandle(ctypes.c_void_p(handle))

    @unittest.skipIf(os.name == "nt", "SIGTERM é do POSIX; no Windows vale o Job")
    def test_sigterm_to_the_lock_holder_kills_the_command(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            child = "import os,sys; print(os.getpid(), flush=True); sys.stdin.read()"
            holder = subprocess.Popen(
                [sys.executable, str(SCRIPT), str(tmp_path / "x.lock"), sys.executable, "-c", child],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
            pid = int(holder.stdout.readline())
            holder.send_signal(signal.SIGTERM)
            self.assertEqual(holder.wait(timeout=60), 143)
            waiter = threading.Event()
            for _ in range(600):
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    return
                waiter.wait(0.05)
            self.fail("o comando sobreviveu sem a trava")

    def test_release_file_frees_the_lock_while_the_command_keeps_running(self):
        with tempfile.TemporaryDirectory() as tmp:
            tmp_path = Path(tmp)
            lock, release, log = tmp_path / "build.lock", tmp_path / "solta", tmp_path / "order.txt"
            first_code = (
                "import sys; open(sys.argv[1],'w').close(); print('solto', flush=True); "
                "sys.stdin.readline(); open(sys.argv[2],'a').write('a')"
            )
            first = subprocess.Popen(
                [sys.executable, str(SCRIPT), "--release-on", str(release), str(lock),
                 sys.executable, "-c", first_code, str(release), str(log)],
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                text=True,
            )
            try:
                self.assertEqual(first.stdout.readline().strip(), "solto")
                second = subprocess.run(
                    [sys.executable, str(SCRIPT), str(lock), sys.executable, "-c",
                     "import sys; open(sys.argv[1],'a').write('b')", str(log)],
                    timeout=60,
                )
                self.assertEqual(second.returncode, 0)
                first.stdin.close()
                self.assertEqual(first.wait(timeout=60), 0)
                self.assertEqual(log.read_text(), "ba")
            finally:
                if first.stdin and not first.stdin.closed:
                    first.stdin.close()
                if first.poll() is None:
                    first.kill()
                    first.wait(timeout=15)

    def test_exit_code_of_the_command_is_returned(self):
        with tempfile.TemporaryDirectory() as tmp:
            done = subprocess.run(
                [sys.executable, str(SCRIPT), str(Path(tmp) / "x.lock"), sys.executable, "-c", "raise SystemExit(7)"],
                timeout=60,
            )
            self.assertEqual(done.returncode, 7)


if __name__ == "__main__":
    unittest.main()
