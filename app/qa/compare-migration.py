"""Compare the actual 0.7.1 or 0.9.0 reference render and a migration build.

Usage: python qa/compare-migration.py [--baseline-090] reference.zip candidate.zip report.json
The two files are Native-UI-evidence ZIPs directly downloaded from Actions.
Full-frame metrics and diffs include intentional redesigns. Only the gate
excludes the documented editor interior, preference copy/actions and About button. Additional paired
checks cover small controls. Inspect the diffs for nonidentical scenes even
when the numeric gate passes, especially clocks and animated indicators.
"""
import argparse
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
REFERENCE_090 = "bf4092974a000131fa83282ecbec49206b3debc5eab0518feb226e44eb0a0f7f"
RUN_090 = 52675757746
WATCH_MODES = {"watch-review-auto", "watch-review-direct"}
WATCH = {"watch-rules", "watch-hits", "watch-service", "watch-review"}
ABOUT = {"about", "about-update", "about-download", "about-ready", "about-error"}
CHAT_SCROLL = {"ask-table","ask-scroll-hover","ask-scroll-drag","ask-long-scroll"}
UPDATE = set("""update-routes update-custom update-checking update-progress-768 update-badge update-badge-ready
update-retry update-confirm-portable update-confirm update-later update-ready-narrow""".split())
TABS = {"model-capabilities", "model-privacy"}
COMPACT = {"model-editor-768", "model-capabilities-768", "model-privacy-768"}
RELAYOUT = {"model-editor", "model-direct", "model-visual", "model-quality", "model-list", "model-effort"}
SETTINGS = {"settings", "hotkey", "picker", "days", "gib", "warning", "conflict", "ask-settings"}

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


def scenes(z, expected, additions=()):
    meta = json.loads(z.read("evidence/visual-checks.json"))
    names = set(meta["screens"])
    if meta["failures"] or len(names) != expected + len(additions):
        raise ValueError(f"Expected {expected + len(additions)} successful visual checks")
    for added in additions:
        if added not in names or "evidence/"+added+".png" not in z.namelist():
            raise ValueError("Missing added scene " + added)
        names.remove(added)
    return {"evidence/" + s + ".png" for s in names} | {
        p for p in z.namelist() if p.startswith("parity/") and p.endswith(".png")
    }


def metrics(diff, exclude=None):
    mask = diff.max(axis=2) > 20
    if exclude:
        x, y, right, bottom = exclude
        include = np.ones(mask.shape, dtype=bool)
        include[y:bottom, x:right] = False
        changed = mask[include].mean()
        mae = diff[include].mean()
        mask = np.ma.array(mask, mask=~include)
    else:
        changed, mae = mask.mean(), diff.mean()
    # Omit only excluded pixels from each local tile's denominator.
    local = max(float(tile.mean()) for strip in np.array_split(mask, 9)
                for tile in np.array_split(strip, 12, axis=1)
                if not exclude or tile.count())
    return dict(changed=float(changed), mae=float(mae), local=local)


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


