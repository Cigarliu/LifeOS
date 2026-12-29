"""Compare 27 native synthetic UI captures to the original RenderLab A screenshots.

python compare-parity.py NEW_DIR REFERENCE_DIR OUTPUT_DIR
Only the named synthetic PNGs are read. Reports contain metrics and hashes, no images.
"""
import argparse
import sys
from hashlib import sha256
from html import escape
from io import BytesIO
import json
from pathlib import Path

import numpy as np
from PIL import Image

BUILD = "84d8660518f4e462eb9373befdb2a04da1f836de"
FULL = (0, 0, 1440, 900)
HEAD = (0, 0, 1440, 84)
# In actions.txt order, pinned to lossless CI output (not the HTML JPEGs).
REFERENCE = {
    "single": "ea3b5aeb54d646ea68c23eb8b0c727745c4a553096836c2dbf0aa6fb5d37cae4",
    "secondary": "e3e554739da87cefb09b2b9cf66b27e3aaabc419f929d1a181ae569e77f23f7e",
    "dual": "07b9c99d4cd7ee25cf4096dccc0622f98e60ba2f091f17f584e50aaaa6d9b231",
    "star": "0eaee98d2fae5ae0c5855ed9188cb118d218766c41222c36c8844d9ffba79e85",
    "zoom": "292121e55812a3db73249144138342324aac54f61c6a276484b9aefc472f52e0",
    "drag": "0b40cba5e0c4dc605d3b13e2d86666e403720c01d477d4817244c58a75369eac",
    "enlarged": "8a0d8b250fd420a0e11e9d9365d04c926b314f9aa672de2cc41a56bcbcd11d77",
    "calendar": "e45f9a4a37751e6cbf6ddae7c1842a0703934a0c321ceea864b2ef6acfe1b713",
    "menu": "05ad8e86cad0f435f8a854d34902c170e1b93fb81d010ebd86d7ec4a3cf62483",
    "keys": "f4e75eae11828159bb4c6d69ebc7313463ff779053764b7a8bbd5d2556e56e06",
    "settings": "df0cf76ef0d5df473454a07b818ec37d7bcdf7cdccac83148a363b7ce471daab",
    "picker": "00c42bdd7e9cb7afbcdc8545653dd0960cd0e8a161cca7d1de81caa70dcf5e26",
    "hotkey": "b9617ff4b814133c8842c24b91621172a526ffe1c816abc2a46170ef56eb256d",
    "days": "559cad7350974fb931b8943e685956d8324c9d9231bce84d8b44215e191b158f",
    "warning": "37254ffb480ff3311ca81fbd3c6e8d924edfa6682134c729c204bff931ecccdc",
    "search": "d4f26273bf156273692d33376a6683126ce6f3c61c2e2be903cf783ca92332c9",
    "filter": "96feae0f1154b21b756dd52c1ea84079059b1f4e9deb8a9f1a2949a250bc3a53",
    "result": "b8dae46519ea07c894e23ae1b369316dd719a1271c2c7be9193f17504d1b0c6c",
    "text": "f7248fd2a6c42ad4fcf08f63bf118283e80913f75957b0f806952da8f0d9a7d6",
    "screens": "248adec97ed96aa4c9d890cb23b89f96ffb5388e49eefcc125dfd76e0242acdf",
    "jump": "1e933678a8ab8167256320f28f3e9bfa3f96155947e6f66068cbadf5438632ac",
    "code": "f5e798b530fae55b8f99a9fb2d7db5f79c49959270eabe8e0f52ed4706c20ce2",
    "gib": "4ffbd5fad479e7c9701286e46394fc901b9cfbeab1da98b09d2a023c0e3c7045",
    "conflict": "8f6c7a75835cb8f4c4080ee9d0f97257d6d1f178ff873f0899ef3e83a1fbfafa",
    "typed": "a15211464b94a8311bce56e2f50a344970aa6a510375ea99c47d989e4f8f36a3",
    "welcome": "81ec7049f90162337d4ce0baca0a4b722dc2a72c006a0e8178b83d692e68ce20",
    "compatible": "a384edf20bb1aaec1c675263922e374d0eb81c03dc5444e3a5711e52315bf720"
}
MARKERS = {
    "single": ((0,), 0), "secondary": ((1,), 0), "result": ((0,), 1),
    "dual": ((0, 1), 0), "star": ((0, 1), 0), "zoom": ((0, 1), 0),
    "drag": ((0, 1), 10),
}
LIMITS = {"full_ssim_min": 0.94, "full_mae_max": 8, "head_ssim_min": 0.90,
          "panel_ssim_min": 0.90, "panel_diff_max_percent": 8,
          "marker_white_min": 180, "marker_black_max": 75}


