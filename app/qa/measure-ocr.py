"""Exercise Windows worker pipes with deterministic synthetic, non-desktop pixels."""
import ctypes as c
from ctypes import wintypes
import json
from pathlib import Path
import statistics
import struct
import subprocess
import sys
import time

class Counters(c.Structure):
    _fields_ = [('cb', wintypes.DWORD), ('faults', wintypes.DWORD),
                ('peak', c.c_size_t), ('rss', c.c_size_t),
                ('rest', c.c_size_t * 6)]

def stats(p):
    k = c.WinDLL('kernel32', use_last_error=True)
    mem = Counters()
    mem.cb = c.sizeof(mem)
    handle = wintypes.HANDLE(int(p._handle))
    if not k.K32GetProcessMemoryInfo(handle, c.byref(mem), mem.cb):
        raise c.WinError(c.get_last_error())
    times = [c.c_uint64() for _ in range(4)]
    if not k.GetProcessTimes(handle, *[c.byref(t) for t in times]):
        raise c.WinError(c.get_last_error())
    return mem, (times[2].value + times[3].value) / 10000

def sample(w, h):
    # Repeat the synthetic 512x384 text panel on a plain 1080p desktop.
    gray = Path('qa/samples/desk.gray').read_bytes()
    screen = bytearray([255]) * (w * h)
    for y in range(0, h - 383, 540):
        for x in range(0, w - 511, 960):
            for row in range(384):
                start = (y+row)*w+x
                screen[start:start+512] = gray[row*512:(row+1)*512]
    rgb = bytearray(w*h*3)
    for k in range(3):
        rgb[k::3] = screen
    return struct.pack('<II', w, h) + rgb

def read(p, query):
    start = time.perf_counter()
    p.stdin.write(query)
    p.stdin.flush()
    n, = struct.unpack('<I', p.stdout.read(4))
    assert 0 < n < 8*1024*1024
    rows = json.loads(p.stdout.read(n))
    assert any('验收报告' in line[1] for line in rows), 'missing search term'
    return (time.perf_counter()-start)*1000

def main(file):
    full, patch = sample(1920,1080), sample(512,384)
    p = subprocess.Popen([str(Path(file).resolve()), '--lifeos-ocr-worker'],
                         stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    try:
        cold = read(p, full)
        _, cpu = stats(p)
        latency = [read(p, full) for _ in range(3)]
        _, after = stats(p)
        parts = [read(p, patch) for _ in range(3)]
        mem, before = stats(p)
        time.sleep(1)
        _, idle = stats(p)
        print(f'OCR measurements {file}: cold={cold:.0f}ms full_median={statistics.median(latency):.0f}ms'
              f' patch_median={statistics.median(parts):.0f}ms CPU_per_full={(after-cpu)/3:.1f}ms'
              f' idle_cpu_1s={idle-before:.2f}ms worker_peak={mem.peak/2**20:.2f}MiB'
              f' worker_resident={mem.rss/2**20:.2f}MiB', flush=True)
        p.stdin.close()
        assert p.wait(timeout=10)==0
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()

if __name__=='__main__':
    main(sys.argv[1])
