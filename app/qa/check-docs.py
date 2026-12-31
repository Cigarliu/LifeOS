"""Ensure the current version and the README resources ship together."""
from pathlib import Path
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
readme = read("README.md")
for asset in ("Windows-x64.zip","Setup-x64.exe","Demo.html"):
    if f'/download/v{stable}/LifeOS-{stable}-{asset}' not in readme:
        raise ValueError(f"Missing download link for {asset}")
for url in re.findall(r'/releases/(?:tag|download)/(v[0-9.]+)',readme):
    if url != "v" + stable:
        raise ValueError(f"Stale release link {url}")
print(f"LifeOS {stable}: checked {len(docs)} project documents, local links and download URLs")
