"""Build the offline Windows comparison kit from two original Hardware-QA ZIPs."""

import argparse
import hashlib
import json
import re
import stat
import zipfile
from pathlib import Path

BASELINE = "25604a899e06e196488df2642064a986f74a4565"
# Original 0.9.8 Hardware-QA SHA256SUMS.txt, including CRLF.
BASELINE_MANIFEST = "1d0e87cd93ad2f103fde31bf1fe565a2d8a17f9d11ab0ee225763776c42cc11c"
COMMON = set("""
ACTIVITY.cmd AGENT.cmd BACKGROUND.cmd COVERAGE.cmd DECISIONS.cmd EVALUATE.cmd
HEVC.cmd OFFICE.cmd QUICK.cmd RUN.cmd STRESS.cmd WATCH.cmd
COMMIT GATES.md LICENSE.txt LifeOS-Decisions.exe LifeOS-QA.exe LifeOS.exe
NOTICE.txt README.md SHA256SUMS.txt
""".split())
RECOVERY = {"RESTORE.cmd", "RESTORE.ps1"}
MAX_BYTES = 64 * 1024 * 1024


def digest(data):
    return hashlib.sha256(data).hexdigest()


def check_build(files, version, commit):
    manifest = files["SHA256SUMS.txt"]
    if version == "0.9.8" and digest(manifest) != BASELINE_MANIFEST:
        raise ValueError("Unexpected 0.9.8 Hardware-QA manifest")
    if files["COMMIT"].decode("ascii").rstrip("\r\n") != commit:
        raise ValueError(f"{version} COMMIT mismatch")
    pending = set(files) - {"SHA256SUMS.txt"}
    for line in manifest.decode("ascii").splitlines():
        item = re.fullmatch(r"([0-9a-fA-F]{64})  ([\w.-]+)", line)
        if not item or item[2] not in pending:
            raise ValueError(f"{version} malformed, extra or duplicate checksum")
        name = item[2]
        if digest(files[name]) != item[1].lower():
            raise ValueError(f"{version} SHA-256 mismatch for {name}")
        pending.remove(name)
    if pending:
        raise ValueError(f"{version} missing checksums for {sorted(pending)}")
    for name in ("LifeOS.exe", "LifeOS-QA.exe", "LifeOS-Decisions.exe"):
        binary = files[name]
        pe = int.from_bytes(binary[0x3C:0x40], "little")
        if binary[:2] != b"MZ" or binary[pe:pe + 6] != b"PE\x00\x00\x64\x86":
            raise ValueError(f"{name} is not a Windows x64 executable")
    # The packed executable is bound to the post-decompression ID check.
    for name in ("LifeOS.exe", "LifeOS-QA.exe"):
        binary = files[name]
        if name=="LifeOS.exe" and version=="1.3.0":
            info=json.loads(files["UPX.json"])
            if (info["commit"]!=commit or info["version"]!=version or
                    info["restored_build_id"]!=f"{version} · {commit[:8]}" or
                    info["packed_sha256"]!=digest(binary) or info["packed_bytes"]!=len(binary) or
                    info["original_bytes"]<=len(binary) or b"UPX!" not in binary):
                raise ValueError("Packed production build evidence mismatch")
            continue
        if commit.encode("ascii") not in binary or f"{version} · {commit[:8]}".encode() not in binary:
            raise ValueError(f"{name} was not built for {version} at {commit}")
    qa = files["LifeOS-QA.exe"]
    if files["LifeOS.exe"] == qa or f"LifeOS {version} · 双屏回放".encode() not in qa:
        raise ValueError(f"{version} expected distinct portable and QA executables")


