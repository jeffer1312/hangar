"""run-locked.py: o segundo comando só começa depois que o primeiro solta a trava."""
import os
from pathlib import Path
import subprocess
import sys

import pytest

SCRIPT = Path(__file__).with_name("run-locked.py")


def test_second_command_waits_for_the_first(tmp_path):
    lock, log = tmp_path / "build.lock", tmp_path / "order.txt"
    first_code = ("import sys; open(sys.argv[1],'a').write('a+'); print('dentro', flush=True); "
                  "sys.stdin.readline(); open(sys.argv[1],'a').write('a-')")
    second_code = "import sys; open(sys.argv[1],'a').write('b+b-')"
    first = subprocess.Popen([sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", first_code, str(log)],
                             stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    second = None
    try:
        assert first.stdout.readline().strip() == "dentro", "o primeiro comando não pegou a trava"
        second = subprocess.Popen([sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", second_code, str(log)],
                                  stderr=subprocess.PIPE, text=True)
        seen_wait = False
        for line in second.stderr:
            if "esperando a vez" in line:
                seen_wait = True
                break
        assert seen_wait, "o segundo comando não anunciou espera pela trava"
        first.stdin.close()
        assert first.wait(timeout=60) == 0 and second.wait(timeout=60) == 0
        assert log.read_text() == "a+a-b+b-"
    finally:
        if first.stdin and not first.stdin.closed:
            first.stdin.close()
        for proc in (first, second):
            if proc is not None and proc.poll() is None:
                proc.kill()
                proc.wait(timeout=15)


def test_without_command_the_lock_is_held_until_stdin_closes(tmp_path):
    lock, log = tmp_path / "build.lock", tmp_path / "order.txt"
    holder = subprocess.Popen([sys.executable, str(SCRIPT), str(lock)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    assert holder.stdout.readline().strip() == "locked"
    write = "import sys; open(sys.argv[1],'a').write('b')"
    waiter = subprocess.Popen([sys.executable, str(SCRIPT), str(lock), sys.executable, "-c", write, str(log)],
                              stderr=subprocess.PIPE, text=True)
    assert "esperando a vez" in waiter.stderr.readline()
    log.write_text("a")
    holder.stdin.close()
    assert holder.wait(timeout=60) == 0 and waiter.wait(timeout=60) == 0
    assert log.read_text() == "ab"


@pytest.mark.skipif(os.name != "nt", reason="o flock do Linux não passa por aqui")
def test_killing_the_lock_holder_kills_the_command(tmp_path):
    import ctypes
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel.OpenProcess.restype = ctypes.c_void_p
    child = "import os,time; print(os.getpid(), flush=True); time.sleep(120)"
    holder = subprocess.Popen([sys.executable, str(SCRIPT), str(tmp_path / "x.lock"), sys.executable, "-c", child],
                              stdout=subprocess.PIPE, text=True)
    pid = int(holder.stdout.readline())
    handle = kernel.OpenProcess(0x00100000, False, pid)  # SYNCHRONIZE
    assert handle, "o comando não abriu"
    try:
        holder.kill()
        holder.wait(timeout=60)
        assert kernel.WaitForSingleObject(ctypes.c_void_p(handle), 30_000) == 0, "o comando sobreviveu sem a trava"
    finally:
        kernel.CloseHandle(ctypes.c_void_p(handle))


@pytest.mark.skipif(os.name == "nt", reason="SIGTERM é do POSIX; no Windows vale o Job")
def test_sigterm_to_the_lock_holder_kills_the_command(tmp_path):
    import signal
    import time
    child = "import os,time; print(os.getpid(), flush=True); time.sleep(120)"
    holder = subprocess.Popen([sys.executable, str(SCRIPT), str(tmp_path / "x.lock"), sys.executable, "-c", child],
                              stdout=subprocess.PIPE, text=True)
    pid = int(holder.stdout.readline())
    holder.send_signal(signal.SIGTERM)
    assert holder.wait(timeout=60) == 143
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return
        time.sleep(0.05)
    pytest.fail("o comando sobreviveu sem a trava")


def test_exit_code_of_the_command_is_returned(tmp_path):
    done = subprocess.run([sys.executable, str(SCRIPT), str(tmp_path / "x.lock"), sys.executable, "-c", "raise SystemExit(7)"], timeout=60)
    assert done.returncode == 7
