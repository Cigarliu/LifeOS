"""Isolated Windows runner, no recording. Only message our own subprocess's HWND."""
import ctypes as c
from ctypes import wintypes as w
from pathlib import Path
import hashlib, importlib, json, math, tempfile, time
from statistics import median
p = importlib.import_module("study-processes")
ui, k = p.win_api()
ui.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
ui.PostMessageW.restype = w.BOOL
now = time.perf_counter
candidate = "2e2e259f2d976932e221a4193deecce58a238356"
images = {
    "base": ("823879ee44e971d722c758d173dd577ffcb9b68b", "ae40de0f646adcb964909fdfe88a72d6a22f14f9982c9f2818c699e756973bdf"),
    "pack": (candidate, "2d76329d9095ec5ad789ea325ea5f4c232849123fedfbe10fd669e5a0cefd96a"),
    "native": (candidate, "e40d548796c3049d05fa5a544c9b44be37880266ae860c1161c9d6436322e777"),
}
def run(kind):
    p.check_login_absent()
    p.require(not p.window(ui), "LifeOS already running")
    commit, digest = images[kind]
    folder = Path(kind)
    assert (folder/"COMMIT").read_text("ascii").strip() == commit
    assert (folder/"SHA256SUMS").read_text("ascii").split() == [digest, "LifeOS.exe"]
    image = (folder/"LifeOS.exe").read_bytes()
    assert hashlib.sha256(image).hexdigest() == digest
    rows = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        env, db = p.profile(root)
        exe = root/"LifeOS.exe"
        exe.write_bytes(image)
        with p.child(exe, env) as (tray, started):
            while not p.window(ui) or not db.with_name("history.db-shm").exists():
                p.require(tray.poll() is None and time.monotonic()-started < 20, "startup")
                time.sleep(.01)
            tid = p.tray_thread(ui, tray)
            hwnd = p.window(ui)
            def assert_owner():
                pid = w.DWORD()
                assert tray.poll() is None and p.window(ui) == hwnd
                assert ui.GetWindowThreadProcessId(hwnd, c.byref(pid)) == tid and pid.value == tray.pid
            def record(phase, visible, elapsed=None):
                assert_owner()
                assert bool(ui.IsWindowVisible(hwnd)) == visible, (phase, visible)
                row = dict(phase=phase, ms=elapsed, **p.snapshot(k, tray))
                rows.append(row)
                print(kind, phase, round(row["private_ws"]/1048576,2), elapsed, flush=True)
            def change(show):
                assert_owner()
                assert bool(ui.IsWindowVisible(hwnd)) != show
                start = now()
                # The shell's own SHOW message or WM_CLOSE. Never send system input.
                assert ui.PostMessageW(hwnd, 0x8005 if show else 0x0010, 0, 0)
                while bool(ui.IsWindowVisible(hwnd)) != show:
                    assert tray.poll() is None and now()-start < 12, (kind,show,'window transition')
                    time.sleep(.002)
                return round((now()-start)*1000,3)
            time.sleep(2)
            record('tray',False)
            for phase in ['first']+['warm']*5+['again']:
                elapsed = change(True)
                time.sleep(1.4)
                record(phase,True,elapsed)
                elapsed = change(False)
                time.sleep(.8)
                record('hidden',False,elapsed)
                if phase == 'warm' and sum(r['phase']=='warm' for r in rows)==5:
                    time.sleep(17)
                    record('expired',False)
            assert ui.PostThreadMessageW(p.tray_thread(ui, tray), 0x0012, 0, 0)
        p.verify_profile(db)
    return rows
order = ['base','pack','native','native','pack','base']
runs = {name:[] for name in images}
for name in order:
    runs[name].append(run(name))
def summary(group):
    out = {}
    for phase in ('tray','first','warm','hidden','expired','again'):
        samples = [r for group_run in group for r in group_run if r['phase']==phase]
        stats = {k:round(median(r[k] for r in samples)/1048576,3) for k in ('ws','private_ws','commit')}
        ms = sorted(r['ms'] for r in samples if r['ms'] is not None)
        if ms:
            stats.update(median_ms=median(ms), p95_ms=ms[math.ceil(.95*len(ms))-1])
        out[phase] = dict(n=len(samples),**stats)
    return out
res = {name:summary(group) for name,group in runs.items()}
print('WINDOW_ABCCBA',json.dumps(res))
Path('navigation.json').write_text(json.dumps(dict(order=order, binaries=images, summary=res, runs=runs)))
