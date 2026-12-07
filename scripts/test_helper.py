"""Offline protocol smoke tests; never uses a real client id or account."""
import json
import pathlib
import subprocess
import sys
root = pathlib.Path(sys.argv[1])
jar = next((root / 'lib').glob('auth-helper*.jar'))
p = subprocess.run(['java', '-jar', str(jar)], input='not-json\n{}\n{"command":"login"}\n', capture_output=True, text=True, timeout=15)
# installDist jar uses sibling dependencies, whereas the bundle uses lib/.
if p.returncode:
    p = subprocess.run(['java', '-cp', str(root / 'lib' / '*'), 'dev.hearth.AuthHelper'], input='not-json\n{}\n{"command":"login"}\n', capture_output=True, text=True, timeout=15)
assert p.returncode == 0, p.stderr
lines = [json.loads(line) for line in p.stdout.splitlines()]
assert len(lines) == 3, lines
assert all(e['event'] == 'error' for e in lines), lines
assert not p.stderr, p.stderr
