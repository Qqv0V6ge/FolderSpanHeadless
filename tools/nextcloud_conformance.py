"""Pinned JVM/Rust Nextcloud ordinary operations and stable-reference guards."""
import json
import urllib.request
from nextcloud_peer import peer, DATA

def nextcloud(base, secret, runtime_type, *, strict_reference_paths=False):
    with peer() as (server, state, _, tree, counts):
        runtime = runtime_type(base, secret)
        account_id = None
        handles = set()
        try:
            def command(op, value=None, status=200):
                return runtime.command("POST", "/networks/" + op, value or {}, status=status)
            start = runtime.command("POST", "/storage/start", {"protocol": "Nextcloud", "server": server + "/nc"})
            assert runtime.command("POST", "/storage/poll", {"handle": start["handle"]})["status"] == "pending"
            authorized = runtime.command("POST", "/storage/poll", {"handle": start["handle"]})
            account_id = authorized["account"]["id"]
            def connect(read_only=False, host=None, account=None, separator="/"):
                result = runtime.command("POST", "/networks", {"callbackId": "nextcloud", "config": {
                    "protocol": "Nextcloud", "host": host or server + "/nc", "username": "", "password": "", "pathSeparator": separator,
                    "extras": {"cloud": {"accountId": account or account_id, "rootId": "/selected", "readOnly": read_only}}}})["id"]
                handles.add(result)
                return result
            handle = connect()
            def listing(path, reference=None, connection=handle):
                cursor = command("directories", {"handle": connection, "path": path, "reference": reference})["id"]
                result = []
                while True:
                    page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                    assert len(page["entries"]) <= 128
                    result.extend(page["entries"])
                    if page["finished"]:
                        return result
            def mutate(op, path, to="", reference=None, target=None, directory=False, status=200):
                return command(op, {"handle": handle, "path": path, "newPath": to, "reference": reference,
                                    "newReference": target, "isDirectory": directory}, status=status)
            def download(path, size, reference=None, connection=handle, release_parent=False):
                transfer = command("download", {"handle": connection, "path": path, "size": size, "reference": reference})["id"]
                result = bytearray()
                if release_parent:
                    runtime.command("DELETE", "/resources?handle=" + connection)
                    handles.discard(connection)
                try:
                    while True:
                        request = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                            headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
                        with urllib.request.urlopen(request, timeout=10) as response:
                            data = response.read()
                            assert len(data) <= 65536
                            result.extend(data)
                            if response.headers["X-FolderSpan-End"] == "true":
                                return result
                finally:
                    runtime.command("DELETE", "/resources?handle=" + transfer)
            def upload(path, data, status=200):
                transfer = command("upload", {"handle": handle, "path": path, "size": len(data)})["id"]
                try:
                    for offset in range(0, len(data), 65536):
                        assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=data[offset:offset + 65536]) == (200, True)
                    runtime.command("POST", "/networks/uploads?handle=" + transfer, status=status)
                finally:
                    runtime.command("DELETE", "/resources?handle=" + transfer)
            caps = command("capabilities", {"handle": handle, "path": "/"})
            assert all(caps.get(key, True) for key in ["read", "write", "delete", "rename", "sync"]), caps
            entries = listing("/")
            entry = next(e for e in entries if e["name"] == "中文 &.txt")
            assert entry["size"] == len(DATA) and entry["updatedDate"] == 1577836800000
            assert entry.get("createdDate", 0) == 0 and not entry.get("isSymbolicLinkKnown", False)
            assert entry["reference"]["id"] == tree["/selected/中文 &.txt"]["id"], entry
            info = command("stat", {"handle": handle, "path": "/中文 &.txt", "reference": entry["reference"]})
            assert info["reference"]["id"] == entry["reference"]["id"] and info["updatedDate"] == entry["updatedDate"]
            paged = next(e for e in entries if e["name"] == "paged")
            assert len(listing("/paged", paged["reference"])) == 300
            assert download("/中文 &.txt", len(DATA), entry["reference"]) == DATA
            owned = connect()
            assert download("/中文 &.txt", len(DATA), entry["reference"], owned, release_parent=True) == DATA
            cancelled = command("download", {"handle": handle, "path": "/中文 &.txt", "size": len(DATA)})["id"]
            runtime.command("DELETE", "/resources?handle=" + cancelled)
            raw = command("stat", {"handle": handle, "path": "/space "})
            assert raw["reference"]["id"] == tree["/selected/space "]["id"]
            spaces = [e for e in entries if e["name"] == "space"]
            assert len(spaces) == 2 and all(e["path"] == "/space" for e in spaces)
            if strict_reference_paths:
                transfer = command("download", {"handle": handle, "path": "/space ", "size": 7,
                                                "reference": raw["reference"]})["id"]
                before_reads = counts["reads"]
                assert runtime.http("GET", "/api/web-ui/platform/networks/downloads?handle=" + transfer)[0] == 400
                runtime.command("DELETE", "/resources?handle=" + transfer)
                assert counts["reads"] == before_reads
                writes = counts["writes"]
                transfer = command("upload", {"handle": handle, "path": "/space ", "size": 0,
                                              "reference": raw["reference"]})["id"]
                runtime.command("POST", "/networks/uploads?handle=" + transfer, status=400)
                runtime.command("DELETE", "/resources?handle=" + transfer)
                assert counts["writes"] == writes and tree["/selected/space"]["data"] == b"alias"
            before = counts["reads"]
            changed = {"id": str(int(entry["reference"]["id"]) + 1)}
            command("stat", {"handle": handle, "path": "/中文 &.txt", "reference": changed}, status=400)
            mutate("delete", "/中文 &.txt", reference=changed, status=400)
            assert counts["reads"] == before and "/selected/中文 &.txt" in tree
            listing("/", {"id": tree["/selected"]["id"]})
            command("directories", {"handle": handle, "path": "/paged",
                "reference": {"ancestorId": tree["/selected"]["id"], "ancestorPath": "/unrelated"}}, status=400)
            command("directories", {"handle": handle, "path": "/paged",
                "reference": {"parentId": "99999999"}}, status=400)
            mutate("mkdir", "/created", directory=True)
            mutate("create", "/created/file")
            mutate("rename", "/created/file", "/created/renamed")
            mutate("copy", "/中文 &.txt", "/created/copied", reference=entry["reference"])
            assert download("/created/copied", len(DATA)) == DATA
            mutate("move", "/created/copied", "/created/moved")
            mutate("move", "/created/moved", "/中文 &.txt", status=409)
            mutate("delete-empty-directory", "/created", directory=True, status=500)
            upload("/uploaded", DATA)
            assert tree["/selected/uploaded"]["data"] == DATA
            assert download("/uploaded", len(DATA)) == DATA
            state["mode"] = "write-failed"
            before = counts["writes"]
            upload("/uncertain", b"abc", status=500)
            assert counts["writes"] == before + 1 and tree["/selected/uncertain"]["data"] == b"abc"
            state["mode"] = "normal"
            separated = connect(separator="|")
            separate_entries = listing("/", connection=separated)
            separate_file = next(e for e in separate_entries if e["name"] == "中文 &.txt")
            assert separate_file["path"] == "|中文 &.txt"
            assert download("|中文 &.txt", len(DATA), connection=separated) == DATA
            readonly = connect(True)
            caps = command("capabilities", {"handle": readonly, "path": "/"})
            assert caps.get("read", True) and caps["write"] is False and caps["delete"] is False
            command("create", {"handle": readonly, "path": "/no-write"}, status=409)
            wrong_host = connect(host=server + "/sf")
            command("directories", {"handle": wrong_host, "path": "/"}, status=409)
            wrong_account = connect(account="missing_account_123456")
            caps = command("capabilities", {"handle": wrong_account, "path": "/"})
            assert all(caps[key] is False for key in ["read", "write", "delete", "rename"])
            for protocol in ["GoogleDrive", "Dropbox"]:
                official = runtime.command("POST", "/networks", {"callbackId": "official", "config": {
                    "protocol": protocol, "host": "", "username": "", "password": ""}})["id"]
                handles.add(official)
                caps = command("capabilities", {"handle": official, "path": "/"})
                assert all(caps[key] is False for key in ["read", "write", "delete", "rename"]), caps
                assert caps.get("sync", True)
                command("directories", {"handle": official, "path": "/"}, status=409)
                command("upload", {"handle": official, "path": "/test", "size": 0}, status=409)
            for mode in ["bad-id", "dtd"]:
                state["mode"] = mode
                command("directories", {"handle": handle, "path": "/"}, status=400)
            state["mode"] = "normal"
            runtime.command("POST", "/storage/remove", {"id": account_id})
            account_id = None
            caps = command("capabilities", {"handle": handle, "path": "/"})
            assert all(caps[key] is False for key in ["read", "write", "delete", "rename"])
            command("directories", {"handle": handle, "path": "/"}, status=409)
            assert not state["failures"] and "private-" not in json.dumps(entries)
            for owned in list(handles):
                runtime.command("DELETE", "/resources?handle=" + owned)
                handles.remove(owned)
        finally:
            for owned in handles:
                runtime.command("DELETE", "/resources?handle=" + owned)
            if account_id is not None:
                runtime.command("POST", "/storage/remove", {"id": account_id})
            runtime.close()
