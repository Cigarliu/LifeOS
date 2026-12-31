"""Package the isolated, fixed eight-second native UI fixture for offline replay."""
from pathlib import Path
import base64
import json
import sys

video,output=map(Path,sys.argv[1:])
clock=json.loads(video.with_name('live-timing.json').read_text(encoding='utf-8'))
frames=clock['frames']
if clock['fps']!=12 or len(frames)!=96 or not clock['source'].startswith('loopback SSE'):
    raise ValueError("Unexpected timeline")
if any(frames[i]['lane']!=lane for i,lane in [(0,0),(24,0),(39,1),(91,1)]):
    raise ValueError("Verify screen changes before publishing the chapter links")
source=(Path(__file__).resolve().parents[2]/'docs/demo.html').read_text(encoding='utf-8')
if source.count('assets/ask.mp4')!=1 or not 0<video.stat().st_size<5_000_000:
    raise ValueError("Check the demo media and template")
output.parent.mkdir(parents=True,exist_ok=True)
output.write_text(source.replace('assets/ask.mp4','data:video/mp4;base64,'+base64.b64encode(video.read_bytes()).decode()),encoding='utf-8')
