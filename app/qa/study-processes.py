"""Compare the *same build* before and after UPX on a disposable hosted Windows VM.

Paused portable tray, then 0 / 1 / 2 / 1 / 0 idle stdio bridges. No grants,
tools/call, desktop recording, user archives, login registration or update checks.
Startup here means hidden window + database open, not the first replay frame.
"""
import argparse
import contextlib
import ctypes as c
from ctypes import wintypes as w
import hashlib
import json
import os
from pathlib import Path
import sqlite3
from statistics import median
import subprocess as sp
import sys
import tempfile
import time

from check_budgets import packed_size


def require(valid, why):
    if not valid:
        raise RuntimeError(why)


class Counters(c.Structure):
    # PROCESS_MEMORY_COUNTERS_EX2. Refuse unsupported runners instead of
    # reporting a zero-filled PrivateWorkingSetSize or substituting commit.
    _fields_ = [("cb", w.DWORD), ("faults", w.DWORD)] + [
        (field, c.c_size_t) for field in
        "peak_ws ws peak_paged paged peak_np np pagefile peak_pagefile commit private_ws shared".split()
    ]


def win_api():
    require(sys.platform == "win32" and c.sizeof(c.c_size_t) == 8
            and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "Use an isolated GitHub-hosted Windows x64 runner only")
    ui = c.WinDLL("user32", use_last_error=True)
    k = c.WinDLL("kernel32", use_last_error=True)
    ui.FindWindowW.argtypes = [w.LPCWSTR, w.LPCWSTR]
    ui.FindWindowW.restype = w.HWND
    ui.GetWindowThreadProcessId.argtypes = [w.HWND, c.POINTER(w.DWORD)]
    ui.GetWindowThreadProcessId.restype = w.DWORD
    ui.IsWindowVisible.argtypes = [w.HWND]
    ui.PostThreadMessageW.argtypes = [w.DWORD, w.UINT, w.WPARAM, w.LPARAM]
    k.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, c.POINTER(Counters), w.DWORD]
    k.GetProcessTimes.argtypes = [w.HANDLE] + [c.POINTER(c.c_uint64)] * 4
    k.PeekNamedPipe.argtypes = [w.HANDLE, c.c_void_p, w.DWORD, c.POINTER(w.DWORD),
                                c.POINTER(w.DWORD), c.POINTER(w.DWORD)]
    return ui, k


def check_login_absent():
    import winreg
    for subkey in ["Run", r"Explorer\StartupApproved\Run"]:
        path = "Software\\Microsoft\\Windows\\CurrentVersion\\" + subkey
        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as key:
                winreg.QueryValueEx(key, "LifeOS.Rewind")
        except FileNotFoundError:
            continue
        raise RuntimeError("LifeOS login entry present, refusing to continue")


def verify(raw, release):
    packed_size(release)
    meta = json.loads((release / "UPX.json").read_text(encoding="utf-8-sig"))
    require(meta["commit"] == os.environ["GITHUB_SHA"], "Unexpected build commit")
    require((release / "SHA256SUMS").read_text("ascii").split() ==
            [meta["packed_sha256"], "LifeOS.exe"], "Unexpected package manifest")
    require(raw.stat().st_size == meta["original_bytes"] and
            hashlib.sha256(raw.read_bytes()).hexdigest() == meta["original_sha256"],
            "Original EXE does not match this UPX build")
    return meta


def profile(home):
    # Deliberately do not inherit the workflow credentials or LIFEOS_MCP_GRANT.
    keep = "SYSTEMROOT WINDIR SYSTEMDRIVE COMSPEC OS PROCESSOR_ARCHITECTURE NUMBER_OF_PROCESSORS"
    env = {k: os.environ[k] for k in keep.split() if k in os.environ}
    env.update(USERPROFILE=str(home), HOME=str(home), LOCALAPPDATA=str(home / "local"),
               APPDATA=str(home / "roaming"), TMP=str(home), TEMP=str(home))
    Path(env["APPDATA"]).mkdir()
    root = Path(env["LOCALAPPDATA"]) / "LifeOS" / "Rewind"
    root.mkdir(parents=True)
    archive = root / "history.db"
    with contextlib.closing(sqlite3.connect(archive)) as db:
        db.executescript("CREATE TABLE options(id INTEGER PRIMARY KEY,v INTEGER);"
                         "INSERT INTO options VALUES(1,1);")
    (root / "updates.json").write_text('{"auto":false,"autoDownload":false,"mirror":""}',
                                       encoding="utf-8")
    return env, archive


