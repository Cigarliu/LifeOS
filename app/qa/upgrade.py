"""Real Windows 0.9.1 -> 0.9.2 upgrade gate, only on a clean hosted runner.

Run from app/ after installer/verify.ps1. Download the two x64 artifacts of
run 52688212283 to target/previous/{installer,portable} and check out its
commit separately. The checkout is never modified. Only the isolated test
copy has access to the local simulated release, never the production app.
"""
import argparse
import contextlib
import ctypes
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

APP = Path(__file__).resolve().parents[1]
TARGET = APP / "target"
BASE = "9d1c023405713f087d50f48b0be5d3d47ed98787"
OLD_SETUP = "d16663b5b2cc6ab916adc2b56dd865e4c6686dc2a96246d84ddadaec7c17850b"
OLD_EXE = "22654bb191913eefe9a64ce564770b2496a7eb51e76a03cdf42c22056e187cdb"
VERSION = "0.9.2"
KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LifeOS.Rewind_is1"
SILENT = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def artifact(path, commit, pin=None):
    sidecar = path.with_name("SHA256SUMS").read_text("ascii").split()
    actual = digest(path)
    require(path.with_name("COMMIT").read_text("ascii").strip() == commit, f"Wrong commit: {path}")
    require(sidecar == [actual, path.name] and (not pin or actual == pin), f"Wrong SHA256: {path}")
    if path.name == "LifeOS.exe":
        version = "0.9.1" if pin else VERSION
        marker = f"{version} · {commit[:8]}".encode()
        require(marker in path.read_bytes(), f"Missing diagnostic build ID {marker!r}: {path}")
    return actual


def build_driver(source, temp):
    # Export only tracked files at the exact CI commit, excluding any local edits.
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
    require(commit == BASE, "Unexpected previous-source commit")
    archive = temp / "source.zip"
    subprocess.run(["git", "archive", "--format=zip", "-o", archive, BASE, "app", "win"],
                   cwd=source, check=True)
    shutil.unpack_archive(archive, temp)
    with (temp / "app/src/updater/host.rs").open("ab") as f:
        f.write(b"\n" + (APP / "qa/upgrade.rs").read_bytes())
    data = subprocess.check_output(
        ["cargo", "test", "--locked", "--bin", "lifeos", "--no-run",
         "--message-format=json-render-diagnostics"],
        cwd=temp / "app", env=dict(os.environ, GITHUB_SHA=BASE), timeout=1000)
    exe, = (Path(msg["executable"]) for msg in map(json.loads, data.splitlines())
            if msg.get("executable") and msg["target"]["name"] == "lifeos"
            and msg["profile"]["test"])
    return exe


def driver(exe, name, folder, env):
    subprocess.run([exe, "--ignored", "--exact", f"updater::host::upgrade::{name}",
                    "--nocapture"], cwd=folder, env=env, check=True, timeout=90)


@contextlib.contextmanager
def local_release(assets):
    bodies = {}
    meta = {"draft": False, "prerelease": False, "tag_name": f"v{VERSION}", "assets": []}
    for kind, path in assets.items():
        name = f"LifeOS-{VERSION}-{kind}-x64.exe"
        bodies["/" + name] = path.read_bytes()
        meta["assets"].append({
            "name": name, "size": path.stat().st_size, "state": "uploaded",
            "digest": "sha256:" + digest(path),
            "browser_download_url": f"https://github.com/Cigarliu/LifeOS/releases/download/v{VERSION}/{name}",
        })
    bodies["/latest"] = json.dumps(meta).encode()

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in bodies:
                self.send_error(404)
                return
            body = bodies[self.path]
            self.send_response(200)
            self.send_header("Content-Type", "application/json" if self.path == "/latest"
                             else "application/octet-stream")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        try:
            yield str(server.server_port)
        finally:
            server.shutdown()
            worker.join()


