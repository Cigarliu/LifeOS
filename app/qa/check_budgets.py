"""Check the shipping UPX image or one paired, 24 h SQLite growth measurement."""
import argparse
import hashlib
import json
from pathlib import Path

PACKED_LIMIT = 10 * 1024 * 1024
SQLITE_DAY_LIMIT = 5_000_000


def packed_size(folder):
    exe = folder / "LifeOS.exe"
    size = exe.stat().st_size
    if not 0 < size <= PACKED_LIMIT:
        raise ValueError(f"Packed LifeOS.exe is {size} bytes, expected 1..{PACKED_LIMIT}")
    meta = json.loads((folder / "UPX.json").read_text(encoding="utf-8-sig"))
    image = exe.read_bytes()
    if (len(image) != size or meta["packed_bytes"] != size or meta["original_bytes"] <= size
            or meta["commit"] != (folder / "COMMIT").read_text(encoding="ascii").strip()
            or meta["packed_sha256"] != hashlib.sha256(image).hexdigest() or b"UPX!" not in image):
        raise ValueError("Packed LifeOS.exe does not match the UPX build evidence")
    return size


def sqlite_day(baseline_growth, candidate_growth):
    # Same replay, no pruning, growth in bytes after successful checkpoints.
    if min(baseline_growth, candidate_growth) < 0:
        raise ValueError("A shrinking database is not a valid growth measurement")
    added = candidate_growth - baseline_growth
    if added > SQLITE_DAY_LIMIT:
        raise ValueError(f"Added SQLite growth is {added} bytes/24h, limit {SQLITE_DAY_LIMIT}")
    return added


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    checks = parser.add_subparsers(dest="check", required=True)
    checks.add_parser("packed").add_argument("folder", type=Path)
    day = checks.add_parser("sqlite-day")
    day.add_argument("--baseline-growth", type=int, required=True)
    day.add_argument("--candidate-growth", type=int, required=True)
    args = parser.parse_args()
    if args.check == "packed":
        print(f"UPX LifeOS.exe {packed_size(args.folder)} / {PACKED_LIMIT} bytes")
    else:
        delta = sqlite_day(args.baseline_growth, args.candidate_growth)
        print(f"Added SQLite growth {delta} / {SQLITE_DAY_LIMIT} bytes per 24h")