def verify_profile(archive):
    with contextlib.closing(sqlite3.connect(archive.as_uri() + "?mode=ro", uri=True)) as db:
        for sql, expected in [("SELECT v FROM options WHERE id=1", 1),
                              ("SELECT COUNT(*) FROM frames", 0),
                              ("PRAGMA integrity_check", "ok")]:
            require(db.execute(sql).fetchone() == (expected,), "Paused/empty database check failed")
    settings = json.loads(archive.with_name("updates.json").read_text(encoding="utf-8"))
    require(settings["auto"] is False and settings["autoDownload"] is False, "Updater enabled")
    check_login_absent()


def snapshot(k, p):
    require(p.poll() is None, "Process exited during sampling")
    h = int(p._handle)
    m = Counters(cb=c.sizeof(Counters))
    times = [c.c_uint64() for _ in range(4)]
    if not k.K32GetProcessMemoryInfo(h, c.byref(m), m.cb) or not k.GetProcessTimes(
            h, *(c.byref(t) for t in times)):
        raise c.WinError(c.get_last_error())
    require(0 < m.private_ws <= m.ws and m.commit > 0, "EX2 private WS missing")
    return {"pid": p.pid, "ws": m.ws, "private_ws": m.private_ws, "commit": m.commit,
            "cpu_ms": (times[2].value + times[3].value) / 10000}


def handshake(k, p, version):
    import msvcrt
    messages = [
        {"id": 1, "method": "initialize",
         "params": {"protocolVersion": "2025-11-25", "capabilities": {},
                    "clientInfo": {"name": "offline-study", "version": "1"}}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/list", "params": {}},
    ]
    wire = b"".join(json.dumps({"jsonrpc": "2.0", **m}).encode() + b"\n" for m in messages)
    require(p.stdin.write(wire) == len(wire), "Incomplete MCP request")
    p.stdin.flush()
    # Peek before every read so a broken child cannot hang the job.
    handle = msvcrt.get_osfhandle(p.stdout.fileno())
    deadline = time.monotonic() + 12
    data = bytearray()
    while data.count(b"\n") < 2:
        require(p.poll() is None and time.monotonic() < deadline, "MCP startup failed")
        available = w.DWORD()
        if not k.PeekNamedPipe(handle, None, 0, None, c.byref(available), None):
            raise c.WinError(c.get_last_error())
        if not available.value:
            time.sleep(.01)
            continue
        data.extend(os.read(p.stdout.fileno(), min(65536, available.value)))
        require(len(data) <= 512 * 1024, "Unexpected MCP response size")
    first, listing = map(json.loads, data.splitlines())
    require(first["id"] == 1 and first["result"]["protocolVersion"] == "2025-11-25"
            and first["result"]["serverInfo"] == {"name": "lifeos", "version": version}
            and listing["id"] == 2 and listing["result"]["tools"], "Invalid MCP initialization")


@contextlib.contextmanager
def child(exe, env, *args):
    io = sp.PIPE if args else sp.DEVNULL
    start = time.monotonic()
    p = sp.Popen([str(exe), *args], cwd=exe.parent, env=env, bufsize=0,
                 stdin=io, stdout=io, stderr=sp.DEVNULL)
    try:
        yield p, start
        if args:
            p.stdin.close()  # EOF on stdio is the normal shutdown path.
        require(p.wait(timeout=12) == 0, "Unexpected process exit")
    finally:
        if p.poll() is None:
            p.terminate()
            p.wait(timeout=5)
        for pipe in (p.stdin, p.stdout):
            if pipe:
                pipe.close()


def window(ui):
    return ui.FindWindowW("LifeOS.Rewind.4", "LifeOS")


def tray_thread(ui, tray):
    hwnd = window(ui)
    pid = w.DWORD()
    tid = ui.GetWindowThreadProcessId(hwnd, c.byref(pid)) if hwnd else 0
    require(tray.poll() is None and tid and pid.value == tray.pid and not ui.IsWindowVisible(hwnd),
            "Expected the launched tray PID with its hidden LifeOS window")
    return tid


def run(ui, k, source, digest, version):
    check_login_absent()
    require(not window(ui), "A LifeOS instance is already present")
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp).resolve()
        env, archive = profile(home)
        exe = home / "LifeOS.exe"
        image = source.read_bytes()
        require(hashlib.sha256(image).hexdigest() == digest, "Test image changed")
        exe.write_bytes(image)
        stages, launches = [], []
        with child(exe, env) as (tray, started):
            while not window(ui) or not archive.with_name("history.db-shm").exists():
                require(tray.poll() is None and time.monotonic() - started < 20, "Tray startup failed")
                time.sleep(.01)
            tray_thread(ui, tray)
            startup = round((time.monotonic() - started) * 1000, 2)

            def sample(*clients):
                rows = []
                start = time.monotonic()
                for seconds in (2, 3, 4):
                    time.sleep(max(0, start + seconds - time.monotonic()))
                    tray_thread(ui, tray)
                    rows.append({"t": round(time.monotonic() - start, 3),
                                 "tray": snapshot(k, tray),
                                 "bridges": [snapshot(k, c) for c in clients]})
                stages.append({"count": len(clients), "samples": rows})

            @contextlib.contextmanager
            def bridge(client):
                with child(exe, env, "--mcp", "--client", client) as (p, at):
                    handshake(k, p, version)
                    launches.append({"pid": p.pid, "client": client,
                                     "ready_ms": round((time.monotonic() - at) * 1000, 2)})
                    yield p

            sample()
            with bridge("codex") as first:
                sample(first)
                with bridge("workbuddy") as second:
                    sample(first, second)
                sample(first)
            sample()
            require(ui.PostThreadMessageW(tray_thread(ui, tray), 0x0012, 0, 0), "WM_QUIT failed")
        verify_profile(archive)
        return {"tray_ready_ms": startup, "bridges": launches, "stages": stages}