def snapshot(root):
    # Compare actual encrypted records, allowing unrelated startup housekeeping.
    history = root / "history.db"
    with contextlib.closing(sqlite3.connect(history.as_uri() + "?mode=rw", uri=True)) as db:
        require(db.execute("PRAGMA integrity_check").fetchall() == [("ok",)], "Corrupt archive")
        rows = {}
        for table in ("frames", "words", "stars", "apps"):
            row, = db.execute(f"SELECT * FROM {table}").fetchall()
            rows[table] = hashlib.sha256(repr(row).encode()).hexdigest()
        prefs = dict(db.execute("SELECT id,v FROM options WHERE id IN (1,5,7)"))
        require(prefs.get(1) == 1 and prefs.get(5) == 30 and not prefs.get(7), "Capture settings changed")
    settings = json.loads((root / "updates.json").read_bytes())
    require(settings["auto"] is False and settings["mirror"] == "https://mirror.invalid/qa/",
            "Old opt-out or mirror preference lost")
    return rows


def wait_for(probe, description, seconds=30):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = probe()
        if result:
            return result
        time.sleep(0.1)
    raise TimeoutError(description)


def observe(exe, root, expected, launched=None):
    # The resident window is hidden in paused mode. Identify it and its process
    # before posting WM_QUIT to that thread, so the worker closes SQLite normally.
    import _winapi
    from ctypes import wintypes as w

    ui = ctypes.WinDLL("user32", use_last_error=True)
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    ui.FindWindowW.argtypes = [w.LPCWSTR, w.LPCWSTR]
    ui.FindWindowW.restype = w.HWND
    ui.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
    kernel.QueryFullProcessImageNameW.argtypes = [w.HANDLE, w.DWORD, w.LPWSTR, ctypes.POINTER(w.DWORD)]
    hwnd = wait_for(lambda: ui.FindWindowW("LifeOS.Rewind.4", "LifeOS"), f"No resident window: {exe}")
    pid = w.DWORD()
    tid = ui.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    require(tid and (not launched or pid.value == launched.pid), "Wrong resident PID")
    handle = _winapi.OpenProcess(0x101000, False, pid.value)  # SYNCHRONIZE | QUERY_LIMITED_INFORMATION
    try:
        path = ctypes.create_unicode_buffer(32768)
        n = w.DWORD(len(path))
        require(kernel.QueryFullProcessImageNameW(handle, 0, path, ctypes.byref(n)) and
                Path(path.value).samefile(exe), f"Unexpected process image: {path.value}")
        try:
            require(digest(exe) == expected, "Wrong running payload")
            wait_for(lambda: (root / "history.db-wal").exists() and
                     (root / "history.db-shm").exists(), "App did not reopen archive")
            require(_winapi.WaitForSingleObject(handle, 750) == 258, "App exited during startup")
        finally:
            require(ui.PostThreadMessageW(tid, 0x0012, 0, 0), "WM_QUIT failed")
            require(_winapi.WaitForSingleObject(handle, 30000) == 0, "App shutdown timed out")
        require(_winapi.GetExitCodeProcess(handle) == 0, "Resident failed")
        if launched:
            require(launched.wait(timeout=5) == 0, "Unexpected exit status")
        return pid.value
    finally:
        _winapi.CloseHandle(handle)


def registration():
    import winreg

    try:
        entry = winreg.OpenKey(winreg.HKEY_CURRENT_USER, KEY)
    except FileNotFoundError:
        return None
    with entry:
        return (winreg.QueryValueEx(entry, "DisplayVersion")[0],
                Path(winreg.QueryValueEx(entry, "InstallLocation")[0]))


