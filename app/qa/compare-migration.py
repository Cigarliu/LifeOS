"""Compare the actual 0.7.1 reference render and a migration build.

Usage: python qa/compare-migration.py reference.zip candidate.zip report.json
The two files are Native-UI-evidence ZIPs directly downloaded from Actions.
Every pixel participates in the full-frame comparison. Additional paired
checks cover small controls. Inspect the diffs for nonidentical scenes even
when the numeric gate passes, especially clocks and animated indicators.
"""
from hashlib import sha256
from io import BytesIO
from pathlib import Path, PurePosixPath
import json
import sys
from zipfile import ZipFile

import numpy as np
from PIL import Image

PIN = json.loads(Path(__file__).with_name("frozen-071.json").read_text(encoding="utf8"))
REFERENCE = PIN["visual_archive"]
RUN = PIN["run"]

# Before, after, (left, top, right, bottom), minimum reference contrast.
# The controls are on 1440 x 900 canvases. Hover is a subtle translucent wash.
COMMON = [
    ("dual", "star", (1166, 773, 1206, 813), 20),
    ("star", "zoom", (1275, 770, 1400, 815), 20),
    ("settings", "hotkey", (770, 436, 922, 496), 20),
    ("welcome", "compatible", (510, 436, 930, 595), 20),
]
EXTRA = [
    ("single", "hover", (1314, 23, 1350, 60), 5),
    ("calendar", "jump", (630, 618, 680, 657), 20),
    ("ask-answer", "ask-image", (949, 620, 1377, 722), 20),
    ("ask-thread", "ask-branch", (949, 624, 1377, 732), 20),
    ("ask-wait", "ask-stream", (950, 210, 1200, 365), 20),
    ("model-editor", "model-direct", (974, 134, 1017, 159), 20),
]
PAIRS = [
    (f"{folder}/{before}.png", f"{folder}/{after}.png", box, contrast)
    for folder, pairs in (("parity", COMMON), ("evidence", COMMON + EXTRA))
    for before, after, box, contrast in pairs
]
MIN_MATCH = 0.60


def scenes(z, candidate=False):
    meta = json.loads(z.read("evidence/visual-checks.json"))
    if candidate:
        for added in ("watch-rules","watch-hits","watch-service","watch-review"):
            if added not in meta["screens"] or "evidence/"+added+".png" not in z.namelist():
                raise ValueError("Missing watch scene " + added)
            del meta["screens"][added]
    if meta["failures"] or len(meta["screens"]) != 70:
        raise ValueError("Expected 70 successful visual checks")
    return {"evidence/" + s + ".png" for s in meta["screens"]} | {
        p for p in z.namelist() if p.startswith("parity/") and p.endswith(".png")
    }


def rgba(z, p):
    with Image.open(BytesIO(z.read(p))) as im:
        if (im.format != "PNG" or im.n_frames != 1
                or not (0 < im.width <= 4096 and 0 < im.height <= 4096)):
            raise ValueError(f"{p}: expected a single-frame PNG up to 4096 x 4096")
        return np.asarray(im.convert("RGBA"), dtype=np.int16)


def check_control(crops, before, after, box, contrast):
    # Compare signed RGB changes at the original positions. Reversing the
    # two states has the same absolute difference as the intended action.
    expected, actual = crops[after] - crops[before]
    amplitude = np.abs(expected).max(axis=2)
    active = amplitude > contrast
    count = int(active.sum())
    if not count:
        raise ValueError(f"No reference change for {before} -> {after}")
    error = np.abs(actual - expected).max(axis=2)
    # Allow half the local signal as error and tolerate changing clock glyphs.
    matched = int((active & (2 * error <= amplitude)).sum())
    return dict(before=before, after=after, box=box, contrast=contrast,
                referencePixels=count, matchedPixels=matched, minimum=MIN_MATCH,
                passed=matched / count >= MIN_MATCH)


def compare(reference, candidate, output):
    if sha256(reference.read_bytes()).hexdigest() != REFERENCE:
        raise ValueError("Unexpected 0.7.1 reference archive SHA-256")
    output.parent.mkdir(parents=True, exist_ok=True)
    failures = set()
    rows = []
    controls = []
    crops = {}
    with ZipFile(reference) as a, ZipFile(candidate) as b:
        keys = scenes(a)
        if scenes(b, candidate=True) != keys or len(keys) != 97:
            raise ValueError("Expected the same 97 scenes as the reference")
        for p in sorted(keys):
            if len(PurePosixPath(p).parts) != 2 or ".." in p:
                raise ValueError(f"Invalid scene path: {p}")
            old, new = rgba(a, p), rgba(b, p)
            if old.shape != new.shape:
                raise ValueError(f"{p}: expected {old.shape}, got {new.shape}")
            for before, after, box, _ in PAIRS:
                if p in (before, after):
                    x, y, right, bottom = box
                    crops[p, box] = np.stack([im[y:bottom, x:right, :3] for im in (old, new)])
            opaque = bool((new[:, :, 3] == 255).all())
            diff = np.abs(new[:, :, :3] - old[:, :, :3])
            mask = diff.max(axis=2) > 20
            changed = float(mask.mean())
            mae = float(diff.mean())
            # Keep a second check for concentrated changes in a control.
            local = max(float(tile.mean()) for strip in np.array_split(mask, 9) for tile in np.array_split(strip, 12, axis=1))
            row = dict(scene=p, exact=opaque and not diff.any(), opaque=opaque,
                       changed=changed, mae=mae, local=local)
            rows.append(row)
            if not opaque or changed > 0.007 or mae > 0.6 or local > 0.32:
                failures.add(p)
            if not row["exact"]:
                dest = output.parent / "diff" / p
                dest.parent.mkdir(parents=True, exist_ok=True)
                heat = (diff * 4).clip(0, 255).astype(np.uint8)
                if not opaque:
                    heat[new[:, :, 3] != 255] = (255, 0, 255)
                Image.fromarray(heat).save(dest)
    for before, after, box, contrast in PAIRS:
        pair = {p: crops[p, box] for p in (before, after)}
        control = check_control(pair, before, after, box, contrast)
        controls.append(control)
        if not control["passed"]:
            failures.update(p for p, (old, new) in pair.items() if not np.array_equal(old, new))
    report = dict(referenceRun=RUN, candidate=sha256(candidate.read_bytes()).hexdigest(),
                  exact=sum(r["exact"] for r in rows), checked=len(rows), failures=sorted(failures),
                  rows=rows, controls=controls)
    output.write_text(json.dumps(report, indent=2), encoding="utf8")
    print("Exact matches", report["exact"], "/", report["checked"],
          "controls", sum(c["passed"] for c in controls), "/", len(controls),
          "failures", report["failures"])
    return int(bool(failures))


if __name__ == "__main__":
    sys.exit(compare(*map(Path, sys.argv[1:])))
