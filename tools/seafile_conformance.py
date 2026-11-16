"""Shared pinned-JVM/Rust Seafile basic file and credential-free transfer probes."""
import time
import urllib.request
import urllib.error
from seafile_peer import peer, DATA
from storage_peer import LIB_A

def seafile(base, secret, runtime_type, *, require_browser_eof=False):
    with peer() as (server, state, _, tree, counts):
        runtime = runtime_type(base, secret)
        accounts = []
        handles = set()
        try:
            def call(op, value, status=200):
                return runtime.command("POST", "/networks/" + op, value, status=status)
            def connect(repo=False, read_only=False):
                token = ("private-repo-ro" if read_only else "private-repo-rw") if repo else "private-seafile"
                account = runtime.command("POST", "/storage/seafile", {"server": server + ("/repo" if repo else "/sf"),
                    "token": token, "repoToken": repo})
                accounts.append(account["id"])
                result = runtime.command("POST", "/networks", {"callbackId": "😀" * 64, "config": {
                    "protocol": "Seafile", "host": account["server"], "username": "", "password": "",
                    "extras": {"cloud": {"accountId": account["id"], "libraryId": LIB_A,
                                        "rootId": "/selected", "readOnly": read_only, "seafileRepoToken": repo}}}})["id"]
                handles.add(result)
                return result
            def entries(handle, path):
                cursor = call("directories", {"handle": handle, "path": path})["id"]
                result = []
                while True:
                    page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                    assert len(page["entries"]) <= 128
                    result.extend(page["entries"])
                    if page["finished"]:
                        return result
            def mutate(handle, op, path, to="", directory=False, status=200, reference=None):
                return call(op, {"handle": handle, "path": path, "newPath": to, "isDirectory": directory,
                                 "reference": reference}, status)
            def download(handle, path, size, status=200, release_parent=False):
                transfer = call("download", {"handle": handle, "path": path, "size": size})["id"]
                result = bytearray()
                if release_parent:
                    runtime.command("DELETE", "/resources?handle=" + handle)
                    handles.discard(handle)
                try:
                    if status != 200:
                        assert runtime.http("GET", "/api/web-ui/platform/networks/downloads?handle=" + transfer)[0] == status
                        return
                    while True:
                        request = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                            headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
                        try:
                            response = urllib.request.urlopen(request, timeout=10)
                        except urllib.error.HTTPError as error:
                            raise AssertionError((state["mode"], error.code, error.read().decode(), counts["failures"])) from error
                        with response:
                            data = response.read()
                            assert len(data) <= 65536
                            result.extend(data)
                            if response.headers["X-FolderSpan-End"] == "true":
                                return result
                finally:
                    runtime.command("DELETE", "/resources?handle=" + transfer)
            def upload(handle, path, data, status=200):
                transfer = call("upload", {"handle": handle, "path": path, "size": len(data)})["id"]
                try:
                    for offset in range(0, len(data), 65536):
                        assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                            body=data[offset:offset + 65536]) == (200, True)
                    runtime.command("POST", "/networks/uploads?handle=" + transfer, status=status)
                finally:
                    runtime.command("DELETE", "/resources?handle=" + transfer)
            runtime.command("POST", "/networks", {"callbackId": "😀" * 65, "config": {
                "protocol": "HttpDirectory", "host": server + "/sf", "username": "", "password": ""}}, status=400)
            for repo in [False, True]:
                handle = connect(repo)
                tag = "repo" if repo else "user"
                assert all(call("capabilities", {"handle": handle, "path": "/"}).get(k, True) for k in ["read", "write", "delete", "rename", "sync"])
                listing = entries(handle, "/")
                entry = next(e for e in listing if e["name"] == "中文 file ")
                assert entry["path"] == "/中文 file " and entry["size"] == len(DATA)
                assert entry.get("createdDate", 0) == 0 and entry["updatedDate"] == 1577836800000 and entry["isSymbolicLinkKnown"]
                assert len(entries(handle, "/paged")) == 300
                root = call("stat", {"handle": handle, "path": "/"})
                assert root["name"] == "/" and root["isDirectory"] and root["size"] == -1 and not root.get("isSymbolicLinkKnown", False)
                assert download(handle, "/中文 file ", len(DATA)) == DATA
                assert download(connect(repo), "/中文 file ", len(DATA), release_parent=True) == DATA
                for mode, status in [("redirect", 200), ("cycle", 409), ("leave-origin", 409), ("other-transfer-host", 400)]:
                    state["mode"] = mode
                    result = download(handle, "/中文 file ", len(DATA), status)
                    if status == 200:
                        assert result == DATA
                    assert not state["forbidden"]
                state["mode"] = "normal"
                download(handle, "/中文 file ", 9, 409)
                mutate(handle, "mkdir", "/" + tag, directory=True)
                mutate(handle, "create", "/" + tag + "/empty ")
                assert download(handle, "/" + tag + "/empty ", 0) == b""
                mutate(handle, "rename", "/" + tag + "/empty ", "/" + tag + "/renamed ")
                mutate(handle, "move", "/" + tag + "/renamed ", "/" + tag + "/moved ")
                mutate(handle, "move", "/" + tag + "/moved ", "/中文 file ", status=409)
                mutate(handle, "move", "/" + tag + "/moved ", "/cross", status=400)
                mutate(handle, "copy", "/中文 file ", "/" + tag + "/copy", status=500)
                mutate(handle, "delete-empty-directory", "/" + tag, directory=True, status=500)
                before = counts["mutations"]
                mutate(handle, "delete", "/中文 file ", reference={"id": 5}, status=400)
                assert counts["mutations"] == before
                upload(handle, "/" + tag + "/上传 \"quoted\" ", DATA)
                assert tree["/selected/" + tag + "/上传 \"quoted\" "] == DATA
                for mode, status in [("upload-failed", 500), ("wrong-metadata", 409)]:
                    state["mode"] = mode
                    before = counts["writes"]
                    upload(handle, "/" + tag + "/" + mode, b"abc", status)
                    assert counts["writes"] == before + 1 and tree["/selected/" + tag + "/" + mode] == b"abc"
                state["mode"] = "normal"
                unknown = call("upload", {"handle": handle, "path": "/unknown", "size": -1})["id"]
                runtime.command("POST", "/networks/uploads?handle=" + unknown, status=400)
                runtime.command("DELETE", "/resources?handle=" + unknown)
                cancelled = call("download", {"handle": handle, "path": "/中文 file ", "size": len(DATA)})["id"]
                runtime.command("DELETE", "/resources?handle=" + cancelled)
                for mode in ["bad-name", "duplicate"]:
                    state["mode"] = mode
                    call("directories", {"handle": handle, "path": "/"}, status=400)
                state["mode"] = "normal"
                mutate(handle, "delete", "/" + tag, directory=True)
                assert "/selected/" + tag not in tree
            readonly = connect(True, True)
            assert call("capabilities", {"handle": readonly, "path": "/"})["write"] is False
            call("create", {"handle": readonly, "path": "/denied"}, status=409)
            if require_browser_eof:
                handle = connect()
                state["mode"] = "early-success"
                upload_handle = call("upload", {"handle": handle, "path": "/early", "size": 0})["id"]
                deadline = time.monotonic() + 3
                while not counts["early"] and time.monotonic() < deadline:
                    time.sleep(.01)
                assert counts["early"] == 1
                time.sleep(.1)
                runtime.command("POST", "/networks/uploads?handle=" + upload_handle, status=409)
                runtime.command("DELETE", "/resources?handle=" + upload_handle)
                assert "/selected/early" not in tree
                state["mode"] = "normal"
            assert not state["failures"] and not counts["failures"], (state, counts)
        finally:
            for handle in handles:
                runtime.command("DELETE", "/resources?handle=" + handle)
            for account in accounts:
                runtime.command("POST", "/storage/remove", {"id": account})
            runtime.close()
