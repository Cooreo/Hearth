import base64, gzip, json, os, pathlib, subprocess
text=base64.b64encode(gzip.compress(pathlib.Path('Cargo.lock').read_bytes(),mtime=0)).decode()
payload={'name':'Dependency lockfile','head_sha':os.environ['GITHUB_SHA'],'status':'completed','conclusion':'neutral','output':{'title':'Cargo.lock gzip/base64','summary':text}}
assert len(text)<60000
subprocess.run(['gh','api','--method','POST','repos/'+os.environ['GITHUB_REPOSITORY']+'/check-runs','--input','-'],input=json.dumps(payload),text=True,check=True,stdout=subprocess.DEVNULL)
