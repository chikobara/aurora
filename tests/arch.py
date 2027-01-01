"""Run under dbus-run-session after cargo build. No system changes."""
import json
import os
from pathlib import Path
import subprocess
import tempfile

exe = Path(__file__).resolve().parents[1] / 'target/debug/aurora'


def inventory(*args):
    return json.loads(subprocess.check_output([exe, 'scan', '--json', *args]))


def test_arch():
    with tempfile.TemporaryDirectory() as scratch:
        os.environ['XDG_CONFIG_HOME'] = scratch
        os.environ['XDG_STATE_HOME'] = scratch
        # The daemon inherits the bus environment, so start it here.
        report = inventory()
        assert not report['warnings'], report['warnings']
        packages = {p['name']: p for p in report['packages'] if p['source'] == 'pacman'}
        installed = dict(line.split(' ', 1) for line in
                         subprocess.check_output(['pacman', '-Q'], text=True).splitlines())
        assert {k: v['version'] for k, v in packages.items()} == installed
        orphans = subprocess.run(['pacman', '-Qdtq'], capture_output=True, text=True)
        assert orphans.returncode == 0 or (orphans.returncode == 1 and not orphans.stderr)
        assert {k for k, v in packages.items() if v['orphan']} == set(orphans.stdout.splitlines())
        for desc in Path('/var/lib/pacman/local').glob('*/desc'):
            fields = desc.read_bytes().splitlines()
            name = fields[fields.index(b'%NAME%') + 1].decode()
            size = int(fields[fields.index(b'%SIZE%') + 1]) if b'%SIZE%' in fields else 0
            assert packages[name]['size'] == size, name
        assert report == inventory('--latest')
        assert report['packages'] == inventory('--direct')['packages']
        config = Path(scratch) / 'aurora' / 'rules.toml'
        config.write_text('protect = ["pacman"]')
        assert any(p['name'] == 'pacman' and 'Protected by user' in p['reason']
                   for p in inventory()['packages'])
        config.write_text('protect = [')
        assert subprocess.run([exe, 'scan'], capture_output=True).returncode
        assert inventory('--latest')['packages']
        print(f"Matched {len(packages)} versions and sizes, {len(orphans.stdout.splitlines())} orphans. "
              "D-Bus, SQLite and TOML validation passed.")


if __name__ == '__main__':
    test_arch()
