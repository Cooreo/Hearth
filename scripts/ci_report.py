"""Expose compiler diagnostics through the Checks API (log blobs are sandbox-blocked)."""
import json, os, pathlib, subprocess
p = pathlib.Path('diagnostics.txt')
text = p.read_text(errors='replace')[-55000:] if p.exists() else 'No diagnostics captured.'
payload = {'name': 'Diagnostics / ' + os.environ.get('RUNNER_OS','helper') + ' / ' + os.environ.get('REPORT_KIND','build'), 'head_sha': os.environ['GITHUB_SHA'], 'status': 'completed', 'conclusion': 'neutral', 'output': {'title': 'Build diagnostics', 'summary': '```text\n' + text.replace('```','---') + '\n```'}}
subprocess.run(['gh','api','--method','POST','repos/'+os.environ['GITHUB_REPOSITORY']+'/check-runs','--input','-'], input=json.dumps(payload), text=True, check=True, stdout=subprocess.DEVNULL)
