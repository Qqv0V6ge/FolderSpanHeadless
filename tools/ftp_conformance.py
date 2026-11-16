"""FTP behavior checks shared by the pinned JVM and Rust runtimes."""
import datetime
import hashlib
import threading
import urllib.request
from ftp_peer import Peer, DATA

def ftp(base, secret, runtime_type, tls=None):
    for label, encoding, passive, name in [
        ("Auto", "utf-8", True, "中文.txt"),
        ("Utf8", "utf-8", False, "中文.txt"),
        ("Gb18030", "gb18030", True, "中文.txt"),
        ("ShiftJis", "shift_jis", True, "日本語.txt"),
        ("Cp949", "cp949", True, "한국어.txt"),
        ("Windows1251", "cp1251", True, "файл.txt"),
    ]:
        server = Peer(encoding, *(tls or (None, None)))
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        runtime = runtime_type(base, secret)
        try:
            config = {"protocol": "FTP", "host": f"127.0.0.1:{server.server_address[1]}",
                      "username": "alice", "password": "secret",
                      "extras": {"ftp": {"passiveMode": passive, "pathEncoding": label, "ftpsEnabled": tls is not None}}}
            connection = runtime.command("POST", "/networks", {"callbackId": "ftp", "config": config})["id"]
            caps = runtime.command("POST", "/networks/capabilities", {"handle": connection, "path": "/"})
            assert all(caps.get(k, True) for k in ("read", "write", "delete", "rename", "sync"))
            assert runtime.command("POST", "/networks/create", {"handle": connection, "path": "/" + name}) is True
            cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/"})["id"]
            page = runtime.command("GET", "/networks/directories?handle=" + cursor)
            assert page["finished"] is True
            entries = page["entries"]
            assert any(e["name"] == name and e["path"] == "/" + name for e in entries), entries
            assert any(e["name"] == ".hidden" and e["isHidden"] for e in entries)
            assert any(e["name"] == "link" and e["isSymbolicLink"] and e["isSymbolicLinkKnown"] for e in entries)
            assert not any(e["name"] == ".." for e in entries)
            date = int(datetime.datetime(2020, 1, 1).timestamp() * 1000)
            assert all(e["createdDate"] == date and e["updatedDate"] == date for e in entries), (date, entries)
            for op, path, to, directory in [
                ("mkdir", "/empty", "", True), ("copy", "/" + name, "/copied", False),
                ("rename", "/copied", "/renamed", False), ("move", "/renamed", "/moved", False),
                ("delete", "/moved", "", False), ("delete-empty-directory", "/empty", "", True),
            ]:
                assert runtime.command("POST", "/networks/" + op, {
                    "handle": connection, "path": path, "newPath": to, "isDirectory": directory}) is True
            assert runtime.command("POST", "/networks/delete", {"handle": connection, "path": "/absent"}) is False
            failure = runtime.command("POST", "/networks/move", {
                "handle": connection, "path": "/data.bin", "newPath": "/existing"}, status=409)
            assert failure["code"] == "resource_unavailable"
            failure = runtime.command("POST", "/networks/copy", {
                "handle": connection, "path": "/unsupported-copy", "newPath": "/copy"}, status=500)
            assert failure["code"] == "platform_error"
            if label in ("Auto", "Utf8"):
                cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/paged"})["id"]
                for count, finished in [(128, False), (128, False), (44, True)]:
                    page = runtime.command("GET", "/networks/directories?handle=" + cursor)
                    assert len(page["entries"]) == count and page["finished"] == finished
                transfer = runtime.command("POST", "/networks/download", {
                    "handle": connection, "path": "/data.bin", "size": -1})["id"]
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
                        assert int(response.headers["X-FolderSpan-Size"]) == 0
                assert received == DATA
                runtime.command("DELETE", "/resources?handle=" + transfer)
                transfer = runtime.command("POST", "/networks/upload", {
                    "handle": connection, "path": "/uploaded", "size": -1})["id"]
                runtime.command("DELETE", "/resources?handle=" + connection)
                for offset in range(0, len(DATA), 65536):
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                        body=DATA[offset:offset + 65536]) == (200, True)
                assert runtime.command("POST", "/networks/uploads?handle=" + transfer) is True
                complete = [r for r in server.records if r["operation"] == "STOR_COMPLETE" and r["path"] == "/uploaded"]
                assert len(complete) == 1 and complete[0]["size"] == len(DATA)
                assert complete[0]["sha256"] == hashlib.sha256(DATA).hexdigest()
                runtime.command("DELETE", "/resources?handle=" + transfer)
                connection = runtime.command("POST", "/networks", {"callbackId": "ftp", "config": config})["id"]
                for path, size, data in [("/short", 3, b"ab"), ("/uncertain", 3, b"abc")]:
                    transfer = runtime.command("POST", "/networks/upload", {
                        "handle": connection, "path": path, "size": size})["id"]
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer, body=data) == (200, True)
                    failure = runtime.command("POST", "/networks/uploads?handle=" + transfer, status=409)
                    assert failure["code"] == "resource_unavailable"
                    runtime.command("DELETE", "/resources?handle=" + transfer)
                assert sum(r["operation"] == "STOR" and r["argument"] == "/uncertain" for r in server.records) == 1
            runtime.command("DELETE", "/resources?handle=" + connection)
            if tls:
                protected = [v for v in server.records if v["operation"] == "DATA_TLS"]
                assert protected and all(v["secure"] for v in protected)
        finally:
            runtime.close()
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

