"""Shared SFTP v3 checks using the isolated Rust SSH/SFTP peer."""
import json
import os
import subprocess
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
def sftp(base, secret, runtime_type):
    peer_binary = ROOT / "target/debug/examples" / ("sftp_peer.exe" if os.name == "nt" else "sftp_peer")
    with tempfile.TemporaryDirectory(prefix="sftp-conformance-", dir=ROOT / ".cache") as temp:
        state = Path(temp)
        with (state / "peer.out").open("wb") as output, (state / "peer.err").open("wb") as error:
            peer = subprocess.Popen([str(peer_binary), str(state / "credentials")], stdout=output, stderr=error,
                                    stdin=subprocess.DEVNULL)
            try:
                for _ in range(100):
                    data = (state / "peer.out").read_text()
                    if data.strip():
                        ready = json.loads(data.splitlines()[0])
                        break
                    assert peer.poll() is None, "SFTP fixture exited"
                    time.sleep(.05)
                else:
                    raise TimeoutError("SFTP fixture startup")
                runtime = runtime_type(base, secret)
                try:
                    private = Path(ready["privateKeyPath"]).read_text()
                    known = "\t " + ready["knownHosts"].replace(" ", "\t ", 1) + "\n"
                    config = {"protocol": "SFTP", "host": f"127.0.0.1:{ready['port']}", "username": "alice",
                              "password": "", "extras": {"sftp": {"knownHosts": known, "privateKey": private}}}
                    connection = runtime.command("POST", "/networks", {"callbackId": "key", "config": config})["id"]
                    cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/"})["id"]
                    page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                    assert page["finished"] is True
                    entries = page["entries"]
                    assert any(e["name"] == "中文 &.txt" and e["size"] == 7 and e["updatedDate"] == 1700000000000 for e in entries)
                    assert any(e["name"] == "link" and e["isSymbolicLink"] and e["isSymbolicLinkKnown"] for e in entries)
                    assert any(e["name"] == ".hidden" and e["isHidden"] for e in entries)
                    assert not any(e["name"] == ".." for e in entries)
                    cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/paged"})["id"]
                    for count, end in [(128, False), (128, False), (44, True)]:
                        page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                        assert len(page["entries"]) == count and page["finished"] == end
                    for op, path, to, directory in [
                        ("mkdir", "/empty", "", True), ("create", "/new file ", "", False),
                        ("copy", "/new file ", "/copied", False), ("rename", "/copied", "/renamed", False),
                        ("move", "/renamed", "/moved", False), ("delete", "/moved", "", False),
                        ("delete-empty-directory", "/empty", "", True),
                    ]:
                        assert runtime.command("POST", "/networks/" + op, {
                            "handle": connection, "path": path, "newPath": to, "isDirectory": directory}) is True
                    assert runtime.command("POST", "/networks/move", {
                        "handle": connection, "path": "/data.bin", "newPath": "/existing"}, status=409)["code"] == "resource_unavailable"
                    for path in ["/link", "/link/child", "/special"]:
                        assert runtime.command("POST", "/networks/directories", {
                            "handle": connection, "path": path}, status=403)["code"] == "permission_denied"
                    transfer = runtime.command("POST", "/networks/download", {"handle": connection, "path": "data.bin", "size": -1})["id"]
                    runtime.command("DELETE", "/resources?handle=" + connection)
                    data = bytearray()
                    while True:
                        req = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                            headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
                        with urllib.request.urlopen(req, timeout=10) as response:
                            part = response.read()
                            assert len(part) <= 65536
                            data.extend(part)
                            if response.headers["X-FolderSpan-End"] == "true":
                                break
                            assert int(response.headers["X-FolderSpan-Size"]) == 0
                    assert data == bytes(range(256)) * 8192 + b"tail"
                    runtime.command("DELETE", "/resources?handle=" + transfer)
                    connection = runtime.command("POST", "/networks", {"callbackId": "key", "config": config})["id"]
                    transfer = runtime.command("POST", "/networks/upload", {"handle": connection, "path": "/uploaded", "size": -1})["id"]
                    runtime.command("DELETE", "/resources?handle=" + connection)
                    for offset in range(0, len(data), 65536):
                        assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                            body=data[offset:offset+65536]) == (200, True)
                    assert runtime.command("POST", "/networks/uploads?handle=" + transfer) is True
                    runtime.command("DELETE", "/resources?handle=" + transfer)
                    config["password"] = "secret"
                    config["extras"]["sftp"]["privateKey"] = ""
                    connection = runtime.command("POST", "/networks", {"callbackId": "key", "config": config})["id"]
                    transfer = runtime.command("POST", "/networks/upload", {"handle": connection, "path": "/uncertain", "size": 3})["id"]
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=b"abc") == (200, True)
                    assert runtime.command("POST", "/networks/uploads?handle=" + transfer, status=500)["code"] == "platform_error"
                    runtime.command("DELETE", "/resources?handle=" + transfer)
                    runtime.command("DELETE", "/resources?handle=" + connection)
                    config["extras"]["sftp"]["knownHosts"] = ""
                    for trust in [True, False]:
                        connection = runtime.command("POST", "/networks", {"callbackId": "key", "config": config})["id"]
                        identifier = runtime.begin("POST", "/networks/directories", {"handle": connection, "path": "/"})
                        header, payload = runtime.event()
                        assert header["eventType"] == "sftp-host-key" and header["handle"] == "key" and header["requiresReply"]
                        observed = json.loads(payload)
                        assert observed == {"host": "127.0.0.1", "port": ready["port"], "fingerprint": ready["fingerprint"]}
                        runtime.send({"type": "reply", "id": header["id"]}, json.dumps(trust).encode())
                        response, payload = runtime.receive()
                        assert response["type"] == "response" and response["id"] == identifier
                        assert response["status"] == (200 if trust else 500), (response, payload)
                        runtime.command("DELETE", "/resources?handle=" + connection)
                finally:
                    runtime.close()
            finally:
                peer.terminate()
                try:
                    peer.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    peer.kill()
                    peer.wait()
