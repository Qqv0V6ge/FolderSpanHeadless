"""Linux native smoke test and single-sample measurements; does not compare JVM performance."""
import argparse
import json
import os
from pathlib import Path
import re
import select
import signal
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from protocol_conformance import run

ROOT = Path(__file__).resolve().parents[1]

def memory(pid):
    for line in Path(f"/proc/{pid}/status").read_text().splitlines():
        if line.startswith("VmRSS:"):
            return int(line.split()[1])
    return None

def start(binary, data, web, environment, secret=None):
    before = time.perf_counter()
    process = subprocess.Popen([str(binary), "--data-dir", str(data), "--web-root", str(web),
                                "--bind-address", "127.0.0.1", "--port", "0"],
                               env=environment, stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
    pending = b""
    deadline = time.monotonic() + 30
    try:
        while time.monotonic() < deadline:
            if not select.select([process.stdout], [], [], max(0, deadline - time.monotonic()))[0]:
                break
            part = os.read(process.stdout.fileno(), 4096)
            if not part:
                raise RuntimeError("Runtime exited before listening")
            pending += part
            for line in pending.decode().splitlines():
                if line.startswith("Web UI key (shown once): "):
                    secret = line.split(": ", 1)[1]
                match = re.search(r"^FolderSpanHeadless v\d+: (http://127\.0\.0\.1:\d+) and ", line)
                if match:
                    return process, match[1], secret, time.perf_counter() - before
        raise TimeoutError("Runtime did not become ready")
    except BaseException:
        stop(process)
        raise

def stop(process):
    if process.poll() is None:
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
    if process.returncode != 0:
        raise RuntimeError(f"Runtime failed to exit normally: {process.returncode}")

def main(binary, web):
    if not sys.platform.startswith("linux"):
        raise RuntimeError("This measurement script currently targets Linux")
    with tempfile.TemporaryDirectory(prefix="folderspan-rust-smoke-") as temp:
        root = Path(temp)
        environment = {**os.environ, "XDG_DATA_HOME": str(root / "xdg")}
        data = root / "data"
        process, base, secret, cold = start(binary, data, web, environment)
        try:
            run(base, secret)
        finally:
            stop(process)
        process, base, secret, warm = start(binary, data, web, environment, secret)
        try:
            idle = memory(process.pid)
            login = urllib.request.Request(base + "/api/web-ui/login", data=json.dumps({"secret": secret, "protocolVersion": 1}).encode(),
                                           headers={"Content-Type": "application/json"})
            with urllib.request.urlopen(login, timeout=10) as response:
                token = json.load(response)["sessionToken"]
            path = root / "large-file.bin"
            chunk = bytes(range(256)) * 4096
            with path.open("wb") as stream:
                for _ in range(16):
                    stream.write(chunk)
            headers = {"X-FolderSpan-WebUi-Session": token, "X-FolderSpan-WebUi-Version": "1"}
            peak = idle
            before = time.perf_counter()
            for offset in range(0, path.stat().st_size, len(chunk)):
                query = urllib.parse.urlencode({"path": str(path), "offset": offset, "length": len(chunk)})
                with urllib.request.urlopen(urllib.request.Request(base + "/api/web-ui/platform/files/content?" + query, headers=headers), timeout=10) as response:
                    assert response.read() == chunk
                peak = max(peak, memory(process.pid))
            elapsed = time.perf_counter() - before
            with urllib.request.urlopen(base, timeout=10) as response:
                assert response.status == 200 and response.headers["Content-Type"].startswith("text/html")
            report = {"platform": sys.platform, "binary": str(binary), "samples": 1, "binaryBytes": binary.stat().st_size,
                      "webArtifactBytes": sum(path.stat().st_size for path in web.rglob("*") if path.is_file()),
                      "coldStartupSecondsIncludingRsaCreation": cold, "warmStartupSeconds": warm,
                      "idleRssKiB": idle, "observedTransferRssKiB": peak,
                      "transferBytes": path.stat().st_size, "transferSeconds": elapsed,
                      "readMiBPerSecond": 16 / elapsed,
                      "webIndexServed": True, "jvmComparisonPerformed": False}
            (ROOT / "docs/linux-x64-metrics.json").write_text(json.dumps(report, indent=2) + "\n")
            print(json.dumps(report, indent=2))
        finally:
            stop(process)

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--binary", type=Path, default=ROOT / "target/release/folderspan-headless")
    p.add_argument("--web-root", type=Path, default=ROOT / "web-ui")
    a = p.parse_args()
    main(a.binary.resolve(), a.web_root.resolve())
