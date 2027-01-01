"""Recheck a real worker expiry under the unchanged two second cadence."""
from pathlib import Path
from statistics import median
import os, json, subprocess, importlib.util
root=Path(__file__).resolve().parents[1]
spec=importlib.util.spec_from_file_location('build',root/'qa/compare-ocr-memory.py')
build=importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)
binaries={'new':build.compile_test(root),'base':build.compile_test(root.parents[1]/'baseline/app')}
results={'base':[],'new':[]}
for variant in ['base','new','new','base']:
    out=subprocess.check_output([binaries[variant],'native::warp_idle::warp_idle','--ignored','--exact','--test-threads=1','--nocapture'],env=dict(os.environ,SYNTHETIC_DESKTOP_ROOT=str(root),REQUIRE_IDLE_RELEASE='1'),timeout=360)
    rows=[json.loads(s.split(b'WARP_OCR ')[1]) for s in out.splitlines() if b'WARP_OCR ' in s]
    ticks=[r for r in rows if r['phase'] in ('indexing','complete','idle')]
    assert len(ticks)>30 and [r['tick'] for r in ticks]==list(range(len(ticks)))
    idle=[r for r in ticks if r['phase']=='idle']
    assert len(idle)>=5 and all(r['pool_bytes']==0 for r in idle)
    done=next(r for r in ticks if r['phase']=='complete')
    assert ticks[-1]['elapsed_s']-done['elapsed_s'] >=34
    cpu=(ticks[-1]['cpu_ms']-ticks[0]['cpu_ms'])/ticks[-1]['elapsed_s']/10/ticks[-1]['cores']
    summary={'ws':median(t['ws'] for t in idle),'private_ws':median(t['private_ws'] for t in idle),'commit':median(t['private'] for t in idle),'cpu':cpu,'first_pair_sec':done['elapsed_s'],'sampled_max':max(t['ws'] for t in ticks),'max_tick_error_ms':max(abs(t['elapsed_s']-2*t['tick'])*1000 for t in ticks)}
    print('WARP_IDLE',variant,json.dumps(summary),flush=True)
    results[variant].append(dict(rows=rows,summary=summary))
out=subprocess.check_output([binaries['new'],'mcp::tests::compare_encoding','--ignored','--exact','--test-threads=1','--nocapture'],timeout=180)
wire=[json.loads(s.split(b'MCP_SPEED ')[1]) for s in out.splitlines() if b'MCP_SPEED ' in s]
assert len(wire)==6
for row in wire: print('MCP_TIME',json.dumps(row),flush=True)
Path('paired-idle.json').write_text(json.dumps(dict(runs=results,wire=wire)),encoding='utf8')
