"""Isolated CI runner, no recording, temporary empty profiles, no user data."""
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
from pathlib import Path
import os
import sqlite3
import contextlib
import subprocess
import statistics
import tempfile
import time

assert os.environ["RUNNER_ENVIRONMENT"] == "github-hosted" and os.environ["GITHUB_ACTIONS"] == "true"
assert c.sizeof(c.c_size_t) == 8
ui = c.WinDLL("user32", use_last_error=True)
ui.FindWindowW.argtypes = [w.LPCWSTR, w.LPCWSTR]
ui.FindWindowW.restype = w.HWND
ui.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
ui.IsWindowVisible.argtypes = [w.HWND]
query = c.WinDLL("kernel32", use_last_error=True).K32GetProcessMemoryInfo
query.argtypes = [w.HANDLE, c.c_void_p, w.DWORD]
class Counters(c.Structure):
    _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [(field, c.c_size_t) for field in
        "peak ws peak_paged paged peak_np np pagefile max_pagefile private private_ws shared".split()]

def measure(handle):
    m = Counters()
    m.cb = c.sizeof(m)
    if not query(handle, c.byref(m), m.cb):
        m.cb = Counters.private_ws.offset
        if not query(handle, c.byref(m), m.cb):
            raise c.WinError(c.get_last_error())
    assert m.ws > 0 and m.private > 0
    return {k:getattr(m,k) / 1048576 for k in ("ws", "peak", "private", "private_ws")}

def window():
    return ui.FindWindowW("LifeOS.Rewind.4", "LifeOS")

def run(build, commit):
    folder = Path(build).resolve()
    exe = folder / "LifeOS.exe"
    assert (folder / "COMMIT").read_text().strip() == commit
    assert hashlib.sha256(exe.read_bytes()).hexdigest() == (folder / "SHA256SUMS").read_text().split()[0].lower()
    assert not window()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as temp:
        root = Path(temp) / "LifeOS" / "Rewind"
        root.mkdir(parents=True)
        archive = root / "history.db"
        with contextlib.closing(sqlite3.connect(archive)) as db:
            db.executescript("CREATE TABLE options(id INTEGER PRIMARY KEY,v INTEGER); INSERT INTO options VALUES(1,1);")
        (root / "updates.json").write_text('{"auto":false,"autoDownload":false,"mirror":""}')
        p = subprocess.Popen([exe], cwd=folder, env=dict(os.environ, LOCALAPPDATA=temp))
        try:
            timeout = time.monotonic() + 25
            while not window() or not (root / "history.db-shm").exists():
                assert time.monotonic() < timeout and p.poll() is None, "Paused startup failed"
                time.sleep(0.1)
            hwnd = window()
            pid = w.DWORD()
            tid = ui.GetWindowThreadProcessId(hwnd, c.byref(pid))
            assert tid and pid.value == p.pid
            samples = []
            start = time.monotonic()
            for sec in (3, 6, 9, 12, 15, 18, 21):
                time.sleep(max(start + sec - time.monotonic(), 0))
                assert p.poll() is None and window() == hwnd and not ui.IsWindowVisible(hwnd)
                samples.append(dict(t=sec, **measure(int(p._handle))))
            assert ui.PostThreadMessageW(tid, 0x0012, 0, 0)
            assert p.wait(timeout=30) == 0
        finally:
            if p.poll() is None:
                p.terminate()
                p.wait(timeout=10)
        with contextlib.closing(sqlite3.connect(archive)) as db:
            assert db.execute("SELECT v FROM options WHERE id=1").fetchone() == (1,)
            assert db.execute("SELECT COUNT(*) FROM frames").fetchone() == (0,)
            assert db.execute("PRAGMA integrity_check").fetchone() == ("ok",)
        print(build, samples[-1], flush=True)
        return samples

commits = dict(baseline="5128697286a4e043c6bd0a0b48b31bc1d5a9f718", candidate="823879ee44e971d722c758d173dd577ffcb9b68b")
runs = {name:[] for name in commits}
for name in ("baseline","candidate","candidate","baseline"):
    runs[name].append(run(name, commits[name]))
for name, records in runs.items():
    print(name, {k:statistics.median(r[k] for a in records for r in a if r["t"] >= 12) for k in ("ws","private","private_ws")})
Path("paused.json").write_text(json.dumps({"commits":commits,"runs":runs}, indent=2))
