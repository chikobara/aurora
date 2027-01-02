"""Verify retained system providers against the installed package manager."""
import json
import os
import shutil
from pathlib import Path
import subprocess
import tempfile


def inspect(path):
    output = subprocess.check_output(
        [shutil.which("aurora"), "--json", "which", "ls"],
        env={**os.environ, "PATH": path},
    )
    return json.loads(output)


with tempfile.TemporaryDirectory() as tmp:
    candidate = Path(tmp) / "ls"
    marker = Path(tmp) / "executed"
    candidate.write_text(f"#!/bin/sh\ntouch '{marker}'\n")
    candidate.chmod(0o755)
    system = "/usr/bin"
    both = inspect(f"{tmp}:{system}")
    assert len(both) == 2, both
    assert both[0]["first"] and both[0]["owner"] is None, both
    assert not both[1]["first"] and both[1]["owner"], both
    retained = inspect(system)
    assert retained == [{**both[1], "first": True}], retained
    assert not marker.exists()
    print("Retained", retained[0]["path"], "from", retained[0]["owner"])

    # This explicit launch must work for short-lived tools without sampling.
    # Exercise the distro's own package database, under isolated XDG paths.
    env = {**os.environ, "XDG_STATE_HOME": tmp, "XDG_CONFIG_HOME": tmp}
    subprocess.run(
        ["aurora", "launch", "--", "/usr/bin/true", "private-test-argument"],
        check=True, env=env,
    )
    db = Path(tmp, "aurora", "usage.sqlite3")
    assert db.is_file()
    assert b"private-test-argument" not in db.read_bytes()
    assert b"/usr/bin/true" not in db.read_bytes()
    import sqlite3
    with sqlite3.connect(db) as conn:
        recorded = conn.execute("SELECT package FROM sources WHERE kind='explicit'").fetchall()
        assert len(recorded) == 1, recorded
        print("Explicit launch attributed to", recorded[0][0])