def compare(reference, candidate, output, baseline_090=False):
    expected, digest, run = (74, REFERENCE_090, RUN_090) if baseline_090 else (70, REFERENCE, RUN)
    if sha256(reference.read_bytes()).hexdigest() != digest:
        raise ValueError(f"Unexpected reference archive SHA-256 for run {run}")
    output.parent.mkdir(parents=True, exist_ok=True)
    failures = set()
    rows = []
    controls = []
    crops = {}
    with ZipFile(reference) as a, ZipFile(candidate) as b:
        keys = scenes(a, expected)
        candidate_names = set(json.loads(b.read("evidence/visual-checks.json"))["screens"])
        # Archived migration builds can still be checked against the 0.7.1 pin.
        split = baseline_090 or bool(TABS & candidate_names)
        about = baseline_090 or bool(ABOUT & candidate_names)
        additions = (TABS if split else set()) | (ABOUT if about else set())
        if "watch-d1" in candidate_names or "watch-official" in candidate_names:
            additions |= {"watch-d1","watch-official"}
        if WATCH_MODES & candidate_names:
            additions |= WATCH_MODES
        if "privacy-range" in candidate_names or "ask-review-draft" in candidate_names:
            additions |= {"privacy-range","ask-review-draft"}
        if "privacy-backup" in candidate_names or "ask-review-menu" in candidate_names:
            additions |= {"privacy-backup","ask-review-menu"}
        if "ask-restored-draft" in candidate_names:
            additions |= {"ask-restored-draft"}
        if "ask-rate-limit" in candidate_names:
            additions |= {"ask-rate-limit"}
        if CHAT_SCROLL & candidate_names:
            additions |= CHAT_SCROLL
        if UPDATE & candidate_names:
            additions |= UPDATE
        if COMPACT & candidate_names:
            additions |= COMPACT
        if not baseline_090 and WATCH & candidate_names:
            additions |= WATCH
        if scenes(b, expected, additions) != keys or len(keys) != expected + 27:
            raise ValueError(f"Expected the same {expected + 27} scenes as the reference")
        pairs = [pair for pair in PAIRS if not (split and pair[1] == "evidence/model-direct.png")]
        for p in sorted(keys):
            if len(PurePosixPath(p).parts) != 2 or ".." in p:
                raise ValueError(f"Invalid scene path: {p}")
            old, new = rgba(a, p), rgba(b, p)
            if old.shape != new.shape:
                raise ValueError(f"{p}: expected {old.shape}, got {new.shape}")
            for before, after, box, _ in pairs:
                if p in (before, after):
                    x, y, right, bottom = box
                    crops[p, box] = np.stack([im[y:bottom, x:right, :3] for im in (old, new)])
            opaque = bool((new[:, :, 3] == 255).all())
            diff = np.abs(new[:, :, :3] - old[:, :, :3])
            row = dict(scene=p, exact=opaque and not diff.any(), opaque=opaque, **metrics(diff))
            name = PurePosixPath(p).stem
            exclude = None
            if name=="privacy" and "privacy-range" in candidate_names:
                # 0.9.9 expands the history flyout. Keep the rest of the UI
                # pixel-gated and verify the hierarchy inside the new panel.
                exclude = (968,120,1396,501)
                def color(y1,y2):
                    ink=new[y1:y2,1016:1235,:3]
                    return (int(((ink[:,:,2]-ink[:,:,0])>95).sum()),
                            int(((ink[:,:,0]-ink[:,:,2])>75).sum()),
                            int((ink[:,:,0]<115).sum()))
                details=[color(a,b) for a,b in [(230,268),(278,321),(321,356),(360,399)]]
                row["historyActions"]=details
                if (details[0][0]<140 or min(details[1][2],details[2][2])<140
                        or details[3][1]<140 or any(c[1]>8 for c in details[:3])):
                    failures.add(p)
            if split and name in RELAYOUT:
                exclude = (392, 44, 1048, 856)
            elif about and name in SETTINGS:
                # The expanded retention footer moves down 33 logical pixels.
                exclude = (834, 696, 951, 763)
            if "privacy-backup" in candidate_names:
                # The 0.9.9 fixture selects WGC limited instead of WGC full.
                # Gate the selected and unselected options independently.
                def amount(box, blue=False):
                    x,y,r,b=box
                    z=new[y:b,x:r,:3]
                    return int(((z[:,:,2]-z[:,:,0]>100) if blue else (z[:,:,0]<120)).sum())
                if p=="evidence/picker.png":
                    lower=[(669,449,943,507),(669,507,943,563)]
                    row["selectedInk"]=[amount(box,True) for box in lower]
                    if min(map(amount,lower))<350 or row["selectedInk"][0]<140 or row["selectedInk"][1]>15:
                        failures.add(p)
                    # Preserve DDA and the picker frame including its title.
                    boxes=[(850,348,910,380),(662,449,951,563),(834,696,951,763)]
                    stable=diff.copy()
                    for x,y,r,bottom in boxes:
                        stable[y:bottom,x:r]=0
                    exclude=None
                    row.update(excludedBoxes=boxes,gated=metrics(stable))
                elif name in ("ask-permission","ask-image-permission"):
                    # Extra scope line and explicit one-time action move the
                    # buttons. Gate the scope, content, primary and grant state.
                    image=name=="ask-image-permission"
                    exclude=(949,124,1378,650) if image else (949,236,1378,493)
                    scope,body,primary,remember = (
                        [(951,462,1374,499),(951,499,1374,572),(1220,572,1376,617),(1080,572,1220,617)]
                        if image else
                        [(951,236,1323,268),(951,268,1373,365),(1244,369,1376,440),(1090,369,1244,440)])
                    counts = [amount(scope),amount(body),amount(primary,True),amount(remember,True)]
                    row["consentInk"]=counts
                    if counts[0]<220 or counts[1]<1650 or counts[2]<2000 or (
                            counts[3]>10 if image else counts[3]<160):
                        failures.add(p)
                    if image and amount((951,381,1376,413),True)<150:
                        failures.add(p)
            if name=="watch-service" and {"watch-d1","watch-official"} <= candidate_names:
                # Compare the original fields, grants and footer with 0.9.0.
                # The provider selector replaces static help. Its two actual
                # selection states and reset grants are gated independently.
                boxes=[(445,101,665,145),(408,174,1032,212),
                       (408,300,493,326),(408,605,1032,629)]
                if WATCH_MODES <= candidate_names:
                    # The third grant and the repositioned warning are both
                    # checked in the native service and reset scenes.
                    boxes[-1:] = [(408,484,1032,548), (408,548,1032,612),
                                  (408,612,1032,681), (408,681,1032,717)]
                stable=diff.copy()
                for x,y,right,bottom in boxes:
                    if np.count_nonzero(diff[y:bottom,x:right].max(axis=2)>20)<50:
                        failures.add(p)
                    stable[y:bottom,x:right]=0
                row.update(excludedBoxes=boxes,gated=metrics(stable))
                if np.any(stable>20):
                    failures.add(p)
            if name == "watch-review" and WATCH_MODES <= candidate_names:
                # All three states and their disclosure are separately gated.
                exclude = (408,447,1032,713)
            if name == "model-memory" and COMPACT & candidate_names:
                # Only these labels and the secondary Back were restyled.
                # Keep all switches, entries, note controls and separators gated.
                boxes = [(460, 65, 800, 108), (552, 306, 877, 336),
                         (423, 704, 1017, 757), (898, 774, 1019, 819)]
                stable = diff.copy()
                for x, y, right, bottom in boxes:
                    stable[y:bottom, x:right] = 0
                row.update(excludedBoxes=boxes, gated=metrics(stable))
            if exclude:
                row.update(excludedBox=exclude, gated=metrics(diff, exclude))
            rows.append(row)
            gate = row.get("gated", row)
            if not opaque or gate["changed"] > 0.007 or gate["mae"] > 0.6 or gate["local"] > 0.32:
                failures.add(p)
            if not row["exact"]:
                dest = output.parent / "diff" / p
                dest.parent.mkdir(parents=True, exist_ok=True)
                heat = (diff * 4).clip(0, 255).astype(np.uint8)
                if not opaque:
                    heat[new[:, :, 3] != 255] = (255, 0, 255)
                Image.fromarray(heat).save(dest)
        if split:
            # Reuse the original signed on/off pixel delta at the relocated
            # switch. A missing, disabled or reversed switch must still fail.
            before, after = "evidence/model-privacy.png", "evidence/model-direct.png"
            box = (975, 212, 1017, 237)
            pair = {}
            for old_path, new_path in (("evidence/model-editor.png", before), (after, after)):
                old, new = rgba(a, old_path), rgba(b, new_path)
                if new.shape != old.shape:
                    raise ValueError(f"{new_path}: unexpected canvas size")
                pair[new_path] = np.stack((old[134:159, 975:1017, :3], new[212:237, 975:1017, :3]))
            control = check_control(pair, before, after, box, 20)
            control.update(referenceBefore="evidence/model-editor.png", referenceBox=(975, 134, 1017, 159))
            controls.append(control)
            if not control["passed"]:
                failures.update((before, after))
    for before, after, box, contrast in pairs:
        pair = {p: crops[p, box] for p in (before, after)}
        control = check_control(pair, before, after, box, contrast)
        controls.append(control)
        if not control["passed"]:
            failures.update(p for p, (old, new) in pair.items() if not np.array_equal(old, new))
    report = dict(referenceRun=run, candidate=sha256(candidate.read_bytes()).hexdigest(),
                  exact=sum(r["exact"] for r in rows), checked=len(rows), failures=sorted(failures),
                  rows=rows, controls=controls)
    output.write_text(json.dumps(report, indent=2), encoding="utf8")
    print("Exact matches", report["exact"], "/", report["checked"],
          "controls", sum(c["passed"] for c in controls), "/", len(controls),
          "failures", report["failures"])
    return int(bool(failures))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--baseline-090", action="store_true")
    for name in ("reference", "candidate", "output"):
        parser.add_argument(name, type=Path)
    sys.exit(compare(**vars(parser.parse_args())))