def roi(name):
    if name in ("welcome", "compatible"):
        return 470, 166, 500, 570
    if name == "conflict":
        return 560, 777, 320, 76
    if name in ("settings", "hotkey", "warning", "picker", "days", "gib"):
        return 430, 44, 580, 812
    if name in ("keys", "text"):
        return 480, 120, 480, 660
    if name == "calendar":
        return 553, 312, 334, 460
    if name in ("screens", "menu"):
        return 1030, 52, 360, 420
    if name in ("search", "filter", "code", "typed"):
        return 148, 80, 1144, 768
    if name == "enlarged":
        return 0, 45, 1440, 810
    return 0, 750, 1440, 150


def read(path, reference_hash=None):
    data = path.read_bytes()
    digest = sha256(data).hexdigest()
    if reference_hash and digest != reference_hash:
        raise ValueError("参考 PNG 校验失败")
    with Image.open(BytesIO(data)) as image:
        if image.format != "PNG" or image.size != FULL[2:] or image.n_frames != 1:
            raise ValueError("须为 1440 × 900 单帧 PNG")
        # RGB is signed for the MAE subtraction. RenderLab ignores alpha.
        rgb = np.asarray(image.convert("RGB"), dtype=np.int16)
    luma = rgb[:, :, 0]*0.299 + rgb[:, :, 1]*0.587 + rgb[:, :, 2]*0.114
    return rgb, luma, digest


def similarity(a, b, error, box):
    """Reproduce report.rs, including row-major summation and unweighted edge tiles."""
    x, y, w, h = box
    region = np.s_[y:y+h, x:x+w]
    rows = np.minimum(8, h - np.arange(0, h, 8))
    cols = np.minimum(8, w - np.arange(0, w, 8))
    count = np.outer(rows, cols).ravel()

    def blocks(luma):
        padded = np.pad(luma[region], ((0, -h % 8), (0, -w % 8)))
        return padded.reshape(len(rows), 8, len(cols), 8).transpose(0, 2, 1, 3).reshape(-1, 64)

    def mean(block):
        # Zero padding contributes nothing to the sum. Divide by actual pixel count.
        return np.cumsum(block, axis=1)[:, -1] / count

    p, q = blocks(a), blocks(b)
    u, v = mean(p), mean(q)
    ratio = ((2*u*v + 6.5025) * (2*(mean(p*q) - u*v) + 58.5225)
             / ((u*u + v*v + 6.5025) * (mean(p*p) - u*u + mean(q*q) - v*v + 58.5225)))
    e = error[region]
    return {"ssim": float(np.cumsum(ratio)[-1] / len(ratio)),
            "mae": int(e.sum()) / (w*h*3),
            "diff": int(np.count_nonzero(e > 24*3)) * 100.0 / (w*h)}


