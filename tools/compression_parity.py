"""Cross-decode bounded NONE/Zstd streams between the pinned JVM and Rust hosts."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import urllib.request

from platform_conformance import Runtime


def transform(runtime, data, codec, decompress):
    handle = runtime.command("POST", "/compression", {"codec": codec, "decompress": decompress})["id"]
    route = "/api/web-ui/platform/compression?handle=" + handle
    headers = {"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"}

    def write():
        for offset in range(0, len(data), 65536):
            assert runtime.http("PUT", route, body=data[offset:offset + 65536]) == (200, True)
        assert runtime.command("POST", "/compression/finish?handle=" + handle) is True

    try:
        with ThreadPoolExecutor(max_workers=1) as worker:
            pending = worker.submit(write)
            output = bytearray()
            while True:
                request = urllib.request.Request(runtime.base + route, headers=headers)
                with urllib.request.urlopen(request, timeout=10) as response:
                    chunk = response.read(1024 * 1024 + 1)
                    assert len(chunk) <= 1024 * 1024
                    output.extend(chunk)
                    assert len(output) <= 4 * 1024 * 1024
                    end = response.headers.get("X-FolderSpan-End")
                    assert end in ("true", "false")
                    if end == "true":
                        break
            pending.result(timeout=10)
            return bytes(output)
    finally:
        runtime.command("DELETE", "/resources?handle=" + handle)


def run(jvm, rust):
    for label, source, target in (("JVM -> Rust", jvm, rust), ("Rust -> JVM", rust, jvm)):
        for codec in (0, 1):
            for size in (0, 65537, 2 * 1024 * 1024 + 13):
                data = bytes(n % 251 for n in range(size))
                encoded = transform(source, data, codec, False)
                if codec == 1:
                    assert encoded.startswith(bytes.fromhex("28b52ffd"))
                assert transform(target, encoded, codec, True) == data
        print(label + ": NONE/Zstd, empty/boundary/multi-chunk bytes matched", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for kind in ("jvm", "rust"):
        parser.add_argument("--" + kind + "-base", required=True)
        parser.add_argument("--" + kind + "-secret-file", type=Path, required=True)
    args = parser.parse_args()
    jvm = Runtime(args.jvm_base, args.jvm_secret_file.read_text().strip())
    try:
        rust = Runtime(args.rust_base, args.rust_secret_file.read_text().strip())
        try:
            run(jvm, rust)
        finally:
            rust.close()
    finally:
        jvm.close()
