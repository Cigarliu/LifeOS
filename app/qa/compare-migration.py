"""Compare the actual 0.6.7 reference render and a migration build. No masks.

Usage: python qa/compare-migration.py reference.zip candidate.zip report.json
The two files are Native-UI-evidence ZIPs directly downloaded from Actions.
A tolerance allows dynamic clock labels and animated indicators. Inspect the
diffs for nonidentical scenes even when the numeric gate passes.
"""
from hashlib import sha256
from io import BytesIO
from pathlib import Path, PurePosixPath
import json
import sys
from zipfile import ZipFile

import numpy as np
from PIL import Image

REFERENCE = "dd337433d4b12ef5358f2b27910d8c16fe7b6593006e9b8938bfe2bcccf96f60"
RUN = 52566541709


def scenes(z):
    meta = json.loads(z.read("evidence/visual-checks.json"))
    assert not meta["failures"] and len(meta["screens"]) == 70
    return {"evidence/" + s + ".png" for s in meta["screens"]} | {
        p for p in z.namelist() if p.startswith("parity/") and p.endswith(".png")
    }


def rgb(z, p):
    with Image.open(BytesIO(z.read(p))) as im:
        assert 0 < im.width <= 4096 and 0 < im.height <= 4096, (p, im.size)
        return np.asarray(im.convert("RGB"), dtype=np.int16)


def compare(reference, candidate, output):
    assert sha256(reference.read_bytes()).hexdigest() == REFERENCE
    failures = []
    rows = []
    with ZipFile(reference) as a, ZipFile(candidate) as b:
        keys = scenes(a)
        assert scenes(b) == keys and len(keys) == 97
        for p in sorted(keys):
            assert len(PurePosixPath(p).parts) == 2 and ".." not in p
            old, new = rgb(a, p), rgb(b, p)
            assert old.shape == new.shape, p
            diff = np.abs(new - old)
            mask = diff.max(axis=2) > 20
            changed = float(mask.mean())
            mae = float(diff.mean())
            # Keep a second check for concentrated changes in a control.
            local = max(float(tile.mean()) for strip in np.array_split(mask, 9) for tile in np.array_split(strip, 12, axis=1))
            row = dict(scene=p, exact=bool(not diff.any()), changed=changed, mae=mae, local=local)
            rows.append(row)
            if changed > 0.007 or mae > 0.6 or local > 0.32:
                failures.append(p)
            if not row["exact"]:
                dest = output.parent / "diff" / p
                dest.parent.mkdir(parents=True, exist_ok=True)
                Image.fromarray((diff * 4).clip(0, 255).astype(np.uint8)).save(dest)
    report = dict(referenceRun=RUN, candidate=sha256(candidate.read_bytes()).hexdigest(),
                  exact=sum(r["exact"] for r in rows), checked=len(rows), failures=failures, rows=rows)
    output.write_text(json.dumps(report, indent=2), encoding="utf8")
    print("Exact matches", report["exact"], "/", report["checked"], "failures", failures)
    return int(bool(failures))


if __name__ == "__main__":
    sys.exit(compare(*map(Path, sys.argv[1:])))
