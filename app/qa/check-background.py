"""Exercise the shipped batch file and sampler without opening a real desktop."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

KIT = Path(__file__).resolve().parents[1] / "target" / "hardware"


def launch(folder, page, status, message):
    # A separate console lets chcp exercise the real code page even on CI.
    result = subprocess.run(
        [os.environ["COMSPEC"], "/d", "/v:on", "/c",
         f"chcp {page} >nul && BACKGROUND.cmd --quiet"],
        cwd=folder, capture_output=True, stdin=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NEW_CONSOLE, timeout=155,
    )
    out = result.stdout.decode("ascii", errors="replace")
    if result.returncode != status or result.stderr or message not in out:
        raise RuntimeError(f"cmd CP{page}: {result.returncode}, {out!r}, {result.stderr!r}")
    print(f"BACKGROUND.cmd CP{page} exit {status}: {message}", flush=True)


def check(folder):
    for file in KIT.glob("*.cmd"):
        data = file.read_bytes()
        if not data.isascii() or b"\n" in data.replace(b"\r\n", b"") or b"chcp" in data.lower():
            raise RuntimeError(f"Expected code-page independent ASCII/CRLF: {file.name}")
    shutil.copy2(KIT / "BACKGROUND.cmd", folder)
    report = folder / "LifeOS-051-background.html"
    launch(folder, 936, 2, "Extract the full")
    shutil.copy2(KIT / "LifeOS-QA.exe", folder)
    report.write_bytes(b"prior report")
    for cp in (936, 65001, 437):
        launch(folder, cp, 10, "Start LifeOS.exe from this folder first.")
        if report.read_bytes() != b"prior report":
            raise RuntimeError("Failed run replaced an earlier report")

    # Give the real sampler a known, idle target in the same folder and session.
    # No recording instance, UI, personal archive or privileged handles needed.
    (folder / "idle.rs").write_text(
        "fn main(){std::thread::sleep(std::time::Duration::from_secs(170));}",
        encoding="ascii",
    )
    subprocess.run(["rustc", "idle.rs", "-o", "LifeOS.exe"], cwd=folder, check=True)
    with subprocess.Popen([str(folder / "LifeOS.exe")], cwd=folder) as idle:
        try:
            launch(folder, 936, 0, "Saved LifeOS-051-background.html")
        finally:
            idle.terminate()
    html = report.read_text(encoding="utf-8")
    rows = re.findall(r'<tr(?: class=over)?><td>[0-9.]+<td>', html.split("<details>")[-1])
    if len(rows) != 120 or "最差连续 60 秒" not in html or str(folder) in html:
        raise RuntimeError("Incomplete or unexpected background report")
    print("Background CLI verified with 120 real samples in a Unicode path.", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="LifeOS 测试 (QA) & ! ") as tmp:
        check(Path(tmp))