def read_build(path, version, commit):
    expected = COMMON | RECOVERY | ({"UPX.json", "CONTINUITY.cmd", "continuity.ps1", "continuity.md"} if version == "1.3.0" else set())
    if not path.is_file() or path.stat().st_size > MAX_BYTES:
        raise ValueError(f"{version} expected a bounded ZIP file")
    with zipfile.ZipFile(path) as archive:
        entries = archive.infolist()
        # Exact, flat, case-sensitive names also reject traversal, Windows aliases,
        # streams, directory entries, NUL truncation and case collisions. Never extract.
        if len(entries) != len(expected) or {item.orig_filename for item in entries} != expected:
            raise ValueError(f"{version} expected the complete original Hardware-QA ZIP")
        if sum(item.file_size for item in entries) > MAX_BYTES:
            raise ValueError(f"{version} expanded archive too large")
        files = {}
        for item in entries:
            mode = stat.S_IFMT(item.external_attr >> 16)
            if (mode not in (0, stat.S_IFREG) or item.external_attr & 0x410 or item.flag_bits & 1
                    or item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                    or not item.file_size or item.filename != item.orig_filename):
                raise ValueError(f"Invalid ZIP entry for {version} / {item.filename}")
            files[item.filename] = archive.read(item)
    check_build(files, version, commit)
    return files


def guide(commit):
    text = rf"""LifeOS 双屏对比测试  |  Windows 11 24H2 或更新版本（26100+，x64）
0.9.8  {BASELINE}
1.3.0  {commit}

开始前
需可用的 Media Foundation 和支持 D3D11 视频处理的显卡。实录面向 SDR，宽高均须为偶数。
请仅在获授权的本机桌面测试，工具使用桌面复制（DDA）采集两块屏幕。
1. 把整份 ZIP 解压到新的可写短路径，例如 D:\LifeOS-AB。请勿在压缩包内运行。
2. 从托盘退出 LifeOS，关闭其他测试程序，接通电源。使用本机桌面，保持屏幕常亮。
3. 实录需两块未旋转的显示器，Windows 设置为“扩展这些显示器”。关闭隐私排除的应用、
   敏感窗口和通知，不必更改排除规则。测试时请勿切屏、锁屏、改分辨率或遮挡数字卡。
4. 双击根目录 START.cmd，输入菜单编号再按回车。无须安装 Python、额外工具或另一版 LifeOS。
   每项默认先跑 0.9.8，再跑 1.3.0。菜单直接回车退出，测试中按 Esc 取消。
5. 选 1、2、4 时，每版实录开始前都会询问一次。两次都要点击“确定”，直接回车会取消。
   请留在电脑前，第一版完成后等待第二次提示。结束后请自行重新启动日常使用的 LifeOS。

选择场景
1  快测  每屏 12 轮，共 24 个数字。每版约 2 分钟，两版约 4 至 5 分钟，适合先排查。
2  完整  每屏 50 轮，共 100 个数字。每版约 7 分钟，两版约 15 分钟，建议用于正式比较。
3  回放  合成双路 1080p AVC，100 次呼出、双屏拖动、随机定位、60 倍播放。每版预留数分钟。
4  全部  先两版完整实录，再两版合成回放。建议预留 20 至 30 分钟，视硬件而定。

如何读报告
完成后自动打开 Runs\时间与随机编号\LifeOS-Compare.html，可离线查看。保留子目录以打开两版原始报告。
差值为新版减旧版。编码和设备路径不一致时先复测，缺测不能当零。单次测量受缓存和温度影响。
实录每轮显示 8 秒，在该轮结束约 30 秒后查询，前五项须能打开正确屏幕、时段和数字画面。
分屏查看画面正确数、检索命中、数字区域绿通道 PSNR、提交延迟、CPU 及进程内存。
完整数字测试的目标为至少 99 张画面正确、95 次可检索。即使汇总达标，逐张下降也应核对。
数字卡不能代表中文、小字、复杂桌面或所有 OCR 表现。测试进程开销包含测试卡和临时库，
与日常静默办公的常驻占用不同。合成回放不录制桌面，软件图形设备 WARP 不代表物理显卡性能。

复测和退出
出错或取消时请查看窗口内提示，未完成的目录不能用作完整对比。确认托盘已退出、两屏就绪、
电源模式及分辨率一致、后台负载稳定后重跑。每次会创建新目录，不复用旧报告。
在解压目录打开命令提示符，输入 START.cmd --full --reverse 可按 1.3.0 → 0.9.8 复测。
可把 --full 换成 --quick、--stress 或 --all。测试后请自行启动平时使用的 LifeOS。

隐私和范围
START.cmd 仅启动两版 QA 测试进程，不启动或关闭正式版，不改写日常录制历史。实录会采集真实
双屏画面，读取本机排除规则，使用临时内存历史库。报告保存在本机，不含截图和日常 OCR 原文。
如需反馈，只需先检查对应 Runs 子目录内的报告，再保留相对路径打包这些 HTML。无需发送个人历史。
baseline 和 candidate 是原始验收工具目录。其他脚本不属于自动对比，部分会读取或使用真实历史。
尤其 candidate\RESTORE.cmd 仅用于专门的备份恢复，继续确认后会切换真实历史库，请勿当成测试入口。
"""
    return text.replace("\n", "\r\n").encode("utf-8-sig")


