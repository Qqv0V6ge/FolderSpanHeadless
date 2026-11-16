"""Pinned JVM/Rust checks against real NFSv3 and NFSv4.0, including unstable/uncertain writes."""
import time
import urllib.request
from nfs_peer import peer, DATA, fault_proxy

def nfs(base, secret, runtime_type, *, require_cancel_close=False):
    with peer() as info:
        print("NFS fixture:", info["version"], info["image"], flush=True)
        runtime = runtime_type(base, secret)
        try:
            for version in [3, 4]:
                print("NFS version", version, flush=True)
                def connect(port=None):
                    return runtime.command("POST", "/networks", {"callbackId": "nfs", "config": {
                        "protocol": "NFS", "host": f"nfs://127.0.0.1:{port or info['port']}",
                        "username": "", "password": "", "extras": {"nfs": {
                            "version": version, "exportPath": "/fixture", "mountPort": info["mountPort"]}}}})["id"]
                handle = connect()
                def entries(path):
                    cursor = runtime.command("POST", "/networks/directories", {"handle": handle, "path": path})["id"]
                    result = []
                    while True:
                        page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                        assert len(page["entries"]) <= 128
                        result.extend(page["entries"])
                        if page["finished"]:
                            return result
                def mutate(op, path, to="", directory=False, status=200):
                    return runtime.command("POST", "/networks/" + op, {"handle": handle, "path": path,
                        "newPath": to, "isDirectory": directory}, status=status)
                def download(connection, path, size):
                    transfer = runtime.command("POST", "/networks/download", {"handle": connection, "path": path, "size": size})["id"]
                    result = bytearray()
                    try:
                        while True:
                            request = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                                headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
                            with urllib.request.urlopen(request, timeout=10) as response:
                                data = response.read()
                                assert len(data) <= 65536
                                result.extend(data)
                                if response.headers["X-FolderSpan-End"] == "true":
                                    break
                                assert int(response.headers["X-FolderSpan-Size"]) == size
                        return result
                    finally:
                        runtime.command("DELETE", "/resources?handle=" + transfer)
                def upload(connection, path, data, status=200):
                    transfer = runtime.command("POST", "/networks/upload", {"handle": connection, "path": path, "size": len(data)})["id"]
                    try:
                        for offset in range(0, len(data), 65536):
                            assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                                body=data[offset:offset + 65536]) == (200, True)
                        runtime.command("POST", "/networks/uploads?handle=" + transfer, status=status)
                    finally:
                        runtime.command("DELETE", "/resources?handle=" + transfer)
                caps = runtime.command("POST", "/networks/capabilities", {"handle": handle, "path": "/"})
                assert caps["sync"] is False and caps.get("write", True), caps
                listing = entries("/")
                file = next(e for e in listing if e["name"] == "中文 &.txt")
                assert file["size"] == len(DATA) and file["updatedDate"] == 1577836800000 and file.get("createdDate", 0) == 0, file
                assert any(e["name"] == "link" and e["isSymbolicLink"] for e in listing)
                assert len(entries("/paged")) == 300
                runtime.command("POST", "/networks/directories", {"handle": handle, "path": "/link"}, status=409)
                for op in ["copy", "delete-empty-directory"]:
                    mutate(op, "/empty", "/copied", status=500)
                path = f"/version{version}"
                assert mutate("mkdir", path, directory=True) is True
                assert mutate("create", path + "/中文 file ") is True
                assert mutate("rename", path + "/中文 file ", path + "/renamed ") is True
                assert mutate("move", path + "/renamed ", path + "/moved") is True
                mutate("move", path + "/moved", "/中文 &.txt", status=409)
                mutate("delete", path, directory=True, status=500)
                assert download(handle, "/中文 &.txt", len(DATA)) == DATA
                assert download(handle, path + "/moved", 0) == b""
                upload(handle, path + "/uploaded", DATA)
                assert download(handle, path + "/uploaded", len(DATA)) == DATA
                wrong = runtime.command("POST", "/networks/download", {"handle": handle, "path": "/中文 &.txt", "size": 9})["id"]
                assert runtime.http("GET", "/api/web-ui/platform/networks/downloads?handle=" + wrong)[0] == 409
                runtime.command("DELETE", "/resources?handle=" + wrong)
                unknown = runtime.command("POST", "/networks/upload", {"handle": handle, "path": path + "/unknown", "size": -1})["id"]
                runtime.command("POST", "/networks/uploads?handle=" + unknown, status=400)
                runtime.command("DELETE", "/resources?handle=" + unknown)
                for mode in ["drop_ack", "unstable", "commit_mismatch", "write_verifier_change"]:
                    payload = b"abc" if mode != "write_verifier_change" else b"[" * 65537
                    result = 500 if mode == "drop_ack" else 409 if mode in ["commit_mismatch", "write_verifier_change"] else 200
                    with fault_proxy(info["port"], mode) as (port, counts):
                        connection = connect(port)
                        target = path + "/" + mode
                        upload(connection, target, payload, status=result)
                        runtime.command("DELETE", "/resources?handle=" + connection)
                        assert download(handle, target, len(payload)) == payload
                        assert counts["writes"] == (2 if mode == "write_verifier_change" else 1), counts
                        assert counts["acks"] == counts["writes"] and not counts["failures"], counts
                        assert counts["commits"] == (1 if mode in ["unstable", "commit_mismatch"] else 0), counts
                if version == 4:
                    with fault_proxy(info["port"], "observe") as (port, counts):
                        connection = connect(port)
                        def wait_for(key, count, seconds):
                            deadline = time.monotonic() + seconds
                            while counts[key] < count and time.monotonic() < deadline:
                                time.sleep(.05)
                            assert counts[key] >= count and not counts["failures"], counts
                        transfer = runtime.command("POST", "/networks/upload", {
                            "handle": connection, "path": path + "/renewed", "size": 3})["id"]
                        try:
                            assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=b"a") == (200, True)
                            wait_for("writes", 1, 3)
                            wait_for("renews", 1, 20)
                            assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=b"bc") == (200, True)
                            runtime.command("POST", "/networks/uploads?handle=" + transfer)
                            wait_for("closes", 1, 3)
                        finally:
                            runtime.command("DELETE", "/resources?handle=" + transfer)
                        transfer = runtime.command("POST", "/networks/upload", {
                            "handle": connection, "path": path + "/cancelled", "size": 3})["id"]
                        assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=b"a") == (200, True)
                        wait_for("writes", 3, 3)
                        runtime.command("DELETE", "/resources?handle=" + transfer)
                        if require_cancel_close:
                            wait_for("closes", 2, 6)
                        assert download(handle, path + "/renewed", 3) == b"abc"
                        assert download(handle, path + "/cancelled", 1) == b"a"
                        runtime.command("DELETE", "/resources?handle=" + connection)
                runtime.command("DELETE", "/resources?handle=" + handle)
        finally:
            runtime.close()
