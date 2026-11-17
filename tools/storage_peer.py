"""Isolated Nextcloud/Seafile authorization peer; all credentials are synthetic."""
import argparse
import contextlib
import json
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LIB_A = "00000000-0000-0000-0000-000000000001"
LIB_B = "00000000-0000-0000-0000-000000000002"

@contextlib.contextmanager
def peer(extra=None):
    state = {"mode": "normal", "starts": 0, "polls": {}, "revokes": 0, "completedRevokes": 0, "users": 0, "forbidden": 0, "failures": []}
    release = threading.Event()
    lock = threading.Lock()
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_):
            pass
        def send(self, code, value, headers=None):
            data = value if isinstance(value, bytes) else json.dumps(value).encode()
            self.send_response(code)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Content-Type", (headers or {}).get("Content-Type", "application/json"))
            for k, v in (headers or {}).items():
                if k.lower() != "content-type":
                    self.send_header(k, v)
            try:
                self.end_headers()
                self.wfile.write(data)
            except ConnectionError:
                pass
        def handle(self):
            try:
                super().handle()
            except ConnectionError:
                self.close_connection = True
        def checked(self):
            try:
                self.route()
            except ConnectionError:
                self.close_connection = True
            except BaseException as error:
                state["failures"].append(type(error).__name__ + ": fixture assertion")
                self.send(500, {"error": "fixture assertion"})
        do_POST = do_GET = do_DELETE = do_PUT = do_PROPFIND = do_MKCOL = do_COPY = do_MOVE = checked
        def route(self):
            path = urllib.parse.urlsplit(self.path)
            if self.headers.get("Transfer-Encoding", "").lower() == "chunked":
                data = bytearray()
                while True:
                    size = int(self.rfile.readline(128).strip(), 16)
                    assert size <= 65536 and len(data) + size <= 4 * 1024 * 1024
                    if not size:
                        assert self.rfile.read(2) == b"\r\n"
                        break
                    data.extend(self.rfile.read(size))
                    assert self.rfile.read(2) == b"\r\n"
                data = bytes(data)
            else:
                data = self.rfile.read(int(self.headers.get("Content-Length", 0)))
            mode = state["mode"]
            if path.path == "/control":
                query = urllib.parse.parse_qs(path.query)
                if "mode" in query:
                    state["mode"] = query["mode"][0]
                    release.clear()
                if "release" in query:
                    release.set()
                return self.send(200, state)
            if path.path == "/forbidden":
                state["forbidden"] += 1
                return self.send(500, {})
            if path.path == "/nc/index.php/login/v2":
                assert self.command == "POST" and not self.headers.get("Authorization")
                assert self.headers.get("User-Agent") == "FolderSpan" and not data
                if mode == "redirect":
                    return self.send(302, {}, {"Location": base + "/forbidden"})
                if mode == "oversize":
                    return self.send(200, b"[" + b" " * (1024 * 1024) + b"]")
                if mode == "invalid-json":
                    return self.send(200, b"{")
                with lock:
                    state["starts"] += 1
                    token = "private-poll-" + str(state["starts"])
                    state["polls"][token] = 0
                login = base + "/nc/login/test"
                if state.get("browserApprovalRequired"):
                    login += "?flow=" + str(state["starts"])
                endpoint = base + "/nc/poll"
                if mode == "other-origin":
                    login = "http://127.0.0.1:1/steal"
                if mode == "other-path":
                    endpoint = base + "/forbidden"
                return self.send(200, {"login": login, "poll": {"endpoint": endpoint, "token": token}})
            if path.path == "/nc/poll":
                assert self.command == "POST" and self.headers["Content-Type"].startswith("application/x-www-form-urlencoded")
                assert not self.headers.get("Authorization")
                token = urllib.parse.parse_qs(data.decode())["token"][0]
                assert token in state["polls"]
                state["polls"][token] += 1
                if mode == "block-poll":
                    release.wait(5)
                if state.get("browserApprovalRequired") and token not in state.get("browserApproved", []):
                    return self.send(404, {})
                if state["polls"][token] == 1:
                    return self.send(404, {})
                return self.send(200, {"server": base + ("/sf" if mode == "other-server" else "/nc"),
                                      "loginName": "alice@example.test", "appPassword": "private-app-password"})
            if path.path == "/nc/ocs/v2.php/cloud/user":
                import base64
                expected = "Basic " + base64.b64encode(b"alice@example.test:private-app-password").decode()
                assert self.command == "GET" and self.headers.get("Authorization") == expected
                assert self.headers.get("OCS-APIRequest") == "true"
                state["users"] += 1
                if mode == "block-user":
                    release.wait(5)
                if mode == "user-failed":
                    return self.send(503, {})
                return self.send(200, {"ocs": {"data": {"id": "other-uid" if mode == "other-account" else "alice-uid",
                                                       "display-name": "Alice"}}})
            if path.path == "/nc/ocs/v2.php/core/apppassword":
                assert self.command == "DELETE" and self.headers.get("OCS-APIRequest") == "true"
                state["revokes"] += 1
                if mode == "block-user":
                    import time
                    time.sleep(.15)
                state["completedRevokes"] += 1
                return self.send(500 if mode == "revoke-failed" else 200, {})
            if path.path in ["/sf/api2/account/info/", "/sf/api2/repos/"]:
                assert self.headers.get("Authorization") == "Bearer private-seafile"
                if path.path.endswith("/info/"):
                    return self.send(200, {"email": "alice@example.test"})
                return self.send(200, [{"id": LIB_A, "name": "Documents", "permission": "rw"},
                                       {"id": LIB_B, "name": "Shared", "permission": "r"}])
            if path.path in ["/repo/api/v2.1/via-repo-token/repo-info/", "/repo/api/v2.1/via-repo-token/dir/"]:
                token = self.headers.get("Authorization")
                assert token in ["Bearer private-repo-rw", "Bearer private-repo-ro"]
                if path.path.endswith("/dir/"):
                    if extra is not None and extra(self, path, data, state, base):
                        return
                    assert urllib.parse.parse_qs(path.query)["path"] == ["/"]
                    return self.send(200, {"user_perm": "rw" if token.endswith("-rw") else "r", "dirent_list": []})
                return self.send(200, {"repo_id": LIB_A, "repo_name": "Documents"})
            if extra is not None and extra(self, path, data, state, base):
                return
            self.send(404, {})
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    base = "http://127.0.0.1:" + str(server.server_port)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield base, state, release
        assert not state["failures"], state["failures"]
    finally:
        release.set()
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    with peer() as (base, _, _):
        print(json.dumps({"base": base}), flush=True)
        input()
