"""Parse the actual one-click artifact on the hosted desktop, with no GPU assumptions."""
from pathlib import Path
import base64, hashlib, json, os, re, struct, sys
root = Path('out')
report, = root.glob('LifeOS-Cold-*.html')
text = report.read_text('utf-8')
assert '__REPORT__' not in text
block = re.search(r'<script type="application/json" id="data">(.*?)</script>', text, re.S)[1]
assert '<' not in block
data = json.loads(block)
assert data['version'] == os.environ['GITHUB_SHA']
assert data['revision'] == 2 and '0.5.3 R2' in text
rows = data['rows']
assert ''.join(r['id'] for r in rows) in ('RABCDEFGH','RABCDEFGHK')
ref = rows[0]
assert ref['status']=='ok' and ref['frames']==60,ref.get('error')
assert ref['ocr']['keyCount']==240 and ref['ocr']['chars']==1260 and ref['ocr']['keys']>0, ref['ocr']['keys']
assert abs(ref['quality'][0]-100)<.0001 and abs(ref['quality'][1]-1)<.0001
for r in rows:
    print(r['id'],r['status'],r.get('error',''),flush=True)
    assert not any(r.get(k) for k in ('firstFailure','shutdownError','seekError','compat')),r['id']
    if r['status']!='ok':
        assert r['error'] and 'gain' not in r and 'bytes' not in r
        assert '子进程退出' not in r['error'] and '超时' not in r['error']
        continue
    assert len(r['samples'])==60 and len(r['images'])==6
    for i,crop in enumerate(r['images']):
        png=base64.b64decode(crop.split(',')[1],validate=True)
        assert png[:8]==b'\x89PNG\r\n\x1a\n' and struct.unpack('>II',png[16:24])==(480,232 if i%3==0 else 192)
assert ref['images'][0]!=ref['images'][3]
if 'WARP' in ref['gpu']:
    assert all(r['status']!='ok' for r in rows[1:])
assert not list(root.glob('*.seg')) and not list(root.glob('*.part'))
report.rename(Path('hosted-smoke.html'))
print('Hosted fixture only, not GPU acceptance. OCR exact', ref['ocr']['keys'], 'out of 240')
