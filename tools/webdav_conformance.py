"""Real WebDAV peer checks shared by the pinned JVM and Rust hosts."""
import base64
import hashlib
import http.server
import re
import threading
import urllib.request

DATA = bytes(range(256)) * 8192 + b"tail"
XML = """<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
<d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
<d:response><d:href>/dav/%E4%B8%AD%E6%96%87%20%26.txt</d:href><d:propstat><d:prop><d:displayname>中文 &amp;.txt</d:displayname><d:getcontentlength>2097156</d:getcontentlength><d:creationdate>2020-01-01T00:00:00Z</d:creationdate><d:getlastmodified>Tue, 01 Jan 2020 00:00:00 GMT</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>
<d:response><d:href>/dav/child/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
</d:multistatus>""".encode()

def webdav(base, secret, runtime_type):
    for mode in ["Basic", "Token", "Digest"]:
        hits = []
        failures = []
        challenge = 'Digest realm="test", nonce="fixed-nonce", qop="auth", algorithm=MD5, opaque="fixed-opaque"'
        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            def reply(self, status, body=b""):
                self.send_response(status)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            def authorized(self):
                auth = self.headers.get("Authorization", "")
                if mode == "Basic":
                    return auth == "Basic " + base64.b64encode(b"alice:secret").decode()
                if mode == "Token":
                    return auth == "Explicit authorization" and self.headers.get("X-Access") == "Custom token"
                if not auth.startswith("Digest "):
                    self.send_response(401)
                    self.send_header("WWW-Authenticate", challenge)
                    self.send_header("Content-Length", "0")
                    self.send_header("Connection", "close")
                    self.end_headers()
                    self.close_connection = True
                    return False
                fields = dict((k, quoted or plain) for k, quoted, plain in
                              re.findall(r'(\w+)=(?:"([^"]*)"|([^,\s]+))', auth))
                digest = lambda s: hashlib.md5(s.encode()).hexdigest()
                expected = digest(":".join([digest("alice:test:secret"), "fixed-nonce", fields["nc"],
                                           fields["cnonce"], "auth", digest(self.command + ":" + self.path)]))
                assert fields["response"] == expected and fields["uri"] == self.path
                return True
            def handle_request(self):
                try:
                    if not self.authorized():
                        return
                    body = self.rfile.read(int(self.headers.get("Content-Length", "0")))
                    hits.append((self.command, self.path, self.headers.get("Destination", ""),
                                 self.headers.get("Overwrite", ""), body))
                    if self.command == "PROPFIND":
                        assert self.headers.get("Depth") in ("0", "1")
                        self.reply(207, XML)
                    elif self.command == "GET":
                        self.reply(200, DATA)
                    else:
                        self.reply(201)
                except BaseException as error:
                    failures.append(error)
                    self.close_connection = True
            do_PROPFIND = do_GET = do_PUT = do_MKCOL = do_DELETE = do_COPY = do_MOVE = handle_request
            def log_message(self, *args):
                pass
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        runtime = runtime_type(base, secret)
        try:
            extras = {"authType": mode}
            if mode == "Token":
                extras.update({"token": "original", "tokenHeaderName": "X-Access", "tokenPrefix": "Api",
                               "headers": {" X-Access ": "Custom token", "Authorization": "Explicit authorization"}})
            root = f"http://127.0.0.1:{server.server_port}/dav/"
            config = {"protocol": "WebDav", "host": root, "username": "alice", "password": "secret",
                      "extras": {"webdav": extras}}
            connection = runtime.command("POST", "/networks", {"callbackId": "network", "config": config})["id"]
            caps = runtime.command("POST", "/networks/capabilities", {"handle": connection, "path": "/"})
            assert all(caps.get(k, True) for k in ("read", "write", "delete", "rename", "sync")), caps
            cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/"})["id"]
            page = runtime.command("GET", "/networks/directories?handle=" + cursor)
            assert page["finished"] is True
            assert [e["name"] for e in page["entries"]] == ["中文 &.txt", "child"], page
            file, child = page["entries"]
            assert all(not entry.get("isSymbolicLinkKnown", False) for entry in page["entries"])
            assert file["path"] == "/中文 &.txt" and file["size"] == len(DATA)
            assert file["createdDate"] == 1577836800000 and file["updatedDate"] == 0
            assert child["path"] == "/child/" and child["size"] == -1 and child["createdDate"] == -1
            for op, path, to, directory in [
                ("mkdir", "/child", "", True), ("create", "/中文 &.txt", "", False),
                ("copy", "/source", "/目标 #.txt", False), ("rename", "/source", "/renamed", False),
                ("move", "/source", "/moved", False), ("delete", "/child", "", True),
            ]:
                assert runtime.command("POST", "/networks/" + op, {
                    "handle": connection, "path": path, "newPath": to, "isDirectory": directory}) is True
            assert any(r[0] == "PUT" and r[1] == "/dav/%E4%B8%AD%E6%96%87%20&.txt" for r in hits)
            copies = [r for r in hits if r[0] == "COPY"]
            assert len(copies) == 1 and copies[0][2] == root + "%E7%9B%AE%E6%A0%87%20%23.txt" and copies[0][3] == "T", copies
            assert [r[3] for r in hits if r[0] == "MOVE"] == ["T", "F"]
            transfer = runtime.command("POST", "/networks/download", {
                "handle": connection, "path": "/中文 &.txt", "size": 9})["id"]
            received = bytearray()
            while True:
                request = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                    headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
                with urllib.request.urlopen(request, timeout=10) as response:
                    received.extend(response.read())
                    if response.headers["X-FolderSpan-End"] == "true":
                        break
                    assert int(response.headers["X-FolderSpan-Size"]) == len(DATA)
            assert received == DATA
            runtime.command("DELETE", "/resources?handle=" + transfer)
            # Digest uploads are separately tested without replay; a challenged streaming write is not replayed here.
            if mode != "Digest":
                transfer = runtime.command("POST", "/networks/upload", {
                    "handle": connection, "path": "/uploaded", "size": len(DATA)})["id"]
                runtime.command("DELETE", "/resources?handle=" + connection)
                for offset in range(0, len(DATA), 65536):
                    assert runtime.http("PUT", "/api/web-ui/platform/networks/uploads?handle=" + transfer,
                                        body=DATA[offset:offset + 65536]) == (200, True)
                assert runtime.command("POST", "/networks/uploads?handle=" + transfer) is True
                uploads = [r for r in hits if r[1] == "/dav/uploaded"]
                assert len(uploads) == 1 and uploads[0][4] == DATA
                runtime.command("DELETE", "/resources?handle=" + transfer)
            else:
                runtime.command("DELETE", "/resources?handle=" + connection)
            assert not failures, failures
        finally:
            runtime.close()
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)
