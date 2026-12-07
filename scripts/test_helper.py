"""Offline protocol smoke tests; never uses a real client id or account."""
import json
import pathlib
import subprocess
import sys

root = pathlib.Path(sys.argv[1])
jar = next((root / 'lib').glob('auth-helper*.jar'))
# Every request is malformed in a different way, so none of them reaches the network.
requests = [
    'not-json',
    '[]',
    '{}',
    '{"command":"login"}',
    '{"command":"import","client_id":"00000000-0000-0000-0000-000000000000"}',
    '{"command":"import","client_id":"00000000-0000-0000-0000-000000000000","refresh_token":"   "}',
    '{"command":"refresh","client_id":"00000000-0000-0000-0000-000000000000"}',
    '{"command":"profile","client_id":"00000000-0000-0000-0000-000000000000"}',
    '{"command":"unknown","client_id":"00000000-0000-0000-0000-000000000000"}',
]
p = subprocess.run(['java', '-jar', str(jar)], input='\n'.join(requests) + '\n', capture_output=True, text=True, timeout=15)
# installDist jar uses sibling dependencies, whereas the bundle uses lib/.
if p.returncode:
    p = subprocess.run(['java', '-cp', str(root / 'lib' / '*'), 'dev.hearth.AuthHelper'], input='\n'.join(requests) + '\n', capture_output=True, text=True, timeout=15)
assert p.returncode == 0, p.stderr
lines = [json.loads(line) for line in p.stdout.splitlines()]
assert len(lines) == len(requests), lines
assert all(e['event'] == 'error' for e in lines), lines
assert all(e['code'] == 'invalid_request' and e['network'] is False for e in lines), lines
assert not p.stderr, p.stderr
