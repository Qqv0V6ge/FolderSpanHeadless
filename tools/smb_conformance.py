"""Real Samba checks shared by the pinned JVM and native host. Requires the fixture image."""
import urllib.request
from pathlib import Path
from smb_peer import peer, uncertain_proxy, DATA, PASSWORD, DOMAIN, USERNAME, SHARE

def smb(base, secret, runtime_type, uncertain_write=True):
    with peer() as info:
        print("SMB fixture:", info["version"], info["image"], info["protocol"], "encrypted" if info["encrypted"] else "signed", flush=True)
        root = Path(info["root"])
        runtime = runtime_type(base, secret)
        try:
            def connect(password=PASSWORD, separator="/", port=None):
                return runtime.command("POST", "/networks", {"callbackId": "smb", "config": {
                    "protocol": "SMB", "host": f"127.0.0.1:{port or info['port']}", "username": USERNAME,
                    "password": password, "pathSeparator": separator,
                    "extras": {"smb": {"share": SHARE, "domain": DOMAIN}}}})["id"]
            missing = runtime.command("POST", "/networks", {"callbackId":"smb-defaults", "config":{
                "protocol":"SMB","host":"","username":"","password":""}})["id"]
            caps = runtime.command("POST", "/networks/capabilities", {"handle":missing,"path":"/"})
            assert all(caps.get(k,True) for k in ["read","write","delete","rename","sync"])
            runtime.command("POST", "/networks/directories", {"handle":missing,"path":"/"}, status=409)
            runtime.command("DELETE", "/resources?handle="+missing)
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
            if info["encrypted"]:
                runtime.command("POST", "/networks/directories", {"handle":handle,"path":"/"}, status=500)
                runtime.command("DELETE", "/resources?handle="+handle)
                print("Required-encryption share rejected, matching pinned JVM", flush=True)
                return
            listing = entries("/")
            file = next(e for e in listing if e["name"] == "中文 &.txt")
            assert file["size"] == len(DATA) and file["path"] == "/中文 &.txt", file
            assert file["createdDate"] == 1577836800000 and file["updatedDate"] == 1577836800000, file
            assert file.get("isSymbolicLinkKnown", False), file
            assert len(entries("/paged")) == 300
            for op, path, to, directory in [
                ("mkdir", "/new", "", True), ("create", "/new/created", "", False),
                ("copy", "/中文 &.txt", "/copied", False), ("rename", "/copied", "/renamed", False),
                ("move", "/renamed", "/moved", False), ("delete", "/moved", "", False),
                ("rename", "/tree", "/renamed-tree", True), ("delete", "/renamed-tree", "", True),
                ("delete-empty-directory", "/empty", "", True),
            ]:
                assert runtime.command("POST", "/networks/" + op, {"handle": handle, "path": path,
                    "newPath": to, "isDirectory": directory}) is True, op
                if op == "copy":
                    assert (root / "copied").read_bytes() == DATA
            runtime.command("POST", "/networks/move", {"handle": handle, "path": "/new/created",
                                                       "newPath": "/conflict"}, status=409)
            transfer = runtime.command("POST", "/networks/download", {"handle": handle, "path": "/中文 &.txt", "size": 7})["id"]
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
                    assert response.headers["X-FolderSpan-Size"] == "7"
            assert received == DATA
            runtime.command("DELETE", "/resources?handle=" + transfer)
            handle = connect()
            for length in [len(DATA), -1]:
                transfer = runtime.command("POST", "/networks/upload", {"handle": handle, "path": "/uploaded", "size": length})["id"]
                for offset in range(0, len(DATA), 65536):
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                        body=DATA[offset:offset + 65536]) == (200, True)
                assert runtime.command("POST", "/networks/uploads?handle=" + transfer) is True
                assert (root / "uploaded").read_bytes() == DATA
                runtime.command("DELETE", "/resources?handle=" + transfer)
            runtime.command("POST", "/networks/directories", {"handle": handle, "path": "/link"}, status=403)
            assert (root.parent / "outside/sentinel").read_bytes() == b"outside"
            runtime.command("DELETE", "/resources?handle=" + handle)
            if uncertain_write:
                with uncertain_proxy(info["port"]) as (port, counts):
                    uncertain = connect(port=port)
                    transfer = runtime.command("POST", "/networks/upload", {"handle": uncertain, "path": "/uncertain", "size": 3})["id"]
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=b"abc") == (200, True)
                    previous_timeout = runtime.socket.gettimeout()
                    runtime.socket.settimeout(75)
                    try:
                        runtime.command("POST", "/networks/uploads?handle=" + transfer, status=500)
                    finally:
                        runtime.socket.settimeout(previous_timeout)
                    runtime.command("DELETE", "/resources?handle=" + transfer)
                    runtime.command("DELETE", "/resources?handle=" + uncertain)
                    assert (root / "uncertain").read_bytes() == b"abc"
                    assert counts == {"writes": 1, "committed": 1, "failures": []}, counts
            wrong = connect("wrong-password")
            runtime.command("POST", "/networks/directories", {"handle": wrong, "path": "/"}, status=500)
            runtime.command("DELETE", "/resources?handle=" + wrong)
        finally:
            runtime.close()
