"""Architectural constraints for app/, the shipping code, independent of the legacy prototype."""
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess

APP = Path(__file__).resolve().parents[1]
CORE = APP / "core"
SRC = APP / "src"
WIN = APP.parent / "win"
read = lambda f: f.read_text(encoding="utf-8")
meta = json.loads(subprocess.check_output(
    ["cargo","metadata","--format-version","1","--locked","--no-deps"],cwd=APP))
packages = {p["name"]:p for p in meta["packages"]}
assert set(packages)=={"lifeos","lifeos-core"}, list(packages)
assert not packages["lifeos-core"]["dependencies"]
assert any(d["name"]=="lifeos-core" for d in packages["lifeos"]["dependencies"])
for dep in packages["lifeos"]["dependencies"]:
    if dep["name"].startswith("windows") or dep["name"]=="lifeos-win":
        assert dep["target"]=="cfg(windows)",dep
assert "#![forbid(unsafe_code)]" in read(CORE / "src/lib.rs")
for file in (CORE / "src").rglob("*.rs"):
    assert not re.search(r'\b(windows|lifeos_win|yoagent|rig_core|serde_json)\s*::|#\[cfg\([^\]]*(?:windows|target_os)',read(file)),file
for folder in (WIN / "src",SRC,APP.parent / "tools/bench/src"):
    for file in folder.rglob("*.rs"):
        body=read(file)
        # Only genuine platform and SQLite C entry points may remain.
        if re.search(r'extern\s+"C"',body):
            assert file in (SRC/"db.rs",WIN/"src/protection.rs"),file
            assert re.search(r'(?:sqlite3_open|_localtime64_s)',body),file
        assert "no_mangle" not in body,file
for name in ("capture.rs","platform/replay.rs","platform/session.rs","indexing.rs","budget.rs","ocr.rs"):
    assert not re.search(r'\b(?:windows|native|resident|ui|lifeos_win)\s*::|extern "',read(SRC/name)),name
for name in ("ask","ui","resident"):
    files=list((SRC/name).rglob("*.rs"))
    if (SRC/(name+".rs")).is_file():
        files.append(SRC/(name+".rs"))
    for file in files:
        if file.name=="acceptance.rs": continue
        body=read(file)
        if file.name=="resident.rs":
            body=body.split("#[test]\nfn startup_recovery",1)[0]
        assert not re.search(r'\b(?:SELECT|INSERT INTO|DELETE FROM|UPDATE)\s+[^";]*\b(?:frames|apps|words|breaks|app_titles|options)\b',body),file
        if name=="ui":
            assert not re.search(r'crate::(?:archive|db|resident)::',body),file
for name in ("vision.rs","lab.rs","chat_store.rs","native.rs"):
    body=read(SRC/name).split("#[cfg(test)]\nmod tests")[0]
    assert not re.search(r'\b(?:FROM|INTO|UPDATE) (?:frames|apps|words|breaks)\b',body),name
for name in ("adapter.rs","yo_transport.rs","yo_tools.rs","yo_pool.rs","yo_context.rs"):
    assert not re.search(r'(?:Archive|Db)::|crate::(?:archive|resident|ui)::',read(SRC/"ask"/name)),name
assert "fn search_page(" in read(SRC/"archive/lookup.rs")
assert "AppEvent::Hits" in read(SRC/"ui/shell.rs")
assert "AppCommand::Frame" in read(SRC/"ui/mod.rs")
assert "AppCommand::Find" in read(SRC/"ui/state.rs")
assert "pub db:" not in read(SRC/"archive.rs")
assert len(re.findall(r"^    pub\(super\) ",read(SRC/"ui/state.rs").split("impl Default for Model")[0],re.M))<=32
pins=json.loads(read(APP/"qa/frozen-071.json"))
for file,digest in pins["sha256"].items():
    assert sha256((APP/file).read_bytes()).hexdigest()==digest,file
print("Verified dependency directions, native imports, typed routing and",len(pins["sha256"]),"baseline assets from",pins["ref"])

# The lab may see synthetic observations and aggregate them using core.
# Only its transport adapter is allowed to access an inference service.
lab = next(t for t in packages["lifeos"]["targets"] if t["name"]=="lifeos-decisions")
assert lab["required-features"]==["decision-lab"]
for file in [SRC/"decisions.rs", *(SRC/"decision_lab").glob("*.rs"), *(SRC/"decision_io").glob("*.rs")]:
    code=read(file)
    assert not re.search(r"\b(?:archive|chat_store|model_config|resident|lifeos_win|rusqlite|ask|db)::",code),file
    if file.name!="network.rs":
        assert not re.search(r"\b(?:reqwest|TcpStream|TcpListener|UdpSocket)\b",code),file
assert "decision_lab" not in read(SRC/"main.rs")

# Production watch is separate from the Ask loop. Only the replaceable
# transport sees the network. Neither tool calls nor UI commands can be
# deserialized into approved policies without the host's explicit review.
for file in [SRC/"watch.rs", *(SRC/"watch").rglob("*.rs")]:
    code = read(file)
    assert not re.search(r"\b(?:ask|notification|resident|ui|decision_lab|decision_io|yoagent|rig_core|chat_store|model_config)::",code),file
    if file.name != "provider.rs" and file.name != "tests.rs":
        assert not re.search(r"\b(?:reqwest|TcpStream|TcpListener|UdpSocket)\b",code),file
for file in (SRC/"ask").rglob("*.rs"):
    # Read-only projection of explicitly granted decision capabilities.
    allowed={"Draft"}
    path=file.relative_to(SRC).as_posix()
    if path in {"ask/tools/decision.rs","ask/tools/decision/tests.rs"}:
        allowed.update({"decision_service","DecisionService","Judgment"})
    if path=="ask/tools/decision/tests.rs":
        allowed.add("Watch")
    assert not re.search(r'(?<!tokio::sync::)\bwatch::(?!('+'|'.join(sorted(allowed))+r')\b)',read(file)),file
