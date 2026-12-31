"""Linux CI only. Measure the synthetic decision suite with a disposable CPU server."""
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request
import zipfile


TARGET = Path(__file__).resolve().parents[1] / "target"
CLIENT = TARGET / "debug/lifeos-decisions"
HOST = "127.0.0.1"
CASES = 40
SERVER = (
    "https://github.com/ggml-org/llama.cpp/releases/download/b7070/llama-b7070-bin-ubuntu-x64.zip",
    "33e712808d514be00e96b152aad744845f4b3315844dba6487fb22c6b1202e0a",
)
MODEL_05 = (
    "https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/main/qwen2.5-0.5b-instruct-q4_k_m.gguf",
    "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db",
)

MODEL_15 = (
    "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf",
    "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e",
)


def download(asset, path):
    url, expected = asset
    digest = hashlib.sha256()
    # Anonymous public GETs only. Ignore proxy credentials from the runner.
    public = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with public.open(url, timeout=90) as response, path.open("xb") as out:
        while chunk := response.read(1024 * 1024):
            if out.tell() + len(chunk) > (1200 if asset == MODEL_15 else 600) * 1024 * 1024:
                raise ValueError(f"Oversized download for {path.name}")
            digest.update(chunk)
            out.write(chunk)
    if digest.hexdigest() != expected:
        raise ValueError(f"SHA-256 mismatch for {path.name}")


def prepare(directory):
    archive = directory / "llama.zip"
    download(SERVER, archive)
    with zipfile.ZipFile(archive) as package:
        for entry in package.infolist():
            # Only the server and its adjacent shared objects are needed.
            name = Path(entry.filename).name
            if name == "llama-server" or (name.startswith("lib") and ".so" in name):
                with package.open(entry) as src, (directory / name).open("xb") as dst:
                    shutil.copyfileobj(src, dst)
    executable = directory / "llama-server"
    executable.chmod(0o700)
    return executable


def get(port, path):
    # No redirects or proxies for either local probe.
    conn = http.client.HTTPConnection(HOST, port, timeout=3)
    try:
        conn.request("GET", path)
        response = conn.getresponse()
        return response.read(65536) if response.status == 200 else b""
    finally:
        conn.close()


def ready(server, port):
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        if server.poll() is not None:
            raise RuntimeError(f"llama-server exited during startup ({server.returncode})")
        try:
            body = get(port, "/health")
            if body and json.loads(body).get("status") == "ok":
                return
        except (OSError, http.client.HTTPException):
            pass
        time.sleep(0.25)
    raise TimeoutError("llama-server failed to become ready")


def generated(port):
    for line in get(port, "/metrics").splitlines():
        if line.startswith(b"llamacpp:tokens_predicted_total "):
            return int(float(line.split()[1]))
    raise RuntimeError("Missing llama-server generation counter")


