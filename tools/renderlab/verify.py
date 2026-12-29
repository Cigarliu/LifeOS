"""Validate each renderer, inspect every screenshot and drive the shipped report."""
import json, os
from pathlib import Path
from PIL import Image
from playwright.sync_api import sync_playwright

root=Path('stage/evidence').resolve()
d=json.loads((root/'metrics.json').read_bytes())
assert d['ok'] and d['ci'] and d['base']=='7369798'
assert d['build']==os.environ.get('GITHUB_SHA',d['build'])
cases=[line.split() for line in (root.parent/'actions.txt').read_text().splitlines()]
shots=[x[2] for x in cases if x[2]!='-']
assert len(set(shots))==len(shots)>=27 and len(d['screens'])==len(shots)
assert len(cases)>=82 and 'conflict' in shots
for i,g in enumerate('ABC'):
    row=d['rows'][i]
    assert row['valid'] and not row.get('error') and not row['mismatch']
    assert row['shot']==shots and len(row['check'])==len(cases)-1
    assert row['advance']>0 and row['playHz']>0
    assert len(row['drag'])==40 and len(row['seek'])==20
    assert row['frames']==row['staged']+row['direct']>0
    if i==2:assert row['processes']==1
    scores=[v['scores'][i] for v in d['screens']]
    assert sum(s.get('marker')==True for s in scores)==7
    print(g, len(row['check']), 'states checked, visual review:',[k for k,s in zip(shots,scores) if not s['pass']])
    assert all(s['pass'] for s in scores), 'Visual parity gate failed for '+g
    if 'Basic Render Driver' in row['adapter']:assert row['warp']==1
    for shot in shots:
        with Image.open(root/g/(shot+'.png')) as p:
            assert p.size==(1440,900)
            assert any(hi-lo>=64 for lo,hi in p.convert('RGB').getextrema())
            if shot in ['conflict','typed']:
                # The rejection must be readable, then disappear before search.
                bar=p.convert('L').crop((615,804,825,827))
                assert (sum(bar.histogram()[:96])>1600)==(shot=='conflict')
    assert not list((root/g).glob('*.raw'))
with sync_playwright() as p:
    browser=p.chromium.launch(**({'channel':'msedge'} if os.name=='nt' else {'executable_path':'/tmp/chromium'}))
    page=browser.new_page(viewport={'width':1392,'height':1010})
    errors=[]
    page.on('pageerror',lambda e:errors.append(str(e)))
    page.route('https://**',lambda route:route.abort())
    page.goto((root/'LifeOS-Render-ABC.html').as_uri())
    assert page.locator('#cases button').count()==len(shots)
    for tab in ['ab','ac']:
        page.locator('#'+tab).click()
        for j in range(len(shots)):
            page.locator('#cases button').nth(j).click()
            assert page.evaluate("async()=>{for(const k of ['base','compare']){await $(k).decode();if($(k).naturalWidth!==1440)return false}return true}")
    page.locator('#diff').click()
    for _ in range(200):
        if page.evaluate("document.querySelector('#heat').getContext('2d').getImageData(0,0,1,1).data[3]>0"):break
        page.wait_for_timeout(50)
    else:raise AssertionError('Difference map was never drawn')
    page.locator('#diff').click()
    page.locator('#view').press('ArrowLeft')
    assert page.locator('#view').get_attribute('aria-valuenow')=='46'
    page.set_viewport_size({'width':390,'height':844})
    assert page.evaluate('document.documentElement.scrollWidth<=innerWidth+2')
    assert not errors,errors
    browser.close()
print("All lossless sources and interactive comparisons verified")
