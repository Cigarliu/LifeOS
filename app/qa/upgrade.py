"""Real Windows 0.9.1 / 0.9.2 / 0.9.7 / 0.9.8 / 0.9.9 / 1.0.0 / 1.1.0 / 1.2.0 -> 1.3.0 upgrade gate on a clean hosted runner.

Run from app/ after installer/verify.ps1. Download the two x64 artifacts of
one pinned run to target/previous/{installer,portable} and check out
its commit separately. The checkout is never modified. Only the isolated test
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
import re
import shutil
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time

APP = Path(__file__).resolve().parents[1]
TARGET = APP / "target"
PREVIOUS = {
    "0.9.1": {
        "version": "0.9.1", "run": 52688212283,
        "commit": "9d1c023405713f087d50f48b0be5d3d47ed98787",
        "Setup": "d16663b5b2cc6ab916adc2b56dd865e4c6686dc2a96246d84ddadaec7c17850b",
        "Portable": "22654bb191913eefe9a64ce564770b2496a7eb51e76a03cdf42c22056e187cdb",
    },
    "0.9.2": {
        "version": "0.9.2", "run": 52708399373,
        "commit": "23266b4e957c631ea81ada8a46703b3022f5cd68",
        "Setup": "48b4c9f8ebbb025fcd48dcd37c63b9e902f20646d456aac1c236730c19081b3c",
        "Portable": "8993aa2849c129a7edc8e78ee5bf1bf319f3af8afb23b99da0a4196b68062e82",
    },
    "0.9.7": {
        "version": "0.9.7", "run": 52731327585,
        "commit": "a7f75d8fd16520dd9233afa9ccd1edb8db223e47",
        "Setup": "34d9e790a227add3b1a0402cdd2b3a188ea48246bb363f6484cfab6ddba0da94",
        "Portable": "a8884f8cd262c35b3c6fc1749184e128f0e1509dee8f9aa92b4d491331c21e2c",
    },
    "0.9.8": {
        "version": "0.9.8", "run": 52741728210,
        "commit": "25604a899e06e196488df2642064a986f74a4565",
        "Setup": "479c772ea5b0ddada306c50ead65c79d968cd6ec29722518d3936f39476da960",
        "Portable": "daebdf5ed85565406e9f0eaaa210d5e1127167392e911e0f2389705c8f833870",
    },
    "0.9.9": {
        "version": "0.9.9", "run": 52771145322,
        "commit": "5f1fa7821c5cb92805e43d9881c3f930fb2dc3b9",
        "Setup": "639820c590ae4e384a660a7db499ab7f92345e0dc7073c5d921ea1849d772b42",
        "Portable": "75b16400c69975c356a8bb95fcae7756792612e2efb2bd76301f02e3d1d0a3cf",
    },
    "1.0.0": {
        "version": "1.0.0", "run": 52892808958,
        "commit": "1a87d8f5e2079683fa492cdcc0426babb5bb3690",
        "Setup": "7f180393311ce85094b06507c1790df069c715f32fba3750827515b00c7102ae",
        "Portable": "9d6a7a9f78b1f67e78c4da2e6ed3bf60d20e395e2bc2bfa47688b17e494b8f00",
    },
    "1.1.0": {
        "version": "1.1.0", "run": 52905226363,
        "commit": "835ed6189cc5724e71a97df49ae96dff7e0d2a8d",
        "Setup": "a46f9ce7ec7165780b4c3781205b17fb176e4760e003a2c3c50a6257ef303d8d",
        "Portable": "7299cf8d5d30d3d450ae22d64d0152aac2578eea5b5fd48f0094532e56419414",
    },
    "1.2.0": {
        "version": "1.2.0", "run": 52921258875,
        "commit": "36db3a0e44782abbe82614a61b33d8bf35de4072",
        "Setup": "f6227efbf518704539c311187e7c443a3b598d1ad47b6326e1f8e3b4ef2388d4",
        "Portable": "a7d2ab9e080a9d926423e9b4fa4f918dc51865bc3182abeb71b1adbc9549adc9",
    },
}
VERSION = "1.3.0"
# Use a disposable key only on the loopback upgrade fixture.
MIRROR_VERSION = VERSION.split("-")[0]
KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LifeOS.Rewind_is1"
RUN = r"Software\Microsoft\Windows\CurrentVersion\Run"
APPROVED = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"
RUN_NAME = "LifeOS.Rewind"
SILENT = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def artifact(path, commit, pin=None, version=VERSION):
    sidecar = path.with_name("SHA256SUMS").read_text("ascii").split()
    actual = digest(path)
    require(path.with_name("COMMIT").read_text("ascii").strip() == commit, f"Wrong commit: {path}")
    require(sidecar == [actual, path.name] and (not pin or actual == pin), f"Wrong SHA256: {path}")
    if path.name == "LifeOS.exe":
        marker = f"{version} · {commit[:8]}".encode()
        if version in (VERSION, "0.9.9", "1.0.0", "1.1.0", "1.2.0"):
            # The packaging gate verified the ID twice, before compression and
            # after unpacking. Bind that evidence to this exact packed payload.
            info = json.loads(path.with_name("UPX.json").read_text("utf-8"))
            require(info["version"] == version and info["commit"] == commit
                    and info["restored_build_id"] == marker.decode()
                    and info["packed_sha256"] == actual
                    and info["packed_bytes"] == path.stat().st_size < info["original_bytes"]
                    and b"UPX!" in path.read_bytes(), "Packed diagnostic build ID mismatch")
        else:
            require(marker in path.read_bytes(), f"Missing diagnostic build ID {marker!r}: {path}")
    return actual


def build_driver(source, temp, previous, public_key):
    # Export only tracked files at the exact CI commit, excluding any local edits.
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=source, text=True).strip()
    require(commit == previous["commit"], "Unexpected previous-source commit")
    archive = temp / "source.zip"
    subprocess.run(["git", "archive", "--format=zip", "-o", archive, commit, "app", "win"],
                   cwd=source, check=True)
    shutil.unpack_archive(archive, temp)
    with (temp / "app/src/updater/host.rs").open("ab") as f:
        f.write(b"\n" + (APP / "qa/upgrade.rs").read_bytes())
    version = previous["version"]
    protocol = APP / ("qa/upgrade-091.rs" if version == "0.9.1" else "qa/upgrade-092.rs")
    target = temp / "app/src/updater/upgrade-protocol.rs"
    shutil.copyfile(protocol, target)
    tests_to_check = ["seed", "transfer", "reopen"]
    if version in ("0.9.8", "0.9.9", "1.0.0", "1.1.0", "1.2.0"):
        # Use the pinned release's real settings implementation from the
        # installed path, in the same test build that exercises its updater.
        with target.open("ab") as f:
            f.write(b"\n" + (APP / "qa/upgrade-login.rs").read_bytes())
        tests_to_check.append("login")
    data = subprocess.check_output(
        ["cargo", "test", "--locked", "--bin", "lifeos", "--no-run",
         "--message-format=json-render-diagnostics"],
        cwd=temp / "app", env=dict(os.environ, GITHUB_SHA=commit, UPGRADE_VERSION=version,
                                    LIFEOS_UPDATE_PUBLIC_KEY=public_key), timeout=1000)
    exe, = (Path(msg["executable"]) for msg in map(json.loads, data.splitlines())
            if msg.get("executable") and msg["target"]["name"] == "lifeos"
            and msg["profile"]["test"])
    tests = subprocess.check_output([exe, "--ignored", "--list"], cwd=temp, text=True)
    for name in tests_to_check:
        expected = f"updater::host::upgrade::{name}: test"
        require(tests.splitlines().count(expected) == 1, f"Missing test: {name}")
    return exe


def driver(exe, name, folder, env):
    args = [exe, "--ignored", "--exact", f"updater::host::upgrade::{name}", "--nocapture"]
    with subprocess.Popen(args, cwd=folder, env=env) as child:
        try:
            require(child.wait(timeout=90) == 0, f"Failed old updater test: {name}")
            return child.pid
        except subprocess.TimeoutExpired:
            child.kill()
            raise


def sign_fixture(temp, assets):
    # One ephemeral key per disposable runner. Pin only its public half at
    # compile time. Neither the app nor the published artifacts are modified.
    sys.path.insert(0, str(APP / "installer"))
    from manifest import create, Ed25519PrivateKey, b64

    key = Ed25519PrivateKey.generate()
    public = b64(key.public_key().public_bytes_raw())
    folder = temp / "signed"
    folder.mkdir()
    for kind, path in assets.items():
        shutil.copyfile(path, folder / f"LifeOS-{MIRROR_VERSION}-{kind}-x64.exe")
    create(folder, MIRROR_VERSION, (APP / "installer/notes.md").read_text("utf8"), key, public)
    return public, (folder / "latest.json").read_bytes()


@contextlib.contextmanager
def local_release(assets, manifest):
    if manifest:
        prefix = "/https://github.com/Cigarliu/LifeOS/releases/"
        location = prefix + "latest/download/latest.json"
        bodies = {"/valid" + location: manifest}
        tampered = json.loads(manifest)
        tampered["payload"] += " "
        bodies["/corrupt" + location] = json.dumps(tampered).encode()
        for kind, path in assets.items():
            location = prefix + f"download/v{MIRROR_VERSION}/LifeOS-{MIRROR_VERSION}-{kind}-x64.exe"
            content = path.read_bytes()
            bodies["/valid" + location] = content
            bodies["/corrupt" + location] = content[:-1] + bytes([content[-1] ^ 1])
    else:
        bodies = {}
        meta = {"draft": False, "prerelease": False, "tag_name": f"v{MIRROR_VERSION}", "assets": []}
        for kind, path in assets.items():
            name = f"LifeOS-{MIRROR_VERSION}-{kind}-x64.exe"
            bodies["/" + name] = path.read_bytes()
            meta["assets"].append({
                "name": name, "size": path.stat().st_size, "state": "uploaded",
                "digest": "sha256:" + digest(path),
                "browser_download_url": f"https://github.com/Cigarliu/LifeOS/releases/download/v{MIRROR_VERSION}/{name}",
            })
        bodies["/latest"] = json.dumps(meta).encode()

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path not in bodies:
                self.send_error(404)
                return
            body = bodies[self.path]
            self.send_response(200)
            self.send_header("Content-Type", "application/json" if self.path.endswith(("/latest", "/latest.json"))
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
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, KEY) as entry:
            return (winreg.QueryValueEx(entry, "DisplayVersion")[0],
                    Path(winreg.QueryValueEx(entry, "InstallLocation")[0]))
    except FileNotFoundError:
        # The silent installer may still be populating the two values.
        return None


def login_value(path=RUN):
    import winreg

    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as key:
            return winreg.QueryValueEx(key, RUN_NAME)
    except FileNotFoundError:
        return None


def check_login(exe, stage):
    import winreg

    value = login_value()
    require(value is not None, f"{stage}: LifeOS login entry missing")
    command, kind = value
    require(kind == winreg.REG_SZ and command.casefold() == f'"{exe}"'.casefold(),
            f"{stage}: expected only the quoted path to this LifeOS build")
    return command


@contextlib.contextmanager
def clean_login(exe):
    import winreg

    require(sys.platform == "win32" and os.environ.get("GITHUB_ACTIONS") == "true"
            and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "Login tests require a disposable hosted Windows runner")
    require(login_value() is None and login_value(APPROVED) is None,
            "Refusing to replace any pre-existing login entry or Windows approval")
    try:
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN):
            existed = True
    except FileNotFoundError:
        existed = False
    try:
        yield
    finally:
        # Never write StartupApproved. Clean up only this test's own Run
        # value, including after a failed assertion or interrupted upgrade.
        if login_value() is not None:
            check_login(exe, "Cleanup")
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN, 0, winreg.KEY_SET_VALUE) as key:
                winreg.DeleteValue(key, RUN_NAME)
        if not existed:
            try:
                with winreg.OpenKey(winreg.HKEY_CURRENT_USER, RUN) as key:
                    empty = winreg.QueryInfoKey(key)[:2] == (0, 0)
                if empty:
                    winreg.DeleteKey(winreg.HKEY_CURRENT_USER, RUN)
            except FileNotFoundError:
                pass
        require(login_value() is None, "Test login entry left behind")


def seed_login(exe, work, env, version):
    import winreg

    require(login_value() is None, "Legacy install enabled startup without opt-in")
    if version in ("0.9.8", "0.9.9", "1.0.0", "1.1.0", "1.2.0"):
        driver(exe, "login", work, env)
        source = f"pinned {version} startup_setting"
    else:
        with winreg.CreateKeyEx(winreg.HKEY_CURRENT_USER, RUN, 0, winreg.KEY_SET_VALUE) as key:
            winreg.SetValueEx(key, RUN_NAME, 0, winreg.REG_SZ, f'"{exe}"')
        source = "legacy quoted REG_SZ fixture"
    check_login(exe, "Before upgrade")
    return source


def replay_login(exe, root, expected, work, env):
    command = check_login(exe, "After upgrade")
    require(digest(exe) == expected, "Refusing to launch unverified login target")
    require(not (root / "history.db-wal").exists(), "Previous resident still owns the database")
    cwd = work / "unrelated working directory"
    cwd.mkdir()
    # On Windows str (not a sequence) is passed unchanged to CreateProcessW.
    # Replay this exact command without invoking a shell, logging off or rebooting.
    launched = subprocess.Popen(command, cwd=cwd, env=env)
    pid = observe(exe, root, expected, launched)
    check_login(exe, "After login command")
    return pid


def inno_processes(parent, image):
    # The original loader waits for its extracted Inno Setup child. Query
    # only that ancestry. Never select an installer by a global window title.
    query = r"""
    $ErrorActionPreference = 'Stop'
    $loader = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $env:UPGRADE_PARENT" |
                Where-Object { $_.ExecutablePath -eq $env:UPGRADE_IMAGE })
    if ($loader.Count -ne 1) { throw 'Missing or ambiguous 0.9.1 Setup loader' }
    $id = $loader[0].ProcessId
    for ($i = 0; $i -lt 60; $i++) {
        $wizard = @(Get-CimInstance Win32_Process -Filter "ParentProcessId = $id" |
                    Where-Object { $_.ExecutablePath -like '*.tmp' })
        if ($wizard.Count -eq 1) { break }
        Start-Sleep -Milliseconds 200
    }
    if ($wizard.Count -ne 1) { throw 'Missing or ambiguous extracted Inno wizard' }
    @{loader=$id; wizard=$wizard[0].ProcessId; cmd=$loader[0].CommandLine} | ConvertTo-Json -Compress
    """
    data = subprocess.check_output(
        ["pwsh", "-NoProfile", "-NonInteractive", "-Command", query], timeout=40,
        env=dict(os.environ, UPGRADE_PARENT=str(parent), UPGRADE_IMAGE=str(image)))
    info = json.loads(data)
    program, restart, prompt = info["cmd"].rsplit(None, 2)
    require(Path(program.strip('"')) == image and [restart, prompt] == ["/NORESTART", "/SP-"],
            "Unexpected legacy setup command line")
    return info["loader"], info["wizard"]


def wizard_action(text):
    # Only known affirmative navigation buttons in this ISS. In particular,
    # do not confirm any error, overwrite, security or reboot dialog.
    key = re.sub(r"\(&?[a-zA-Z]\)|[& >]", "", text).casefold()
    return {"ok": "language", "确定": "language", "next": "next", "下一步": "next",
            "install": "install", "安装": "install", "finish": "finish", "完成": "finish"}.get(key)


def run_wizard(loader, wizard):
    import _winapi
    from ctypes import wintypes as w

    ui = ctypes.WinDLL("user32", use_last_error=True)
    callback = ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
    ui.EnumWindows.argtypes = [callback, w.LPARAM]
    ui.EnumChildWindows.argtypes = [w.HWND, callback, w.LPARAM]
    ui.GetWindowThreadProcessId.argtypes = [w.HWND, ctypes.POINTER(w.DWORD)]
    ui.GetClassNameW.argtypes = [w.HWND, w.LPWSTR, ctypes.c_int]
    ui.IsWindowVisible.argtypes = ui.IsWindowEnabled.argtypes = [w.HWND]
    ui.SendMessageTimeoutW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM, w.UINT, w.UINT,
                                       ctypes.POINTER(ctypes.c_size_t)]
    ui.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]

    def owned(hwnd):
        owner = w.DWORD()
        ui.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        return owner.value == wizard and ui.IsWindowVisible(hwnd) and ui.IsWindowEnabled(hwnd)

    def windows(parent=None):
        result = []

        @callback
        def visit(hwnd, _):
            if owned(hwnd):
                name = ctypes.create_unicode_buffer(128)
                ui.GetClassNameW(hwnd, name, len(name))
                result.append((hwnd, name.value))
            return True

        if parent:
            ui.EnumChildWindows(parent, visit, 0)
        else:
            ui.EnumWindows(visit, 0)
        return result

    def button():
        for form, cls in windows():
            if cls not in ("TWizardForm", "TSelectLanguageForm"):
                continue
            candidates = []
            for child, control in windows(form):
                if control not in ("TNewButton", "TButton", "Button"):
                    continue
                caption = ctypes.create_unicode_buffer(128)
                size = ctypes.c_size_t()
                if not ui.SendMessageTimeoutW(child, 0x000D, len(caption), ctypes.addressof(caption),
                                              2, 500, ctypes.byref(size)):  # WM_GETTEXT
                    continue
                action = wizard_action(caption.value)
                if action and (action == "language") == (cls == "TSelectLanguageForm"):
                    candidates.append((child, action))
            if len(candidates) == 1:
                return candidates[0]
        return None

    steps = []
    with contextlib.ExitStack() as stack:
        handles = []
        for pid in (loader, wizard):
            handle = _winapi.OpenProcess(0x101000, False, pid)
            stack.callback(_winapi.CloseHandle, handle)
            handles.append(handle)
        deadline = time.monotonic() + 90
        while _winapi.WaitForSingleObject(handles[0], 200) == 258:
            if time.monotonic() >= deadline:
                raise TimeoutError(f"Inno timeout after {steps}, forms: {windows()}")
            choice = button()
            if not choice or choice[1] in steps:
                continue
            hwnd, action = choice
            # BM_CLICK targets exactly one button, with no keyboard, mouse,
            # foreground change or interaction with unrelated processes.
            require(_winapi.WaitForSingleObject(handles[1], 0) == 258 and owned(hwnd),
                    "Inno wizard owner changed")
            require(ui.PostMessageW(hwnd, 0x00F5, 0, 0), "Inno button message failed")
            steps.append(action)
            print(f"Legacy Setup wizard: {action}", flush=True)
        require(_winapi.GetExitCodeProcess(handles[0]) == 0 and "install" in steps,
                f"Interactive Setup failed after {steps}")
    return steps


def exercise(kind, harness, temp, old_setup, old_exe, assets, hashes, previous, manifest, cleanup, prior=None):
    version = previous["version"]
    old_hash = previous["Portable"]
    manual = kind == "Setup" and version == "0.9.1"
    legacy = kind == "LegacySetup"
    setup = kind != "Portable"
    work = temp / kind
    work.mkdir()
    # Reuse only the fixture left by this run's silent uninstall. Portable
    # gets a separate LOCALAPPDATA. Never touch a preexisting user profile.
    local = Path(os.environ["LOCALAPPDATA"]) if setup else work
    profile = local / "LifeOS"
    root = profile / "Rewind"
    env = dict(os.environ, LOCALAPPDATA=str(local))
    marker = root / "upgrade-fixture"
    if legacy:
        require(marker.read_text("ascii") == temp.name and snapshot(root) == prior,
                "Only the previous silent test profile may be reused")
    else:
        profile.mkdir()
        root.mkdir()
        marker.write_text(temp.name, encoding="ascii")
        driver(harness, "seed", work, env)
    original = snapshot(root)
    folder = local / "Programs/LifeOS" if setup else work / "portable"
    exe = folder / "LifeOS.exe"
    cleanup.enter_context(clean_login(exe))
    if setup:
        require(not folder.exists() and registration() is None, "Existing installation")
        subprocess.run([old_setup, *SILENT, "/SP-"], timeout=90, check=True)
        require(registration() == (version, folder), "Wrong initial install registration")
    else:
        folder.mkdir()
        shutil.copyfile(old_exe, exe)
    require(digest(exe) == old_hash, "Old installation does not match pinned release")
    require(not (root / "history.db-wal").exists(), "Unexpected initial WAL")
    launched = subprocess.Popen([exe], cwd=folder, env=env)
    before = observe(exe, root, old_hash, launched)
    require(snapshot(root) == original, "Legacy app changed the synthetic records")
    require(not (root / "history.db-wal").exists(), "Legacy database still in use")

    if not manual:
        # The original app cannot discover an unpublished target. Exercise
        # Install::launch from its exact path in the pinned source test host.
        shutil.copyfile(harness, exe)
    source = seed_login(exe, work, env, version)
    expected = hashes["Setup" if setup else "Portable"]
    with local_release(assets, manifest) as port:
        parent = driver(harness if manual else exe, "transfer", work, dict(
            env, UPGRADE_KIND=kind, UPGRADE_PORT=port, UPGRADE_SHA256=expected))
    extra = {}
    if legacy:
        image = Path((work / "legacy-image.txt").read_text("utf8"))
        name = rf"LifeOS-{re.escape(MIRROR_VERSION)}-{parent}-[0-9]+\.exe"
        require(image.parent == root / "Updates" and re.fullmatch(name, image.name),
                "Unexpected legacy updater image")
        launcher, wizard = inno_processes(parent, image)
        require(digest(exe) == digest(harness), "Installed test host changed unexpectedly")
        shutil.copyfile(old_exe, exe)
        require(digest(exe) == old_hash, "Failed to restore genuine old payload before Install")
        steps = run_wizard(launcher, wizard)
        extra = {"updater_pid": parent, "launcher_pid": launcher, "wizard_pid": wizard, "wizard_steps": steps,
                 "arguments": ["/NORESTART", "/SP-"]}
    elif manual:
        verified = work / "verified-setup.exe"
        require(digest(verified) == hashes[kind], "Wrong verified Setup payload")
        subprocess.run([verified, *SILENT, "/SP-", "/LIFEOSUPDATE=1"], timeout=90, check=True)
    if setup:
        # 0.9.2 hands off to the real silent installer asynchronously.
        wait_for(lambda: registration() == (VERSION, folder), "Setup did not upgrade in place", 90)
    # No manual fallback launch. Only [Run] or Install::launch can pass this step.
    after = observe(exe, root, hashes["Portable"])
    require(snapshot(root) == original, "Upgrade changed the synthetic records")
    login_pid = replay_login(exe, root, hashes["Portable"], work, env)
    require(snapshot(root) == original, "Login changed paused history or preferences")
    if setup:
        subprocess.run([folder / "unins000.exe", *SILENT], timeout=90, check=True)
        # Inno's post-uninstall callback can clear Run just after removing
        # the installation directory. Check all three before fixture cleanup.
        wait_for(lambda: not folder.exists() and registration() is None and login_value() is None,
                 "Uninstall left the installation, registration or login command behind")
        time.sleep(0.5)
        require(login_value() is None, "Uninstall left its own login command behind")
        require(snapshot(root) == original, "Uninstall removed history")
    driver(harness, "reopen", work, env)
    return {
        "legacy_pid": before, "restarted_pid": after, "automatic_restart": True,
        "login": {"source": source, "quoted_run_entry_retained": True,
                  "verified_resident_pid": login_pid, "unrelated_working_directory": True,
                  "uninstall_removed_own_entry": True if setup else None, "real_reboot": False},
        "transport": ("loopback mirror, pinned Ed25519, invalid signature and bad SHA-256 rejected, cache reopened"
                      if manifest else "loopback release metadata and payloads, bad SHA-256 rejected"),
        "installation": {
            "Setup": ("verified Setup, unattended /LIFEOSUPDATE=1" if manual else
                      f"{version} source test host Install::launch unattended /LIFEOSUPDATE=1"),
            "LegacySetup": "0.9.1 source test host Install::launch interactive Setup",
            "Portable": f"{version} source test host Install::launch self-replacement",
        }[kind],
        "retained": original, "dpapi_readback": True, "paused": True, "updates_opt_out": True,
        **extra,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--previous", choices=PREVIOUS, default="0.9.1")
    args = parser.parse_args()
    require(sys.platform == "win32" and os.environ.get("RUNNER_ENVIRONMENT") == "github-hosted",
            "This test requires a clean disposable GitHub-hosted Windows runner")
    previous = PREVIOUS[args.previous]
    old_setup = TARGET / f"previous/installer/LifeOS-{args.previous}-Setup-x64.exe"
    old_exe = TARGET / "previous/portable/LifeOS.exe"
    artifact(old_setup, previous["commit"], previous["Setup"], args.previous)
    artifact(old_exe, previous["commit"], previous["Portable"], args.previous)
    assets = {"Setup": TARGET / f"installer/LifeOS-{VERSION}-Setup-x64.exe",
              "Portable": APP / "release/LifeOS.exe"}
    commit = os.environ["GITHUB_SHA"]
    hashes = {kind: artifact(path, commit) for kind, path in assets.items()}
    require(all(hashes[k] != previous[k] for k in assets), "Stale payload")
    report = {"loopback_tag": MIRROR_VERSION, "previous": previous, "target": {"version": VERSION, "commit": commit, **hashes}}
    with tempfile.TemporaryDirectory(prefix="upgrade-") as tmp:
        temp = Path(tmp)
        public, manifest = "", None
        kinds = ["Setup", "Portable"]
        if args.previous != "0.9.1":
            public, manifest = sign_fixture(temp, assets)
            report["signed_manifest_sha256"] = hashlib.sha256(manifest).hexdigest()
        else:
            kinds.append("LegacySetup")
        harness = build_driver(args.source.resolve(), temp, previous, public)
        for kind in kinds:
            prior = report.get("Setup", {}).get("retained")
            with contextlib.ExitStack() as cleanup:
                report[kind] = exercise(kind, harness, temp, old_setup, old_exe, assets, hashes,
                                        previous, manifest, cleanup, prior)
            print(f"{kind} passed", report[kind], flush=True)
    (TARGET / "upgrade.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
