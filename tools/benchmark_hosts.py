"""Compare pinned JVM and Rust hosts on one Linux machine with the same JS artifact."""
import argparse
import contextlib
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import signal
import socket
import statistics
import subprocess
import tarfile
import tempfile
import threading
import time
import urllib.parse
import urllib.request

from platform_conformance import Runtime
from smoke import memory
from web_artifact import verify

ROOT = Path(__file__).resolve().parents[1]
BASE = "http://127.0.0.1:12043"
SAMPLES = 5
CHUNK = bytes(range(256)) * 4096
TRANSFER_MIB = 128


def tree_bytes(root):
    return sum(p.stat().st_size for p in root.rglob("*") if p.is_file())


@contextlib.contextmanager
def host(name, state, args, previous_secret=None):
    state.mkdir(exist_ok=True)
    environment = {**os.environ, "XDG_DATA_HOME": str(state / "xdg"),
                   "XDG_CONFIG_HOME": str(state / "config"), "XDG_CACHE_HOME": str(state / "cache")}
    for key in ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS"):
        environment.pop(key, None)
    if name == "rust":
        command = [str(args.binary), "--data-dir", str(state / "data"),
                   "--web-root", str(args.web_root), "--port", "12043"]
    else:
        (state / "home").mkdir(exist_ok=True)
        properties = {"user.home": state / "home", "java.util.prefs.userRoot": state / "prefs",
                      "folderspan.webUi.root": args.web_root}
        environment["JAVA_TOOL_OPTIONS"] = " ".join(f'-D{key}="{value}"' for key, value in properties.items())
        command = [str(args.jvm_distribution / "bin/FolderSpan-Runtime")]
    with (state / "runtime.log").open("wb") as log:
        before = time.perf_counter()
        process = subprocess.Popen(command, env=environment, stdin=subprocess.DEVNULL,
                                   stdout=log, stderr=subprocess.STDOUT)
        try:
            deadline = time.monotonic() + 45
            secret = previous_secret
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError(name + " exited before readiness")
                text = (state / "runtime.log").read_text(errors="replace")
                match = re.search(r"fwui_[0-9a-fA-F_]+", text)
                if match:
                    secret = match[0]
                if secret:
                    try:
                        with urllib.request.urlopen(BASE, timeout=.2) as response:
                            if response.status == 200:
                                break
                    except OSError:
                        pass
                time.sleep(.005)
            else:
                raise TimeoutError(name + " readiness")
            elapsed = time.perf_counter() - before
            if previous_secret:
                assert secret == previous_secret, "Existing credentials unexpectedly rotated"
            yield process, secret, elapsed
        finally:
            if process.poll() is None:
                process.send_signal(signal.SIGINT if name == "rust" else signal.SIGTERM)
                try:
                    process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                    raise RuntimeError(name + " failed graceful shutdown")
            expected = {0} if name == "rust" else {0, 143, -signal.SIGTERM}
            if process.returncode not in expected:
                raise RuntimeError(f"{name} shutdown code {process.returncode}")


def transfer(process, runtime, source):
    readings = [memory(process.pid)]
    stopped = threading.Event()

    def sample():
        while not stopped.wait(.01):
            readings.append(memory(process.pid))

    observer = threading.Thread(target=sample, daemon=True)
    observer.start()
    try:
        before = time.perf_counter()
        headers = {"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"}
        for offset in range(0, TRANSFER_MIB * len(CHUNK), len(CHUNK)):
            query = urllib.parse.urlencode({"path": str(source), "offset": offset, "length": len(CHUNK)})
            request = urllib.request.Request(BASE + "/api/web-ui/platform/files/content?" + query, headers=headers)
            with urllib.request.urlopen(request, timeout=15) as response:
                assert response.read() == CHUNK
        elapsed = time.perf_counter() - before
    finally:
        stopped.set()
        observer.join(timeout=3)
    assert readings and all(x is not None for x in readings)
    return {"transferBytes": TRANSFER_MIB * len(CHUNK), "transferSeconds": elapsed,
            "readMiBPerSecond": TRANSFER_MIB / elapsed,
            "observedTransferRssBytes": max(readings) * 1024}


