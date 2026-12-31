"""Run the same isolated, encrypted dual-track fixture on three Windows builds."""
import hashlib
import os
from pathlib import Path
import re
import subprocess
import sys

REVISIONS = {
    "base": "bb34e4d2e7fe5bf0b3a5f95b0eef79b68ae7e2e4",
    "events": "90478249b436016bf9a7a21370cc7f98cf9f2518",
    "candidate": os.environ["GITHUB_SHA"],
}


def run(name, sha):
    folder = Path("kit", name).resolve()
    if (folder / "COMMIT").read_text(encoding="utf-8-sig").strip() != sha:
        raise ValueError(f"wrong revision for {name}")
    manifest = (folder / "SHA256SUMS.txt").read_text(encoding="utf-8-sig")
    for filename in ("COMMIT", "LifeOS.exe", "LifeOS-QA.exe"):
        digest = hashlib.sha256((folder / filename).read_bytes()).hexdigest()
        if not re.search(rf"^{digest} +[*]?{re.escape(filename)}$", manifest, re.I | re.M):
            raise ValueError(f"checksum mismatch: {filename}")
    out = Path("reports", name).resolve()
    out.mkdir(parents=True)
    subprocess.run([str(folder / "LifeOS-QA.exe"), "--stress"], cwd=out,
                   timeout=360, check=True)
    report = "LifeOS-100-rc2-stress.html" if name == "candidate" else "LifeOS-099-stress.html"
    html = (out / report).read_text(encoding="utf-8-sig")
    if not all(s in html for s in ("合成 1080p AVC 双轨，每屏 930 帧", "回放循环 0 次",
                                   "双屏均变化的拖动步数</td><td>40 / 40",
                                   "呼出成功次数</td><td>100 次", "就绪 · 100 个样本")):
        raise ValueError("incomplete playback or mismatched dual frames")
    pairs = dict(re.findall(r"<td>([^<]+)</td><td>([^<]+)</td>", html))
    if float(pairs["持续播放时长"].split()[0]) < 30:
        raise ValueError("short playback")
    print(sha, (folder / "LifeOS.exe").stat().st_size, flush=True)
    for k in ("进程内首次打开 · 首帧", "连续重开 · P95", "双屏拖动 P95", "目标双屏就绪 P95",
              "随机双屏定位 P95", "提交后等待 DWM P95", "60× 双屏同步换画", "同步换画间隔 P95",
              "60× 回放 CPU", "定位与拖动 CPU", "工作集峰值", "私有提交 · 抽样峰值", "解码回退重试"):
        print(k, pairs[k], flush=True)


if __name__ == "__main__":
    # Give each build one first (cold), second and last position. Keep
    # the same fixture, decoder checks and time limits in every run.
    order = {"ABC": ("events", "candidate", "base"),
             "BCA": ("candidate", "base", "events"),
             "CAB": ("base", "events", "candidate")}[sys.argv[1]]
    for build in order:
        run(build, REVISIONS[build])