def utilization(pid):
    # Read only our private inference child, excluding the CLI and build.
    status = Path(f"/proc/{pid}/status").read_text()
    peak_kib = int(next(line for line in status.splitlines() if line.startswith("VmHWM:")).split()[1])
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return peak_kib, (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")


def measure(directory, executable):
    with socket.socket() as sock:
        sock.bind((HOST, 0))
        port = sock.getsockname()[1]
    # Neither child inherits credentials, profile configuration or model URLs.
    env = {"HOME": str(directory), "LANG": "C.UTF-8", "PATH": "/usr/bin:/bin"}
    command = [
        executable, "--host", HOST, "--port", str(port), "--model", "model.gguf",
        "--alias", "small", "--ctx-size", "4096", "--parallel", "1", "--threads", "2",
        "--no-webui", "--metrics",
    ]
    launch = time.monotonic()
    server = subprocess.Popen(
        command, cwd=directory, env=dict(env, LD_LIBRARY_PATH=str(directory)),
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        ready(server, port)
        before = generated(port)
        _, cpu = utilization(server.pid)
        started = time.monotonic()
        # Leave the client time to flush a partial report after its 600 s budget.
        client = subprocess.run(
            [CLIENT, "--small"], cwd=directory, stdin=subprocess.DEVNULL, timeout=630,
            env=dict(env, LIFEOS_LAB_URL=f"http://{HOST}:{port}/v1", LIFEOS_LAB_MODEL="small"),
        )
        if client.returncode not in (0, 3) or server.poll() is not None:
            raise RuntimeError("The decision client or inference server exited unexpectedly")
        elapsed = time.monotonic() - started
        peak, after = utilization(server.pid)
        return client.returncode, generated(port) - before, {
            "peak_rss_kib": peak, "cpu_seconds": round(after - cpu, 3),
            "startup_seconds": round(started - launch, 3),
            "run_seconds": round(elapsed, 3),
        }
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
            server.wait()


def validate(report, code, tokens):
    arms = report["arms"]
    local = arms["local"]
    print("Small model status",local["status"],"generated",tokens,"summary",local.get("summary"),"transport",local.get("transport"),"errors",[row["error"] for row in local["cases"] if row["error"]][:3], flush=True)
    if (report["synthetic"] is not True or report["suite"] != "activity-v1"
            or report["planned"] != CASES or arms["rules"]["status"] != "complete"
            or arms["cloud"]["status"] != "unavailable"
            or local["status"] != "complete"):
        raise ValueError("Expected synthetic rules and small-model results only")
    cases = local["cases"]
    if [case["id"] for case in cases] != [f"s{i:02}" for i in range(1, CASES + 1)]:
        raise ValueError("Missing or duplicate small-model cases")
    completed = skipped = 0
    for case in cases:
        if case["error"] is None:
            answer = case["actual"]
            if (not isinstance(answer, dict) or set(answer) != {"boundary", "memory", "wake"}
                    or any(v is not None and type(v) is not bool for v in answer.values())
                    or type(case["elapsed_us"]) not in (int, float) or case["elapsed_us"] <= 0):
                raise ValueError("Invalid measured decision")
            completed += 1
        elif case["actual"] is not None:
            raise ValueError("Failed cases cannot supply a decision")
        elif case["elapsed_us"] is None:
            skipped += 1
    summary = local["summary"]
    transport = local["transport"]
    expected = (completed, CASES - completed - skipped, skipped)
    # Connections may drop after generation. The server must have generated
    # at least as many tokens as the client counted in successful HTTP replies.
    if (transport["requests"] != CASES - skipped or transport["response_body_bytes"] <= 0
            or not 0 < completed <= transport["metered"] <= transport["requests"]
            or not completed <= transport["output_tokens"] <= tokens
            or expected != (summary["completed"], summary["errors"], summary["skipped"])
            or (completed == CASES) != (local["status"] == "complete")
            or code != (0 if completed == CASES else 3)):
        raise ValueError("No verified generation or inconsistent measurement counts")
    print(f"Qwen2.5 Q4_K_M, llama.cpp b7070, {tokens} generated tokens, "
          f"{completed}/{CASES} decisions, {skipped} skipped")


def main():
    if not CLIENT.is_file():
        raise FileNotFoundError(CLIENT)
    with tempfile.TemporaryDirectory(prefix="lifeos-small-") as tmp:
        directory = Path(tmp)
        server = prepare(directory)
        # Same CPU runner, same grammar and same 40 cases. No concurrent servers.
        measurements = []
        for model, size, suffix in ((MODEL_05, "0.5B", ""), (MODEL_15, "1.5B", "-15")):
            model_path = directory / "model.gguf"
            print(f"Running {size} with pinned Q4_K_M weights", flush=True)
            download(model, model_path)
            code, tokens, usage = measure(directory, server)
            report = directory / "LifeOS-100-rc1-Decisions.json"
            html = report.with_suffix(".html")
            validate(json.loads(report.read_text(encoding="utf-8")), code, tokens)
            if not html.stat().st_size or usage["peak_rss_kib"] <= 0 or usage["cpu_seconds"] <= 0:
                raise ValueError("Missing measurement evidence")
            usage.update(model=f"Qwen2.5-{size}-Instruct Q4_K_M", sha256=model[1],
                         tokens=tokens, model_bytes=model_path.stat().st_size)
            measurements.append(usage)
            for source in (report, html):
                shutil.copyfile(source, TARGET / ("ci-decisions-small" + suffix + source.suffix))
                source.unlink()
            model_path.unlink()
        (TARGET / "ci-decisions-small-runners.json").write_text(
            json.dumps(measurements, indent=2), encoding="utf-8")


if __name__ == "__main__":
    main()
