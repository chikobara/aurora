"""Exercise a real, cancelled Polkit prompt on an ephemeral Ubuntu Actions VM.

The only command requested is /usr/bin/true. Never send credentials, never
launch a package helper, and fail if the expected prompt doesn't appear.
"""
import os
import pty
import select
import signal
import time

assert os.getenv("GITHUB_ACTIONS") == "true" and os.getenv("RUNNER_ENVIRONMENT") == "github-hosted"
assert os.geteuid() != 0
pid, terminal = pty.fork()
if pid == 0:
    os.execve("/usr/bin/pkexec", ["pkexec", "/usr/bin/true"], {"PATH": "/usr/bin", "LC_ALL": "C"})

deadline = time.monotonic() + 20
prompt = b""
cancelled = False
try:
    while time.monotonic() < deadline:
        if not select.select([terminal], [], [], 0.25)[0]:
            continue
        try:
            chunk = os.read(terminal, 2048)
        except OSError:
            break
        if not chunk:
            break
        prompt = (prompt + chunk.lower())[-4096:]
        if not cancelled and (b"password:" in prompt or b"choose identity" in prompt):
            os.write(terminal, b"\x03")
            cancelled = True
    else:
        os.kill(pid, signal.SIGKILL)
        raise TimeoutError("Polkit did not exit after cancellation")
finally:
    os.close(terminal)
    _, status = os.waitpid(pid, 0)
assert cancelled, "No interactive Polkit prompt appeared"
assert os.waitstatus_to_exitcode(status) != 0
print("Polkit prompt cancelled without providing credentials")
