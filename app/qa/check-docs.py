"""Ensure the current version and the README resources ship together."""
from pathlib import Path
import base64
import hashlib
import re
import tomllib
from urllib.parse import unquote

root = Path(__file__).resolve().parents[2]
def read(name):
    return (root / name).read_text(encoding="utf-8")

version = tomllib.loads(read("app/Cargo.toml"))["package"]["version"]
stable = version.split("-")[0]
for package in ("app/core", "win"):
    if tomllib.loads(read(package + "/Cargo.toml"))["package"]["version"] != version:
        raise ValueError(f"Mixed version in {package}")
docs = ["README.md", "COPYRIGHT.md", "app/ARCHITECTURE.md", "app/EVIDENCE.md",
        "app/GATES.md", "app/PLATFORM.md", "app/README.md", "app/installer/UPDATES.md",
        "app/installer/notes.md", "app/qa/rig/README.md", "tools/bench/README.md",
        "tools/bench/EFG.md", "app/model/NOTICE.txt"]
for doc in docs:
    body = read(doc)
    if stable not in body or "Cigarliu" not in body:
        raise ValueError(f"Missing release credit or version in {doc}")
    for match in re.findall(r'(?:\]\(|(?:src|srcset|href)=")([^)"\s]+)', body):
        if match.startswith(("https://", "http://", "#")):
            continue
        target = ((root / doc).parent / unquote(match.partition("#")[0])).resolve()
        if not target.is_relative_to(root) or not target.exists():
            raise ValueError(f"Missing reference in {doc}: {match}")
key = read("app/installer/update-key.txt").strip()
fingerprint = hashlib.sha256(base64.b64decode(key, validate=True)).hexdigest()
if fingerprint not in read("app/installer/UPDATES.md"):
    raise ValueError("Wrong update key fingerprint")
pins = re.findall(r"^ +LIFEOS_UPDATE_PUBLIC_KEY: (.+)$", read(".github/workflows/rewind.yml"), re.M)
if not pins or any(v != repr(key) for v in pins):
    raise ValueError("Update verification keys do not match")
readme = read("README.md")
for asset in ("Windows-x64.zip","Setup-x64.exe","Demo.html"):
    if f'/download/v{stable}/LifeOS-{stable}-{asset}' not in readme:
        raise ValueError(f"Missing download link for {asset}")
for url in re.findall(r'/releases/(?:tag|download)/(v[0-9.]+)',readme):
    if url != "v" + stable:
        raise ValueError(f"Stale release link {url}")
print(f"LifeOS {stable}: checked {len(docs)} project documents, local links and download URLs")
