"""Transfer production FSAR v2 archives directly between isolated JVM/Rust hosts."""
import argparse
import json
from pathlib import Path
import socket
import tempfile
import time

from platform_conformance import Runtime, free_port


def control(runtime, channel, operation, **values):
    return runtime.command("POST", "/devices/transport?handle=" + channel + "&operation=control",
                           {"operation": operation, **values})


def complete(runtime, transfer):
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        result = runtime.command("GET", "/devices/transfers?handle=" + transfer)
        if result.get("complete"):
            assert not result.get("error"), result
            return result["result"]
        time.sleep(.01)
    raise TimeoutError("Native archive transfer did not complete")


def run(jvm, rust, parent):
    port = free_port()
    with socket.socket() as check:
        check.bind(("127.0.0.1", port + 2))
    listener = jvm.command("POST", "/listeners", {"kind": "device", "port": port,
                                                 "lanAccess": True, "callbackId": "archive-parity"})
    resources = [(jvm, listener["handle"])]
    try:
        client = rust.command("POST", "/devices/connect", {"host": "127.0.0.1", "port": port})["handle"]
        resources.append((rust, client))
        header, body = jvm.event()
        assert header["eventType"] == "device-accepted"
        server = json.loads(body)["handle"]
        resources.append((jvm, server))
        plan = {"sessionWindowBytes": 1048576, "streamWindowBytes": 262144, "maxFileStreams": 2}
        for runtime, channel, is_client in ((rust, client, True), (jvm, server, False)):
            runtime.command("POST", "/devices/transport?handle=" + channel,
                            {"sendPlan": plan, "receivePlan": plan, "isClient": is_client})
        with tempfile.TemporaryDirectory(prefix="archive-parity-", dir=parent) as temp:
            root = Path(temp)
            payload = bytes(n % 251 for n in range(257 * 1024 + 17))
            source_file = root / "source.bin"
            source_file.write_bytes(payload)
            empty_file = root / "empty.bin"
            empty_file.touch()
            entries = [{"sourcePath": "unused-directory", "relativePath": "目录", "directory": True},
                       {"sourcePath": str(source_file), "relativePath": "目录/文件 .bin", "size": len(payload)},
                       {"sourcePath": str(empty_file), "relativePath": "空文件"}]
            for label, source, destination, outgoing, incoming in (
                    ("Rust -> JVM", rust, jvm, client, server),
                    ("JVM -> Rust", jvm, rust, server, client)):
                for codec in (0, 1):
                    target = root / (label.replace(" ", "") + "-" + str(codec))
                    stream = control(source, outgoing, "allocate", payload=[10,12]+list(b"ArchiveWrite"))["streamId"]
                    sender = source.command("POST", "/devices/transport?handle=" + outgoing + "&operation=transfer",
                                            {"kind": "SendArchive", "streamId": stream,
                                             "archiveRead": {"entries": entries, "options": {"codec": codec}}})["id"]
                    resources.append((source, sender))
                    while True:
                        header, body = destination.event()
                        assert header["eventType"] == "device-frames"
                        if body[0] == 2:
                            assert int.from_bytes(body[1:5], "little") == stream
                            break
                    target.mkdir()
                    receiver = destination.command("POST", "/devices/transport?handle=" + incoming + "&operation=transfer",
                        {"kind": "ReceiveArchive", "streamId": stream,
                         "archiveWrite": {"destinationRootPath": str(target), "expectedEntries": 3,
                                          "expectedFileBytes": len(payload)}})["id"]
                    resources.append((destination, receiver))
                    control(source, outgoing, "start", streamId=stream)
                    try:
                        sent = complete(source, sender)
                    except BaseException:
                        print("Native destination status:", destination.command("GET", "/devices/transfers?handle=" + receiver), flush=True)
                        raise
                    assert sent["committedFileBytes"] == len(payload)
                    control(source, outgoing, "trailer", streamId=stream)
                    result = complete(destination, receiver)
                    assert result["completedRelativePaths"] == ["目录", "目录/文件 .bin", "空文件"]
                    assert result["committedFileBytes"] == len(payload)
                    assert (target / "目录/文件 .bin").read_bytes() == payload
                    assert (target / "空文件").read_bytes() == b""
                    for runtime, handle in ((source, sender), (destination, receiver)):
                        runtime.command("DELETE", "/resources?handle=" + handle)
                        resources.remove((runtime, handle))
                    # Terminal frames belong to the completed stream, not the next OPEN.
                    for runtime in (source, destination):
                        runtime.events.clear()
                    print(label + ": FSAR v2 codec=" + str(codec) + ", Unicode/directory/empty bytes matched", flush=True)
    finally:
        for runtime, handle in reversed(resources):
            runtime.command("DELETE", "/resources?handle=" + handle)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for kind in ("jvm", "rust"):
        parser.add_argument("--" + kind + "-base", required=True)
        parser.add_argument("--" + kind + "-secret-file", type=Path, required=True)
    parser.add_argument("--temporary-parent", type=Path, required=True)
    args = parser.parse_args()
    jvm = Runtime(args.jvm_base, args.jvm_secret_file.read_text().strip())
    try:
        rust = Runtime(args.rust_base, args.rust_secret_file.read_text().strip())
        try:
            run(jvm, rust, args.temporary_parent)
        finally:
            rust.close()
    finally:
        jvm.close()