def summarize(runs):
    result = dict(tray_ready_ms=median(r["tray_ready_ms"] for r in runs),
                  bridge_ready_ms=median(b["ready_ms"] for r in runs for b in r["bridges"]))
    for count in (0, 1, 2):
        rows = [s for r in runs for stage in r["stages"] if stage["count"] == count
                for s in stage["samples"]]
        # Private pages and private commit are additive. Shared code pages may
        # appear in several PIDs, so never add the full working sets.
        result[str(count)] = {
            key: round(median(sum(p[key] for p in [row["tray"], *row["bridges"]])
                              for row in rows) / 1048576, 3)
            for key in ("private_ws", "commit")
        }
        result[str(count)]["tray_ws"] = round(median(s["tray"]["ws"] for s in rows) / 1048576, 3)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--raw", type=Path, default=Path("target/release/lifeos.exe"))
    parser.add_argument("--release", type=Path, default=Path("release"))
    parser.add_argument("--out", type=Path, default=Path("target/study-processes.json"))
    args = parser.parse_args()
    ui, k = win_api()
    meta = verify(args.raw, args.release)
    sources = {"original": args.raw, "packed": args.release / "LifeOS.exe"}
    order = ["original", "packed", "packed", "original"]
    runs = {name: [] for name in sources}
    for name in order:
        row = run(ui, k, sources[name], meta[name + "_sha256"], meta["version"])
        runs[name].append(row)
        print(name, "paused", row["tray_ready_ms"], "ms, verified 0/1/2/1/0 bridges", flush=True)
    summary = {name: summarize(v) for name, v in runs.items()}
    result = {"build": meta, "order": order, "scope": "Hidden paused tray + idle MCP stdio only. "
              "No recording, user profile, grants, tools/call or model requests. "
              "Tray startup to hidden window + DB open. MCP startup to initialize + tools/list.",
              "units": "Runs: bytes, cumulative CPU ms, sample t in seconds. "
              "Summary: median MiB per bridge count (private values sum PIDs); startup ms.",
              "summary": summary, "runs": runs}
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, separators=(",", ":")), encoding="utf8")
    print("LIFEOS_PROCESS_STUDY", json.dumps(summary, separators=(",", ":")))


if __name__ == "__main__":
    main()
