"""Loopback OAuth broker fixture: no external service or real credential is used."""
import base64
import contextlib
import hashlib
import json
import secrets
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

@contextlib.contextmanager
def oauth_peer():
    state = {"mode": "", "pending": {}, "starts": 0, "polls": 0, "cancels": 0,
             "revokes": 0, "forgets": 0, "refreshes": 0, "failures": []}
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_): pass
        def send(self, value, status=200):
            body = json.dumps(value).encode()
            try:
                self.send_response(status)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except ConnectionError:
                pass
        def do_POST(self):
            try:
                size = int(self.headers["Content-Length"])
                assert 0 <= size <= 65536
                body = json.loads(self.rfile.read(size))
                assert self.headers.get("Authorization") is None
                assert self.headers["Content-Type"].startswith("application/json")
                operation = self.path.removeprefix("/broker/")
                mode = state["mode"]
                data = {}
                if operation == "start":
                    assert body["provider"] in ("google", "dropbox")
                    challenge = body["challenge"]
                    assert len(challenge) == 43 and "verifier" not in body
                    assert body.get("permissions", []) in ([], ["SHARING"])
                    ticket = "private-ticket-" + secrets.token_urlsafe(12)
                    state["pending"][ticket] = {**body, "polls": 0}
                    state["starts"] += 1
                    data = {"ticket": ticket, "loginUrl": base + "/authorize?code=public-code",
                            "userCode": "ABCD", "expiresAt": int(time.time()*1000) + 120000,
                            "acceptedPermissions": [] if mode == "unaccepted" else body.get("permissions", [])}
                elif operation in ("poll", "cancel"):
                    record = state["pending"][body["ticket"]]
                    assert len(body["verifier"]) == 43
                    challenge = base64.urlsafe_b64encode(hashlib.sha256(body["verifier"].encode()).digest()).decode().rstrip("=")
                    assert challenge == record["challenge"], "PKCE proof mismatch"
                    if operation == "cancel":
                        state["cancels"] += 1
                        del state["pending"][body["ticket"]]
                    else:
                        state["polls"] += 1
                        record["polls"] += 1
                        if mode == "denied":
                            data = {"status": "denied"}
                        elif record["polls"] == 1 or mode == "pending":
                            data = {"status": "pending"}
                        else:
                            data = {"status": "authorized", "providerAccountId": "other" if mode == "other-account" else "alice",
                                    "label": "Alice", "accessToken": "private-access", "grant": "private-grant",
                                    "expiresAt": int(time.time()*1000) + 120000,
                                    "grantedScopes": [] if mode == "missing-scopes" else (
                                        ["https://www.googleapis.com/auth/drive.file"] if record["provider"] == "google"
                                        else ["sharing.read", "sharing.write"])}
                elif operation == "revoke":
                    assert body["grant"] == "private-grant"
                    state["revokes"] += 1
                    state["forgets"] += int(body.get("forgetOnly", False))
                    if mode == "revoke-failed":
                        return self.send({}, 503)
                elif operation == "refresh":
                    assert body == {"grant": "private-grant"}
                    state["refreshes"] += 1
                    data = {"providerAccountId": "alice", "accessToken": "private-refreshed",
                            "expiresAt": int(time.time()*1000) + 120000}
                else:
                    raise AssertionError("unexpected broker route: " + self.path)
                self.send({"code": 0, "data": data})
            except ConnectionError:
                pass
            except Exception as error:
                state["failures"].append(str(error))
                self.send({}, 500)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    base = f"http://127.0.0.1:{server.server_port}/broker"
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield base, state
    finally:
        server.shutdown()
        server.server_close()
        thread.join()
