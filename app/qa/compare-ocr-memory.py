"""Run identical OCR probes in two separate release builds, in ABBA order.

The baseline must be an isolated checkout with an identical memory_qa module.
Only repository fixtures and stage measurements are used. The output contains
no screenshots, recognized text or user paths.
"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile

TEST = "ocr::memory_qa::memory_cycle"
STAGES = ["left", "right", "reuse", "patch", "idle", "post_idle_reuse", "reload", "reset"]
ROOT = Path(__file__).resolve().parents[1]


def compile_test(root):
    env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"))
    out = subprocess.check_output([
        "cargo", "test", "--release", "--locked", "--bin", "lifeos", "--no-run",
        "--message-format=json-render-diagnostics",
    ], cwd=root, env=env)
    exe, = [d["executable"] for d in map(json.loads, out.splitlines())
            if d.get("executable") and d["target"]["name"] == "lifeos" and d["profile"]["test"]]
    return exe


def measure(exe, directory, candidate, rounds):
    env = dict(os.environ, LIFEOS_MEMORY_ROUNDS=str(rounds), LIFEOS_MEMORY_RGB=str(directory),
               LIFEOS_MEMORY_ASSERT_IDLE="1" if candidate else "0")
    out = subprocess.check_output([
        exe, TEST, "--ignored", "--exact", "--nocapture", "--test-threads=1"
    ], env=env)
    rows = [json.loads(line.split(b"LIFEOS_OCR_MEMORY ", 1)[1])
            for line in out.splitlines() if b"LIFEOS_OCR_MEMORY " in line]
    expected = [(0, "start")] + [(r, s) for r in range(1, rounds + 1) for s in STAGES]
    if [(row["round"], row["stage"]) for row in rows] != expected:
        raise ValueError("Missing, duplicated or reordered measurements")
    if candidate and any(r["pool_bytes"] for r in rows if r["stage"] in ("idle", "reset")):
        raise ValueError("Idle or reset retained OCR blocks")
    return rows


def summarize(runs):
    rows = [r for run in runs for r in run]
    def median(stage, key):
        values = [r[key] for r in rows if r["stage"] == stage and r[key] is not None]
        return statistics.median(values) if values else None
    result = {"max_peak_ws_kib": max(r["peak_ws_kib"] for r in rows)}
    for stage in ("start", "right", "patch", "idle", "reset"):
        for key in ("ws_kib", "private_commit_kib", "pool_bytes"):
            result[stage + "_" + key] = median(stage, key)
    for key in ("thread_cpu_us", "wall_us"):
        totals = []
        for run in runs:
            for n in range(1, run[-1]["round"] + 1):
                sample = [r[key] for r in run if r["round"] == n]
                if None not in sample:
                    totals.append(sum(sample))
        result["median_cycle_" + key] = statistics.median(totals) if totals else None
    def describe(values):
        values = sorted(values)
        return {"median": statistics.median(values), "p95": values[math.ceil(len(values)*.95)-1]}

    result["process_peak_kib"] = describe([max(r["peak_ws_kib"] for r in run) for run in runs])
    result["reload_us"] = describe([r["wall_us"] for r in rows if r["stage"] == "reload"])
    cycles = [run[i:i+8] for run in runs for i in range(1, len(run), 8)]
    result["pair_us"] = describe([c[0]["wall_us"] + c[1]["wall_us"] for c in cycles])
    result["cycle_cpu_us"] = describe([sum(r["thread_cpu_us"] for r in c) for c in cycles])
    return result


def clip_parity(ffmpeg, directory, exe):
    for index, lane in enumerate(("left", "right")):
        source = ROOT / "qa/samples" / (lane + ".avc")
        subprocess.run([ffmpeg, "-v", "error", "-f", "h264", "-i", source, "-threads", "1",
                        "-pix_fmt", "rgb24", "-start_number", "0", "-vcodec", "rawvideo",
                        "-f", "image2", directory / (str(index) + "-%d.rgb")], check=True)
    expected = [(str(l), str(i)) for i in range(13) for l in range(2) if l == 0 or i < 11]
    if len(list(directory.glob("*-*.rgb"))) != len(expected):
        raise ValueError("Unexpected clip sizes")
    signatures = []
    for path in exe.values():
        out = subprocess.check_output([path, "ocr::memory_qa::clip_parity", "--ignored", "--exact",
                                       "--nocapture", "--test-threads=1"], timeout=240,
                                      env=dict(os.environ, LIFEOS_MEMORY_RGB=str(directory)))
        rows = [line.split()[1:] for line in out.decode().splitlines() if line.startswith("LIFEOS_CLIP ")]
        if [(l, i) for l, i, _ in rows] != expected:
            raise ValueError("Missing or reordered clip frames")
        signatures.append(rows)
    if signatures[0] != signatures[1]:
        raise ValueError("Clip output changed")
    print("LIFEOS_CLIP_PARITY", len(expected), "frames", flush=True)
    return signatures[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline", type=Path, required=True, help="baseline app/ folder")
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--rounds", type=int, default=3, choices=range(1, 101))
    parser.add_argument("--balanced", action="store_true", help="also reverse ABBA for each build")
    parser.add_argument("--stream", action="store_true", help="compare all 24 clip frames")
    args = parser.parse_args()
    previous = args.baseline.resolve()
    if previous == ROOT:
        raise ValueError("Two independent builds required")
    for path in ("src/ocr/memory_qa.rs", "model/det.bin", "model/rec.bin", "model/dict.txt",
                 "qa/samples/left.avc", "qa/samples/right.avc"):
        if (previous / path).read_bytes() != (ROOT / path).read_bytes():
            raise ValueError(f"Fixture or probe mismatch in {path}")
    try:
        from imageio_ffmpeg import get_ffmpeg_exe
        ffmpeg = get_ffmpeg_exe()
    except ImportError:
        ffmpeg = shutil.which("ffmpeg")
    if not ffmpeg:
        raise RuntimeError("Install ffmpeg or imageio-ffmpeg for the synthetic desktops")
    exe = {"baseline": compile_test(previous), "candidate": compile_test(ROOT)}
    runs = {name: [] for name in exe}
    frames = {}
    expected = None
    with tempfile.TemporaryDirectory() as tmp:
        for lane in ("left", "right"):
            source = ROOT / "qa/samples" / (lane + ".avc")
            target = Path(tmp) / (lane + ".rgb")
            subprocess.run([ffmpeg, "-v", "error", "-f", "h264", "-i", source, "-frames:v", "1",
                            "-threads", "1", "-pix_fmt", "rgb24", "-f", "rawvideo", target], check=True)
            frames[lane] = hashlib.sha256(target.read_bytes()).hexdigest()
        order = "ABBABAAB" if args.balanced else "ABBA"
        for arm in order:
            name = "baseline" if arm == "A" else "candidate"
            run = measure(exe[name], tmp, name == "candidate", args.rounds)
            signature = [[r[k] for k in ("digest", "lines", "retries", "improved")] for r in run]
            if expected is None:
                expected = signature
            if signature != expected:
                raise ValueError("OCR text, line/character bounds or retry mismatch")
            runs[name].append(run)
            print(name, json.dumps(summarize([run])), flush=True)
        clips = clip_parity(ffmpeg, Path(tmp), exe) if args.stream else None
    summary = {name: summarize(samples) for name, samples in runs.items()}
    report = dict(order=order, clips=clips, rounds=args.rounds, frames=frames, parity=True, summary=summary, runs=runs)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(report, indent=2), encoding="utf-8")
    print("LIFEOS_OCR_ABBA", json.dumps(summary), flush=True)


if __name__ == "__main__":
    main()