def verify_frame(luma, name):
    if name not in MARKERS:
        return None, []
    lanes, frame = MARKERS[name]
    strips = []
    for lane in lanes:
        if len(lanes) == 2:
            x, y, w, h = (23.05 if lane == 0 else 729.72), 227.69, 687.23, 386.56
        else:
            x, y, w, h = 121.2, 84.16, 1197.59, 673.64
        cy = int(y + h*978.0/1080.0)
        bits = [1, lane] + [(frame >> i) & 1 for i in range(6)] + [0]
        readings, failed = [], []
        for i, bit in enumerate(bits):
            cx = int(x + w*(760.0 + 50.0*i)/1920.0)
            total = float(np.cumsum(luma[cy-2:cy+3, cx-2:cx+3])[-1])
            readings.append(total/25)
            if (bit and total < 25*LIMITS["marker_white_min"]) or (
                    not bit and total > 25*LIMITS["marker_black_max"]):
                failed.append(i)
        strips.append({"lane": lane, "frame": frame, "expected_bits": bits,
                       "mean_luma": readings, "failed_bits": failed})
    return not any(s["failed_bits"] for s in strips), strips


def check(name, current, reference):
    row = {"name": name, "roi": roi(name), "pass": False, "marker": None,
           "reference_sha256": REFERENCE[name], "issues": []}
    for source, root in (("参考", reference), ("当前", current)):
        try:
            image = read(root / (name + ".png"), REFERENCE[name] if source == "参考" else None)
        except (OSError, ValueError, Image.DecompressionBombError) as exc:
            reason = str(exc) if isinstance(exc, ValueError) else "PNG 缺失或损坏"
            row["issues"].append(source + "图无效 · " + reason)
            return row
        if source == "参考":
            original, a, _ = image
        else:
            actual, b, row["current_sha256"] = image
    error = np.abs(original - actual).sum(axis=2, dtype=np.int16)
    for key, box in (("full", FULL), ("head", HEAD), ("panel", row["roi"])):
        row[key] = similarity(a, b, error, box)
    row["marker"], row["strips"] = verify_frame(b, name)
    row["reference_marker"], _ = verify_frame(a, name)
    for condition, detail in (
        (row["full"]["ssim"] >= LIMITS["full_ssim_min"], "全图 SSIM"),
        (row["full"]["mae"] <= LIMITS["full_mae_max"], "全图 MAE"),
        (row["head"]["ssim"] >= LIMITS["head_ssim_min"], "顶栏 SSIM"),
        (row["panel"]["ssim"] >= LIMITS["panel_ssim_min"], "重点区域 SSIM"),
        (row["panel"]["diff"] <= LIMITS["panel_diff_max_percent"], "重点区域差异像素"),
        (row["marker"] is not False, "当前帧标记"),
        (row["reference_marker"] is not False, "参考帧标记"),
    ):
        if not condition:
            row["issues"].append(detail)
    row["pass"] = not row["issues"]
    return row


