"""Exercise Nextcloud encrypted history reads through the pinned JVM and Rust management APIs."""
import argparse
import base64
import copy
import io
import json
from pathlib import Path
import socket
import tarfile
import tempfile
from types import SimpleNamespace
from urllib.parse import parse_qs

from benchmark_hosts import BASE, ROOT, host
from nextcloud_peer import peer
from platform_conformance import Runtime

VAULT = "/nc/remote.php/dav/files/alice-uid/empty/.folderspan-vault"


def batch_response(handler, parsed, _body, state, _base, tree, _counts):
    query = parse_qs(parsed.query)
    if handler.command != "GET" or "files" not in query:
        return False
    assert parsed.path.rstrip("/") == VAULT
    expected_auth = base64.b64encode(b"alice@example.test:private-app-password").decode()
    assert handler.headers.get("Authorization") == "Basic " + expected_auth
    assert handler.headers.get("Accept") == "application/x-tar"
    assert handler.headers.get("Accept-Encoding") == "identity"
    names = json.loads(query["files"][0])
    assert 1 <= len(names) <= 32 and len(set(names)) == len(names)
    assert all("/" not in name and name.endswith((".location", ".root", ".commit")) for name in names)
    state["batches"].append(names)
    mode = state["batchMode"]
    if mode == "unsupported":
        handler.send(501, b"")
        return True
    if mode == "non-tar":
        handler.send(200, b"not an archive", {"Content-Type": "text/html"})
        return True
    if mode == "denied":
        handler.send(403, b"")
        return True
    if mode == "missing":
        names = names[:-1]
    if mode == "duplicate":
        names = names[:-1] + names[:1]
    chunks = []
    for index, name in enumerate(names):
        data = tree["/empty/.folderspan-vault/" + name]["data"]
        if mode == "tampered" and name.endswith(".commit") and index == len(names) - 1:
            data = data[:-1] + bytes([data[-1] ^ 1])
        member = tarfile.TarInfo("../" + name if mode == "unexpected" and index == 0 else name)
        member.size = len(data)
        if mode == "link" and index == 0:
            member.type = tarfile.SYMTYPE
            member.linkname = name
        header = member.tobuf(format=tarfile.USTAR_FORMAT)
        if index % 2 == 1:
            header = bytearray(header)
            header[345] = ord("/")
            header[148:156] = b" " * 8
            header[148:156] = f"{sum(header):06o}\x00 ".encode()
        chunks += [header, data, b"\x00" * (-len(data) % 512)]
    archive = b"".join(chunks) + b"\x00" * 1024
    if mode == "truncated":
        archive = archive[:-1]
    if mode == "checksum":
        archive = archive[:100] + bytes([archive[100] ^ 1]) + archive[101:]
    if mode == "oversized":
        archive += b"\x00"
    handler.send(200, archive, {"Content-Type": "application/x-tar"})
    return True


def check(runtime, label):
    with peer(extra=batch_response) as (server, state, _, tree, counts):
        state.update(batchMode="valid", batches=[])
        start = runtime.command("POST", "/storage/start", {"protocol": "Nextcloud", "server": server + "/nc"})
        options = {"handle": start["handle"]}
        assert runtime.command("POST", "/storage/poll", options)["status"] == "pending"
        account_id = runtime.command("POST", "/storage/poll", options)["account"]["id"]
        opened = runtime.command("POST", "/storage/content/open", {})["id"]
        config = {"protocol": "Nextcloud", "host": server + "/nc", "username": "", "password": "",
                  "pathSeparator": "/", "extras": {"cloud": {"accountId": account_id, "rootId": "/empty",
                                                              "connectionId": "nextcloud-batch-contract"}}}

        def content(op, status=200, **params):
            return runtime.command("POST", "/storage/content/" + op,
                                   {"handle": opened, "config": config, **params}, status=status)

        def listing():
            return content("list", target={"path": "/"})

        try:
            config["extras"]["contentEncryption"] = content("setup-password", password="synthetic fixture passphrase")
            for index in range(31):
                assert content("mkdir", target={"path": f"/批量-{index:02}"}) is True
            original = copy.deepcopy(tree)
            assert sum(name.endswith(".commit") for name in tree) == 31
            state["batches"].clear()
            reads_before = counts["reads"]
            normal = listing()
            assert sum(entry["name"].startswith("批量-") for entry in normal) == 31
            assert [len(batch) for batch in state["batches"]] == [32, 1], state["batches"]
            assert counts["reads"] == reads_before, "Batch unexpectedly read individual metadata"

            for mode in ("unsupported", "non-tar"):
                state.update(batchMode=mode, batches=[])
                reads_before = counts["reads"]
                assert listing() == normal
                assert state["batches"] and counts["reads"] - reads_before == 33

            for mode in ("denied", "missing", "duplicate", "unexpected", "link",
                         "truncated", "checksum", "oversized", "tampered"):
                state.update(batchMode=mode, batches=[])
                reads_before = counts["reads"]
                identifier = runtime.begin("POST", "/storage/content/list",
                                           {"handle": opened, "config": config, "target": {"path": "/"}})
                header, _ = runtime.receive()
                assert header["id"] == identifier and header["type"] == "response" and header["status"] >= 400, (mode, header)
                assert state["batches"] and counts["reads"] == reads_before, mode
            state["batchMode"] = "valid"
            assert listing() == normal and tree == original
            assert not state["failures"], state["failures"]
            print(f"{label}: 33 authenticated metadata members in 2 requests, fallback, denial and malformed/tampered TAR passed",
                  flush=True)
        finally:
            runtime.command("DELETE", "/resources?handle=" + opened)
            runtime.command("POST", "/storage/remove", {"id": account_id})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jvm-distribution", type=Path, required=True)
    parser.add_argument("--rust-binary", type=Path, required=True)
    args = parser.parse_args()
    options = SimpleNamespace(binary=args.rust_binary.resolve(), web_root=ROOT / "web-ui",
                              jvm_distribution=args.jvm_distribution.resolve())
    with socket.socket() as probe:
        assert probe.connect_ex(("127.0.0.1", 12043)) != 0, "Port 12043 is already in use"
    with tempfile.TemporaryDirectory(prefix="nextcloud-batch-contract-", dir=ROOT / ".cache") as temp:
        for label in ("jvm", "rust"):
            with host(label, Path(temp) / label, options) as (_, secret, _):
                runtime = Runtime(BASE, secret)
                try:
                    check(runtime, label)
                finally:
                    runtime.close()


if __name__ == "__main__":
    main()
