"""Fail if the host or the shipping package acquires framework-specific code."""
from pathlib import Path
import re

root = Path(__file__).resolve().parents[1]
src = root / "src"
adapters = {"adapter.rs", "yo_pool.rs", "yo_tools.rs", "yo_transport.rs", "yo_context.rs", "yo_tests.rs"}
for file in src.rglob("*.rs"):
    if file.parent == src / "ask" and file.name in adapters:
        continue
    code = file.read_text(encoding="utf8")
    if file == src / "ask/runtime.rs":
        assert code.count("&super::adapter::YoAgent") == 1
        code = code.replace("&super::adapter::YoAgent", "")
    if re.search(r"\b(?:yoagent|yo_tools|yo_pool|yo_context|yo_transport|adapter|rig_core|rig_agent)\s*::", code):
        raise SystemExit(f"{file} leaks engine types")
for name, lock in [("rig-", root / "Cargo.lock"), ("yoagent", root / "qa/rig/Cargo.lock")]:
    if f'name = "{name}' in lock.read_text(encoding="utf8"):
        raise SystemExit(f"Unexpected {name} dependency in {lock}")
print("Separate engine dependency graphs and framework-neutral host checked.")
