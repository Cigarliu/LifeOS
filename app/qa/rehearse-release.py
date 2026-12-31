"""Exercise the exact publisher and client on local candidate EXEs without a release key."""
from pathlib import Path
import os
import shutil
import subprocess
import sys
import tempfile
import tomllib

APP = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(APP / "installer"))
from manifest import create, Ed25519PrivateKey, b64

version = tomllib.loads((APP / "Cargo.toml").read_text("utf8"))["package"]["version"].split("-")[0]  # isolated future stable manifest
with tempfile.TemporaryDirectory() as temp:
    folder = Path(temp)
    for kind, source in zip(["Portable", "Setup"], sys.argv[1:], strict=True):
        shutil.copyfile(source, folder / f"LifeOS-{version}-{kind}-x64.exe")
    key = Ed25519PrivateKey.generate()
    create(folder, version, (APP / "installer/notes.md").read_text("utf8"), key,
           b64(key.public_key().public_bytes_raw()))
    subprocess.run([sys.executable, "qa/test-gate.py", "--bin", "lifeos",
                    "updater::tests::signed_release_assets", "--", "--exact", "--ignored", "--nocapture"],
                   cwd=APP, env=dict(os.environ, LIFEOS_REHEARSAL=temp), check=True)
