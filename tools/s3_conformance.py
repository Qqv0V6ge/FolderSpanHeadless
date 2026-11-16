"""The same S3 signature/streaming/mutation checks for the pinned JVM and Rust."""
import hashlib
import urllib.request
from s3_peer import ACCESS, SECRET, TOKEN, BUCKET, REGION, DATA, start

def s3(base, secret, runtime_type):
    server, thread = start()
    runtime = runtime_type(base, secret)
    try:
        config = {"protocol": "S3", "host": f"http://127.0.0.1:{server.server_port}/base%20path",
                  "username": ACCESS, "password": SECRET,
                  "extras": {"s3": {"bucket": BUCKET, "region": REGION, "forcePathStyle": True,
                                    "sessionToken": TOKEN}}}
        def connect():
            return runtime.command("POST", "/networks", {"callbackId": "s3", "config": config})["id"]
        missing = runtime.command("POST", "/networks", {"callbackId": "s3-defaults", "config": {
            "protocol": "S3", "host": "", "username": "", "password": ""}})["id"]
        caps = runtime.command("POST", "/networks/capabilities", {"handle": missing, "path": "/"})
        assert all(caps.get(k, True) for k in ["read", "write", "delete", "rename", "sync"])
        runtime.command("POST", "/networks/directories", {"handle": missing, "path": "/"}, status=400)
        runtime.command("DELETE", "/resources?handle=" + missing)
        handle = connect()
        def mutate(op, path, destination="", directory=False, status=200):
            return runtime.command("POST", "/networks/" + op, {"handle": handle, "path": path,
                                   "newPath": destination, "isDirectory": directory}, status=status)
        def entries(path):
            cursor = runtime.command("POST", "/networks/directories", {"handle": handle, "path": path})["id"]
            result = []
            while True:
                page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                assert len(page["entries"]) <= 128
                result.extend(page["entries"])
                if page["finished"]:
                    return result
        def state():
            return server.state()
        listing = entries("/")
        file = next(e for e in listing if e["name"] == "中文 &.txt")
        assert file["path"] == "/中文 &.txt" and file["size"] == len(DATA), file
        assert file["createdDate"] == 1577836800000 and file["updatedDate"] == 1577836800000, file
        directory = next(e for e in listing if e["name"] == "empty")
        assert directory["path"] == "/empty" and directory["size"] == -1 and directory["createdDate"] == -1
        assert len(entries("/paged")) == 300
        runtime.command("POST", "/networks/directories", {"handle": handle, "path": "/repeat"}, status=409)
        runtime.command("POST", "/networks/directories", {"handle": handle, "path": "/malformed"}, status=400)
        assert mutate("mkdir", "/new/deep", directory=True) is True
        assert mutate("create", "/new/deep/中文 % &.txt") is True
        assert mutate("copy", "/new/deep/中文 % &.txt", "/copied #.txt") is True
        assert mutate("rename", "/copied #.txt", "/renamed") is True
        assert mutate("move", "/renamed", "/moved") is True
        assert mutate("delete", "/moved") is True
        assert mutate("delete-empty-directory", "/empty", directory=True) is True
        assert mutate("rename", "/tree", "/renamed-tree", directory=True) is True
        mutate("move", "/source", "/conflict", status=409)
        mutate("move", "/child", "/child/nested", directory=True, status=400)
        mutate("delete-empty-directory", "/child", directory=True, status=409)
        mutate("copy", "/source", "/copy-error", status=500)
        mutate("rename", "/renamed-tree", "/broken-tree", directory=True, status=500)
        before = state()
        assert all(k in before["objects"] for k in ["renamed-tree/a", "renamed-tree/b", "broken-tree/a"])
        hits = before["hits"]
        copied = max(i for i, h in enumerate(hits) if h["copy"].startswith(BUCKET + "/tree"))
        deleted = min(i for i, h in enumerate(hits) if h["method"] == "DELETE" and h["key"].startswith("tree/"))
        assert copied < deleted

        transfer = runtime.command("POST", "/networks/download", {"handle": handle, "path": "/中文 &.txt", "size": 9})["id"]
        runtime.command("DELETE", "/resources?handle=" + handle)
        received = bytearray()
        while True:
            request = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
            with urllib.request.urlopen(request, timeout=10) as response:
                part = response.read()
                assert len(part) <= 65536
                received.extend(part)
                if response.headers["X-FolderSpan-End"] == "true":
                    break
                assert int(response.headers["X-FolderSpan-Size"]) == len(DATA)
        assert received == DATA
        runtime.command("DELETE", "/resources?handle=" + transfer)
        handle = connect()
        for name, size, status in [("uploaded", len(DATA), 200), ("multipart", 16 * 1024 * 1024 + 17, 200),
                                   ("uncertain", 3, 500)]:
            transfer = runtime.command("POST", "/networks/upload", {"handle": handle, "path": "/" + name, "size": size})["id"]
            # A transfer remains usable after the parent connection is released.
            runtime.command("DELETE", "/resources?handle=" + handle)
            for offset in range(0, size, 65536):
                count = min(65536, size - offset)
                assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                    body=b"[" * count) == (200, True)
            runtime.command("POST", "/networks/uploads?handle=" + transfer, status=status)
            runtime.command("DELETE", "/resources?handle=" + transfer)
            handle = connect()
            record = state()["objects"][name]
            assert record["size"] == size and record["sha256"] == hashlib.sha256(b"[" * size).hexdigest()
        final = state()
        parts = [h for h in final["hits"] if h["key"] == "multipart" and h["method"] == "PUT"]
        assert [h["size"] for h in parts] == [8 * 1024 * 1024, 8 * 1024 * 1024, 17], parts
        assert not final["uploads"] and not final["failures"], final["failures"]
        assert len([h for h in final["hits"] if h["key"] == "uncertain" and h["method"] == "PUT"]) == 1
        runtime.command("DELETE", "/resources?handle=" + handle)
    finally:
        runtime.close()
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)