def exercise(kind, harness, temp, old_setup, old_exe, assets, hashes):
    setup = kind == "Setup"
    work = temp / kind
    work.mkdir()
    # Inno Setup uses the actual per-user profile. Portable gets an isolated
    # LOCALAPPDATA. Neither path may have any preexisting app data.
    local = Path(os.environ["LOCALAPPDATA"]) if setup else work
    profile = local / "LifeOS"
    root = profile / "Rewind"
    profile.mkdir()
    root.mkdir()
    (root / "upgrade-fixture").touch()
    env = dict(os.environ, LOCALAPPDATA=str(local))
    driver(harness, "seed", work, env)
    original = snapshot(root)
    folder = local / "Programs/LifeOS" if setup else work / "portable"
    exe = folder / "LifeOS.exe"
    if setup:
        require(not folder.exists() and registration() is None, "Existing installation")
        subprocess.run([old_setup, *SILENT, "/SP-"], timeout=90, check=True)
        require(registration() == ("0.9.1", folder), "Wrong initial install registration")
    else:
        folder.mkdir()
        shutil.copyfile(old_exe, exe)
    require(digest(exe) == OLD_EXE, "Old installation does not match pinned release")
    require(not (root / "history.db-wal").exists(), "Unexpected initial WAL")
    previous = subprocess.Popen([exe], cwd=folder, env=env)
    before = observe(exe, root, OLD_EXE, previous)
    require(snapshot(root) == original, "Legacy app changed the synthetic records")
    require(not (root / "history.db-wal").exists(), "Legacy database still in use")

    if not setup:
        # The released binary contacts the fixed GitHub endpoint only. Run the
        # old source test host at its exact path for the actual in-use swap.
        shutil.copyfile(harness, exe)
    with local_release(assets) as port:
        driver(harness if setup else exe, "transfer", work, dict(
            env, UPGRADE_KIND=kind, UPGRADE_PORT=port, UPGRADE_SHA256=hashes[kind]))
    if setup:
        verified = work / "verified-setup.exe"
        require(digest(verified) == hashes[kind], "Wrong verified Setup payload")
        subprocess.run([verified, *SILENT, "/SP-", "/LIFEOSUPDATE=1"], timeout=90, check=True)
        require(registration() == (VERSION, folder), "Setup did not upgrade in place")
    # No manual fallback launch. Only [Run] or Install::launch can pass this step.
    after = observe(exe, root, hashes["Portable"])
    require(snapshot(root) == original, "Upgrade changed the synthetic records")
    if setup:
        subprocess.run([folder / "unins000.exe", *SILENT], timeout=90, check=True)
        wait_for(lambda: not folder.exists() and registration() is None, "Uninstall incomplete")
        require(snapshot(root) == original, "Uninstall removed history")
    driver(harness, "reopen", work, env)
    return {
        "legacy_pid": before, "restarted_pid": after, "automatic_restart": True,
        "transport": "loopback release metadata and payloads, bad SHA-256 rejected",
        "installation": ("verified Setup, unattended /LIFEOSUPDATE=1" if setup
                         else "0.9.1 source test host Install::launch self-replacement"),
        "retained": original, "dpapi_readback": True, "paused": True, "updates_opt_out": True,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    args = parser.parse_args()
    require(sys.platform == "win32" and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "This test requires a clean disposable GitHub-hosted Windows runner")
    old_setup = TARGET / "previous/installer/LifeOS-0.9.1-Setup-x64.exe"
    old_exe = TARGET / "previous/portable/LifeOS.exe"
    artifact(old_setup, BASE, OLD_SETUP)
    artifact(old_exe, BASE, OLD_EXE)
    assets = {"Setup": TARGET / f"installer/LifeOS-{VERSION}-Setup-x64.exe",
              "Portable": APP / "release/LifeOS.exe"}
    commit = os.environ["GITHUB_SHA"]
    hashes = {kind: artifact(path, commit) for kind, path in assets.items()}
    require(hashes["Portable"] != OLD_EXE and hashes["Setup"] != OLD_SETUP, "Stale payload")
    report = {"previous": {"version": "0.9.1", "run": 52688212283, "commit": BASE,
                           "Setup": OLD_SETUP, "Portable": OLD_EXE},
              "target": {"version": VERSION, "commit": commit, **hashes}}
    with tempfile.TemporaryDirectory(prefix="upgrade-") as tmp:
        temp = Path(tmp)
        harness = build_driver(args.source.resolve(), temp)
        for kind in assets:
            report[kind] = exercise(kind, harness, temp, old_setup, old_exe, assets, hashes)
            print(f"{kind} passed", report[kind], flush=True)
    (TARGET / "upgrade.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
