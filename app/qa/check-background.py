"""Exercise the shipped batch file and sampler without opening a real desktop."""
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile

KIT = Path(__file__).resolve().parents[1] / "target" / "hardware"


def launch(folder, page, status, message, name="BACKGROUND"):
    # A separate console lets chcp exercise the real code page even on CI.
    result = subprocess.run(
        [os.environ["COMSPEC"], "/d", "/v:on", "/c",
         f"chcp {page} >nul && {name}.cmd --quiet"],
        cwd=folder, capture_output=True, stdin=subprocess.DEVNULL,
        creationflags=subprocess.CREATE_NEW_CONSOLE, timeout=155,
    )
    out = result.stdout.decode("ascii", errors="replace")
    if result.returncode != status or result.stderr or message not in out:
        raise RuntimeError(f"cmd CP{page}: {result.returncode}, {out!r}, {result.stderr!r}")
    print(f"{name}.cmd CP{page} exit {status}: {message}", flush=True)


def validate_html(html):
    summary, _, detail = html.partition("<details>")
    rows = re.findall(r"<tr( class=over)?>" + r"<td>([0-9.]+)" * 6, detail)
    values = [list(map(float, row[1:])) for row in rows]
    over = [bool(row[0]) for row in rows]
    if len(values) != 120 or values[-1][0] < 120:
        raise RuntimeError("Missing or incomplete 120-second sample window")
    if any(not 500 <= r[1] <= 1500 or (r[3] != 2 and mark != (r[3] > 2))
           for mark, r in zip(over, values)):
        raise RuntimeError("Invalid background intervals or spike flags")
    minute = re.search(r"最差连续 60 秒 ([0-9.]+)%", summary)
    share = re.search(r"CPU 时间的 ([0-9.]+)%.*?消耗了 ([0-9.]+)%", summary)
    if not minute or not share or any(float(v) > 100 for v in share.groups()):
        raise RuntimeError("Missing or invalid peak CPU measurements")
    duration = sum(r[1] for r in values)
    cpu = sum(r[3] * r[1] for r in values) / duration
    p95 = sorted(r[3] for r in values)[113]
    ws = sum(r[4] * r[1] for r in values) / duration
    for label, value, limit in (("CPU ", max(cpu, p95, float(minute[1])), 2), ("工作集", ws, 120)):
        passed = label + "达标" in summary
        failed = label + "未达标" in summary
        # The report rounds raw counters to three decimal places for display.
        if passed == failed or (abs(value - limit) > .001 and passed != (value <= limit)):
            raise RuntimeError(f"Inconsistent {label}status in background report")
    if f"单次超过 2% 的样本 {sum(over)} / 120" not in summary:
        raise RuntimeError("Wrong number of high CPU samples")


def check(folder):
    for file in KIT.glob("*.cmd"):
        data = file.read_bytes()
        if not data.isascii() or b"\n" in data.replace(b"\r\n", b"") or b"chcp" in data.lower():
            raise RuntimeError(f"Expected code-page independent ASCII/CRLF: {file.name}")
    for name in ("BACKGROUND", "OFFICE", "QUICK", "COVERAGE"):
        shutil.copy2(KIT / f"{name}.cmd", folder)
    report = folder / "LifeOS-100-rc2-background.html"
    for name in ("BACKGROUND", "OFFICE", "QUICK", "COVERAGE"):
        launch(folder, 936, 2, "Extract the full", name)
    shutil.copy2(KIT / "LifeOS-QA.exe", folder)
    report.write_bytes(b"prior report")
    for cp in (936, 65001, 437):
        for name in ("BACKGROUND", "OFFICE"):
            launch(folder, cp, 10, "Start LifeOS.exe from this folder first.", name)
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
            launch(folder, 936, 0, "Saved LifeOS-100-rc2-background.html")
        finally:
            idle.terminate()
    html = report.read_text(encoding="utf-8")
    validate_html(html)
    if str(folder) in html:
        raise RuntimeError("Unexpected path in background report")
    print("Background CLI verified with 120 real samples in a Unicode path.", flush=True)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="LifeOS 测试 (QA) & ! ") as tmp:
        check(Path(tmp))
