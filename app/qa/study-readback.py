"""Compare fresh Windows WARP processes using two fixed 1080p textures.

No live desktop or user data. The test calls Scanner.idle() directly and omits
scheduler delays. CPU and read times describe this synthetic probe only.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
from statistics import median
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
TEST = "native::readback_study::synthetic_pair"
PHASES = "start device loaded prepared left right released idle no_textures closed".split()
MODES = ["upload", "read", "read_batch", "ocr", "ocr_batch", "index"]


def compile_probe():
    output = subprocess.check_output([
        "cargo", "test", "--locked", "--release", "--bin", "lifeos", "--no-run",
        "--message-format=json-render-diagnostics",
    ], cwd=ROOT, timeout=1800)
    exe, = [d["executable"] for d in map(json.loads, output.splitlines())
            if d.get("executable") and d["target"]["name"] == "lifeos" and d["profile"]["test"]]
    return exe


def fixtures(directory):
    try:
        from imageio_ffmpeg import get_ffmpeg_exe
        ffmpeg = get_ffmpeg_exe()
    except ImportError:
        ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("Install ffmpeg or imageio-ffmpeg")
    expected = []
    for i, lane in enumerate(("left", "right")):
        source = ROOT / "qa" / "samples" / (lane + ".avc")
        cmd = [ffmpeg, "-v", "error", "-f", "h264", "-i", source, "-frames:v", "1"]
        bgra = directory / f"{i}.bgra"
        avc = directory / f"{i}.avc"
        subprocess.run(cmd + ["-threads", "1", "-pix_fmt", "bgra", "-f", "rawvideo", bgra],
                       check=True, timeout=45)
        subprocess.run(cmd + ["-c:v", "copy", "-f", "h264", avc], check=True, timeout=45)
        pixels = bgra.read_bytes()
        if len(pixels) != 1920 * 1080 * 4 or not avc.stat().st_size:
            raise ValueError("Unexpected fixture size")
        # Independent reference for pitch handling and channel conversion.
        rgb = bytearray(1920 * 1080 * 3)
        rgb[::3], rgb[1::3], rgb[2::3] = pixels[2::4], pixels[1::4], pixels[::4]
        expected.append(dict(bgra=hashlib.sha256(pixels).hexdigest(),
                             rgb=hashlib.sha256(rgb).hexdigest()))
    return expected


def validate(output, mode, expected):
    def records(prefix):
        return [line[len(prefix):] for line in output.splitlines() if line.startswith(prefix)]
    if records("RB_INPUT ") != [f"{i} {v['bgra']}" for i, v in enumerate(expected)]:
        raise ValueError("Wrong source frames or missing probe")
    rows = [json.loads(line) for line in records("RB_STAGE ")]
    if [r["phase"] for r in rows] != PHASES:
        raise ValueError("Missing, duplicated or reordered memory samples")
    if any(r["pool_bytes"] for r in rows if r["phase"] in ("idle", "closed")):
        raise ValueError("Idle pool retained blocks")
    lanes = [json.loads(line) for line in records("RB_LANE ")]
    if [r["lane"] for r in lanes] != ([] if mode == "upload" else [0, 1]):
        raise ValueError("Wrong lane order or count")
    ocr = mode in ("ocr", "ocr_batch", "index")
    for i, lane in enumerate(lanes):
        if lane["rgb"] != expected[i]["rgb"] or bool(lane["ocr"]) != ocr:
            raise ValueError("RGB or OCR path mismatch")
    return dict(stages={r["phase"]: r for r in rows}, lanes=lanes)


def summarize(runs):
    def phase(key, name="idle"):
        samples = [run["stages"][name][key] for run in runs]
        return round(median(samples) / 1024, 3) if None not in samples else None
    def elapsed(key):
        samples = [r["lanes"] for r in runs if r["lanes"] and r["lanes"][0][key] is not None]
        return round(median(sum(l[key] for l in lanes) for lanes in samples) / 1000, 3) if samples else None
    def delta(key):
        return round(median(r["stages"]["idle"][key] - r["stages"]["loaded"][key] for r in runs)/1024, 3)
    return dict(loaded=phase("ws_kib", "loaded"), peak=phase("peak_ws_kib", "closed"),
                idle=phase("ws_kib"), private_ws=phase("private_ws_kib"),
                private_commit=phase("private_commit_kib"), ws_change=delta("ws_kib"),
                commit_change=delta("private_commit_kib"), no_tex=phase("ws_kib", "no_textures"),
                closed=phase("ws_kib", "closed"), read_ms=elapsed("read_us"), scan_ms=elapsed("scan_us"))


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--out", required=True, type=Path)
    p.add_argument("--pairs", type=int, choices=range(1, 6), default=2,
                   help="forward/reverse repetitions, each in fresh processes")
    args = p.parse_args()
    order = (MODES + MODES[::-1]) * args.pairs
    runs = {mode: [] for mode in MODES}
    reference = None
    with tempfile.TemporaryDirectory() as tmp:
        expected = fixtures(Path(tmp))
        exe = compile_probe()
        for mode in order:
            env = dict(os.environ, RB_MODE=mode, RB_FIXTURES=tmp)
            output = subprocess.check_output(
                [exe, TEST, "--exact", "--ignored", "--nocapture", "--test-threads=1"],
                cwd=ROOT, env=env, timeout=120)
            run = validate(output.decode("utf-8"), mode, expected)
            signature = [lane["ocr"] for lane in run["lanes"] if lane["ocr"]]
            if signature:
                if reference is None:
                    reference = signature
                if reference != signature:
                    raise ValueError("OCR text, coordinates or retry mismatch")
            runs[mode].append(run)
    summary = {mode: summarize(samples) for mode, samples in runs.items()}
    report = dict(order=order, units="MiB and ms in summary, KiB and us in raw stages/lanes unless labelled",
                  inputs=expected, parity=True, summary=summary, runs=runs)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print("LIFEOS_READBACK", json.dumps(summary, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