def report(data):
    body = []
    for row in data["screens"]:
        name = row["name"]
        result = "通过" if row["pass"] else escape("、".join(row["issues"]))
        css = "ok" if row["pass"] else "bad"
        marker = "—" if name not in MARKERS else ("通过" if row["marker"] else "失败")
        box = ", ".join(map(str, row["roi"]))
        cells = ""
        for group in ("full", "head", "panel"):
            if group not in row:
                cells += '<td colspan="3">缺测</td>'
                continue
            s = row[group]
            cells += f'<td>{s["ssim"]:.5f}</td><td>{s["mae"]:.3f}</td><td>{s["diff"]:.3f}%</td>'
        body.append(f'<tr><th>{name}</th><td>{box}</td>{cells}<td>{marker}</td>'
                    f'<td class="{css}">{result}</td></tr>')
    columns = "<th>SSIM</th><th>MAE</th><th>差异</th>" * 3
    return f"""<!doctype html><html lang="zh-CN"><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1"><title>LifeOS · 原生界面审计</title>
<style>body{{font:14px/1.65 'Segoe UI',sans-serif;background:#f4f7fc;color:#192943;margin:3vw}}
h1{{font-size:24px}}p{{max-width:960px;color:#48627d}}div{{overflow:auto}}table{{border-collapse:collapse;
background:white;font-variant-numeric:tabular-nums}}th,td{{border-bottom:1px solid #e2eaf4;padding:8px 11px;
text-align:right;white-space:nowrap}}th{{text-align:left}}thead th{{background:#edf2fa;text-align:center}}
.ok{{color:#00754e}}.bad{{color:#ad3416;background:#ffefe8}}</style>
<h1>LifeOS · 原生界面一致性审计</h1>
<b>通过 {data["pass_count"]} / 27 个场景　帧标记通过 {data["marker_pass_count"]} / 7 个场景</b>
<p>参考图来自 0.4.5 RenderLab A 组的 CI 合成场景，提交 {BUILD[:8]}。每幅图按原始 1440 × 900 像素比较，未缩放或配准。坐标按左、上、宽、高排列。顶栏为全宽前 84 行。</p>
<p>按 8 × 8 亮度块计算 SSIM，边缘不足一块的部分等权计入。全图 SSIM ≥ 0.94 且 RGB MAE ≤ 8，顶栏和重点区域 SSIM ≥ 0.90。差异列为 RGB 通道平均绝对误差超过 24 的像素比例，重点区域须 ≤ 8%。用未舍入数值判定。</p>
<p>指定场景逐屏读取画面下方的九位标记。每位取中心 5 × 5 像素的平均亮度，白位须 ≥ 180，黑位须 ≤ 75。详细读数及截图摘要见 parity.json。此项仅检验合成场景的静态输出。</p>
<div><table><thead><tr><th rowspan="2">场景</th><th rowspan="2">重点区域</th>
<th colspan="3">全图</th><th colspan="3">顶栏</th><th colspan="3">重点区域</th>
<th rowspan="2">帧标记</th><th rowspan="2">检查结果或未通过项目</th></tr>
<tr>{columns}</tr></thead><tbody>{''.join(body)}</tbody></table></div></html>"""


def check_scenes(root):
    # The original PNG archive is kept out of the repo. Always require full
    # captures and verify the embedded lane/time codes during the MSVC build.
    for name in REFERENCE:
        _, gray, _ = read(root / (name + ".png"))
        if np.ptp(gray) < 64:
            raise ValueError(name + " blank composition")
        ok, strips = verify_frame(gray, name)
        if ok is False:
            raise ValueError(f"{name} wrong lane, time or position: {strips}")
    print(f"Verified {len(REFERENCE)} native captures and {len(MARKERS)} luma markers")
    return 0


def main():
    if len(sys.argv) == 3 and sys.argv[1] == "--check-scenes":
        return check_scenes(Path(sys.argv[2]))
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("NEW_DIR", "REFERENCE_DIR", "OUTPUT_DIR"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    output = args.OUTPUT_DIR
    output.mkdir(parents=True, exist_ok=True)
    rows = []
    for name in REFERENCE:
        row = check(name, args.NEW_DIR, args.REFERENCE_DIR)
        rows.append(row)
        print(f'{name:12} {"PASS" if row["pass"] else "FAIL"} '
              f'{row.get("panel", {}).get("ssim", -1):.6f} {", ".join(row["issues"])}')
    failed = [r["name"] for r in rows if not r["pass"]]
    data = {"reference_build": BUILD, "limits": LIMITS, "full": FULL, "head": HEAD,
            "ok": not failed, "failed": failed, "pass_count": len(rows)-len(failed),
            "scene_count": len(rows), "marker_count": len(MARKERS),
            "marker_pass_count": sum(r["marker"] is True for r in rows), "screens": rows}
    (output / "parity.json").write_text(json.dumps(data, indent=2, ensure_ascii=False,
                                                   allow_nan=False), encoding="utf-8")
    (output / "parity.html").write_text(report(data), encoding="utf-8")
    print(f'Visual checks {data["pass_count"]}/27, frame markers {data["marker_pass_count"]}/7')
    return int(bool(failed))


if __name__ == "__main__":
    raise SystemExit(main())