def ftps_identity_failure(base, secret, runtime_type, cert, key):
    server = Peer(cert=cert, key=key)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    runtime = runtime_type(base, secret)
    try:
        config = {"protocol": "FTP", "host": f"localhost:{server.server_address[1]}",
                  "username": "alice", "password": "secret", "extras": {"ftp": {"ftpsEnabled": True}}}
        connection = runtime.command("POST", "/networks", {"callbackId": "ftps", "config": config})["id"]
        failure = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/"}, status=500)
        assert failure["code"] == "platform_error"
        assert sum(r["operation"] == "AUTH" for r in server.records) == 1
        assert not any(r["operation"] in ("USER", "PASS") for r in server.records)
        runtime.command("DELETE", "/resources?handle=" + connection)
    finally:
        runtime.close()
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)


def ftps(base, secret, runtime_type):
    import os
    import subprocess
    import tempfile
    from pathlib import Path
    with tempfile.TemporaryDirectory(prefix="folderspan-ftps-") as temp:
        root = Path(temp)
        os.chmod(root, 0o700)
        good, good_key = root / "good.pem", root / "good-key.pem"
        bad, bad_key = root / "wrong.pem", root / "wrong-key.pem"
        expired = root / "expired.pem"
        with (root / "openssl.log").open("wb") as log:
            for cert, key, domain, sans in [
                (good, good_key, "localhost", "DNS:localhost,IP:127.0.0.1"),
                (bad, bad_key, "wrong.example.test", "DNS:wrong.example.test"),
            ]:
                subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-keyout", str(key), "-out", str(cert), "-days", "1",
                    "-subj", "/CN=" + domain, "-addext", "subjectAltName=" + sans],
                    stdout=log, stderr=log, check=True)
                os.chmod(key, 0o600)
            # shortcut: fixture needs x509 date flags; add an older-CLI fallback when validating such a host.
            subprocess.run(["openssl", "x509", "-in", str(good), "-signkey", str(good_key),
                            "-not_before", "20100101000000Z", "-not_after", "20200101000000Z",
                            "-out", str(expired)], stdout=log, stderr=log, check=True)
        ftp(base, secret, runtime_type, (str(good), str(good_key)))
        ftps_identity_failure(base, secret, runtime_type, str(bad), str(bad_key))
        ftps_identity_failure(base, secret, runtime_type, str(expired), str(good_key))