def package(baseline, candidate, output, commit):
    if not re.fullmatch("[a-f0-9]{40}", commit) or commit == BASELINE:
        raise ValueError("Pass the exact 40-character 1.3.0 CI commit")
    if output.suffix.lower() != ".zip":
        raise ValueError("Expected an output .zip path")
    root = Path(__file__).resolve().parent
    files = {"README.txt": guide(commit)}
    for name in ("START.cmd", "Compare.ps1"):
        source = root / name
        if source.is_symlink() or not source.is_file():
            raise ValueError(f"Missing regular file {name}")
        files[name] = source.read_bytes()
    if not files["Compare.ps1"].startswith(b"\xef\xbb\xbf"):
        raise ValueError("Compare.ps1 must be UTF-8 with BOM for Windows PowerShell 5.1")
    launcher = files["START.cmd"].decode("ascii").replace("\r\n", "\n")
    files["START.cmd"] = launcher.replace("\n", "\r\n").encode("ascii")
    for folder, path, version, sha in (
        ("baseline", baseline, "0.9.8", BASELINE),
        ("candidate", candidate, "1.3.0", commit),
    ):
        for name, data in read_build(path, version, sha).items():
            files[f"{folder}/{name}"] = data
    # Pin the same fully validated candidate in the shipped script, before hashing it.
    # Replace bytes to preserve the BOM and the checkout's original line endings.
    marker = b"$script:packagedCandidateCommit = ''"
    if files["Compare.ps1"].count(marker) != 1:
        raise ValueError("Expected one candidate commit placeholder in Compare.ps1")
    pin = f"$script:packagedCandidateCommit = '{commit}'".encode("ascii")
    files["Compare.ps1"] = files["Compare.ps1"].replace(marker, pin)
    files["SHA256SUMS.txt"] = "".join(
        f"{digest(data)}  {name}\r\n" for name, data in sorted(files.items())
    ).encode("ascii")
    # Reproducible ZIP metadata, and exclusive creation to protect all inputs.
    with output.open("xb") as stream:
        with zipfile.ZipFile(stream, "w") as archive:
            for name, data in files.items():
                archive.writestr(zipfile.ZipInfo(name), data, compress_type=zipfile.ZIP_DEFLATED)
    with zipfile.ZipFile(output) as check:
        if check.namelist() != list(files) or any(check.read(k) != v for k, v in files.items()):
            raise ValueError("ZIP round-trip verification failed")
    print(f"{digest(output.read_bytes())}  {output.name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path, help="0.9.8 Hardware-QA ZIP")
    parser.add_argument("candidate", type=Path, help="1.3.0 Hardware-QA ZIP")
    parser.add_argument("output", type=Path, help="new output ZIP path")
    parser.add_argument("--commit", required=True, help="full 1.3.0 commit from the CI run")
    args = parser.parse_args()
    try:
        package(args.baseline, args.candidate, args.output, args.commit)
    except (OSError, ValueError, zipfile.BadZipFile, NotImplementedError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