def main(args):
    assert platform.system() == "Linux", "Run both hosts on the selected Linux machine"
    lock = json.loads((ROOT / "upstream.lock.json").read_text())
    artifact = verify(args.web_root, lock)
    assert artifact["kind"] == "js"
    assert (args.jvm_distribution / "bin/FolderSpan-Runtime").is_file()
    assert (args.jvm_distribution / "lib/runtime/release").is_file()
    with socket.socket() as probe:
        assert probe.connect_ex(("127.0.0.1", 12043)) != 0, "Port 12043 is already in use"
    records = {"jvm": [], "rust": []}
    with tempfile.TemporaryDirectory(prefix="fair-host-benchmark-", dir=ROOT / ".cache") as temp:
        root = Path(temp)
        source = root / "same-source.bin"
        with source.open("wb") as stream:
            for _ in range(TRANSFER_MIB):
                stream.write(CHUNK)
        for sample in range(SAMPLES):
            for name in (("jvm", "rust") if sample % 2 == 0 else ("rust", "jvm")):
                state = root / f"{sample}-{name}"
                load = os.getloadavg()
                with host(name, state, args) as (_, secret, fresh):
                    pass
                with host(name, state, args, secret) as (process, _, existing):
                    runtime = Runtime(BASE, secret)
                    try:
                        time.sleep(1)
                        idle = memory(process.pid)
                        assert idle is not None
                        record = {"freshStateStartupSeconds": fresh, "existingStateStartupSeconds": existing,
                                  "idleRssBytes": idle * 1024, "loadAverageBefore": load,
                                  **transfer(process, runtime, source)}
                    finally:
                        runtime.socket.close()
                records[name].append(record)
                print(f"{name} sample {sample + 1}/{SAMPLES}: verified {TRANSFER_MIB} MiB", flush=True)
        # Both archives carry the identical JS tree; the JVM image includes its bundled runtime.
        comparable = root / "jvm-with-web.tar.gz"
        with tarfile.open(comparable, "w:gz", compresslevel=9) as archive:
            archive.add(args.jvm_distribution, arcname="jvm-host")
            archive.add(args.web_root, arcname="jvm-host/web-ui")
        distribution = {"commonJsBytes": tree_bytes(args.web_root),
                        "rustBinaryBytes": args.binary.stat().st_size,
                        "rustPortableArchiveBytes": args.rust_package.stat().st_size,
                        "jvmPackagedImageBytesWithoutWeb": tree_bytes(args.jvm_distribution),
                        "jvmArchiveWithSameJsBytes": comparable.stat().st_size,
                        "javaRuntimeBundledInJvmComparison": True}
    metrics = ("freshStateStartupSeconds", "existingStateStartupSeconds", "idleRssBytes",
               "observedTransferRssBytes", "readMiBPerSecond")
    report = {"version": 1, "upstreamCommit": lock["upstreamCommit"],
              "rustSourceCommit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
              "rustBinarySha256": hashlib.sha256(args.binary.read_bytes()).hexdigest(),
              "jsTreeSha256": lock["web"]["js"]["treeSha256"],
              "platform": platform.platform(), "architecture": platform.machine(),
              "logicalCpus": os.cpu_count(), "samplesPerHost": SAMPLES,
              "javaVersion": subprocess.run([str(args.java_home / "bin/java"), "-version"],
                                            capture_output=True, text=True, check=True,
                                            env={k: v for k, v in os.environ.items() if k not in
                                                 ("JAVA_TOOL_OPTIONS", "_JAVA_OPTIONS", "JDK_JAVA_OPTIONS")}).stderr.strip(),
              "jvmHeapFlags": "JDK defaults; no -Xmx/-Xms override",
              "method": {"order": "alternating JVM/Rust, each with fresh and existing private state",
                         "startup": "process launch to credential availability and first successful GET /; 5 ms polling",
                         "cache": "OS file caches left warm; no privileged cache drop",
                         "idle": "one second after authenticated WSS; browser JS not running",
                         "transfer": "verified sequential loopback HTTP 1 MiB range reads of one warm-cache 128 MiB file",
                         "rss": "per-process VmRSS; transfer observed every 10 ms, not an exact kernel peak"},
              "distribution": distribution, "samples": records,
              "summary": {name: {metric: {"median": statistics.median(row[metric] for row in rows),
                                         "min": min(row[metric] for row in rows),
                                         "max": max(row[metric] for row in rows)}
                                 for metric in metrics}
                          for name, rows in records.items()}}
    assert all(len(rows) == SAMPLES for rows in records.values())
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["summary"], indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    parser.add_argument("--jvm-distribution", type=Path, required=True)
    parser.add_argument("--rust-package", type=Path, required=True)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/folderspan-headless-rust")
    parser.add_argument("--web-root", type=Path, default=ROOT / "web-ui")
    parser.add_argument("--output", type=Path, default=ROOT / "docs/linux-x64-comparison.json")
    arguments = parser.parse_args()
    for key in ("java_home", "jvm_distribution", "rust_package", "binary", "web_root", "output"):
        setattr(arguments, key, getattr(arguments, key).resolve())
    main(arguments)
