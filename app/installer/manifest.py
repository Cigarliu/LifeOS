"""Prepare a stable release locally or in the protected publish job. Requires cryptography."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import sys
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

PROJECT = "Cigarliu/LifeOS"
b64 = lambda data: base64.b64encode(data).decode("ascii")


def create(folder, version, notes, key, expected):
    if not re.fullmatch(r"(?:0|[1-9][0-9]*)(?:\.(?:0|[1-9][0-9]*)){2}", version):
        raise ValueError("Expected stable version")
    pub = key.public_key()
    if b64(pub.public_bytes_raw()) != expected:
        raise ValueError("Signing key does not match the public key in the release build")
    doc = dict(schema=1, repository=PROJECT, tag_name="v"+version, draft=False,
               prerelease=False, body=notes.strip(), assets=[])
    for kind in ("Portable", "Setup"):
        name = f"LifeOS-{version}-{kind}-x64.exe"
        blob = (folder / name).read_bytes()
        if not (0 < len(blob) <= 24*1024**2) or not blob.startswith(b"MZ"):
            raise ValueError("Bad package " + name)
        doc["assets"].append(dict(name=name, size=len(blob), state="uploaded",
            digest="sha256:"+hashlib.sha256(blob).hexdigest(),
            browser_download_url=f"https://github.com/{PROJECT}/releases/download/v{version}/{name}"))
    data = json.dumps(doc, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
    signature = key.sign(data)
    pub.verify(signature, data)
    out = json.dumps(dict(payload=data.decode(), signature=b64(signature)), ensure_ascii=False).encode()
    if len(out) > 64*1024:
        raise ValueError("Oversized manifest")
    (folder / "latest.json").write_bytes(out)
    (folder / "update-key.txt").write_text(expected+"\n", encoding="ascii")


if __name__ == "__main__":
    # Only the isolated tag job receives the secret. Never pass it on the command line.
    seed = base64.b64decode(os.environ.pop("LIFEOS_UPDATE_SIGNING_KEY"), validate=True)
    create(Path(sys.argv[1]), sys.argv[2], Path(sys.argv[3]).read_text(encoding="utf-8"),
           Ed25519PrivateKey.from_private_bytes(seed), os.environ["LIFEOS_UPDATE_PUBLIC_KEY"])
