"""Independent, bounded Google Drive/Dropbox API model for injected HTTP transports."""
import contextlib
import json
import re
import socket
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, unquote, urlsplit

class CloudPeer:
    def __init__(self):
        self.mode = ""
        self.calls = []
        self.failures = []
        self.sessions = {}
        self.serial = 0
        self.retry_seen = 0
        self.nodes = {}
        for provider in ("google", "dropbox"):
            self.nodes[provider] = {
                "R": {"name": "/", "directory": True, "parents": [], "native": "/Scope"},
                "P": {"name": "target", "directory": True, "parents": ["R"], "native": "/Scope/target"},
                "Q": {"name": "target", "directory": True, "parents": ["R"], "native": "/Scope/other-target"},
                "S": {"name": "source", "directory": True, "parents": ["R"], "native": "/Scope/source"},
                "A": {"name": "same.txt", "data": b"first", "parents": ["R"], "native": "/Scope/same.txt"},
                "B": {"name": "same.txt", "data": b"payload", "parents": ["R"], "native": "/Scope/same.txt"},
                "F": {"name": "old.txt", "data": b"old", "parents": ["S"], "native": "/Scope/source/old.txt"},
                "O": {"name": "outside", "data": b"secret", "parents": [], "native": "/Elsewhere/outside"},
                "L": {"name": "shortcut", "data": b"", "parents": ["R"], "native": "/Scope/shortcut", "link": True},
            }
    def metadata(self, provider, key):
        node = self.nodes[provider][key]
        if provider == "google":
            return {"id": key, "name": node["name"], "mimeType": ("application/vnd.google-apps.shortcut"
                    if node.get("link") else "application/vnd.google-apps.folder" if node.get("directory") else "text/plain"),
                    "size": str(len(node.get("data", b""))), "parents": node["parents"], "trashed": False,
                    "modifiedTime": "2026-01-01T00:00:00Z",
                    "capabilities": {"canAddChildren": True, "canEdit": True, "canReadRevisions": True, "canShare": True}}
        return {".tag": "folder" if node.get("directory") else "file", "id": "id:" + key, "name": node["name"],
                "size": len(node.get("data", b"")), "path_display": node["native"],
                "server_modified": "2026-01-01T00:00:00Z", "rev": "abcdef123", "sharing_info": {"read_only": False}}
    def key(self, value):
        if value in ("root", "__root__", ""): return "R"
        if value.startswith("id:"): return value[3:]
        return value
    def apply(self, provider, session, commit=None):
        nodes = self.nodes[provider]
        if provider == "google":
            key, parent, name = session["key"], session["parent"], session["name"]
        else:
            path = commit["path"]
            if path.startswith("id:"):
                key = self.key(path)
                parent = nodes[key]["parents"][0]
                name = nodes[key]["name"]
            else:
                parent_path, name = path.rsplit("/", 1)
                parent = next(key for key, node in nodes.items() if node["native"] == parent_path)
                matches = [key for key, node in nodes.items() if node["native"] == path]
                assert not matches or commit["mode"] != "add", "strict add conflict"
                key = matches[0] if matches else None
        if key is None:
            self.serial += 1
            key = "N" + str(self.serial)
        nodes[key] = {"name": name, "parents": [parent], "native": nodes[parent]["native"].rstrip("/") + "/" + name,
                      "data": bytes(session["data"])}
        session["key"] = key
        session["complete"] = True
        return self.metadata(provider, key)

@contextlib.contextmanager
def cloud_peer():
    state = CloudPeer()
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *_): pass
        def send(self, value, status=200, headers=None):
            body = value if isinstance(value, bytes) else json.dumps(value).encode()
            try:
                self.send_response(status)
                for name, value in (headers or {}).items(): self.send_header(name, value)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            except ConnectionError: pass
        def body(self):
            size = int(self.headers.get("Content-Length", "0"))
            assert 0 <= size <= 4*1024*1024
            body = self.rfile.read(size)
            assert len(body) == size
            return body
        def handle_call(self):
            try:
                self.dispatch()
            except ConnectionError: pass
            except Exception as error:
                state.failures.append(str(error))
                self.send({"error": "fixture assertion"}, 500)
        do_GET = do_POST = do_PUT = do_PATCH = do_DELETE = handle_call
        def dispatch(self):
            parsed = urlsplit(self.path)
            if parsed.path == "/control":
                params = parse_qs(parsed.query, keep_blank_values=True)
                if "mode" in params:
                    state.mode = params["mode"][0]
                    state.retry_seen = 0
                return self.send({"calls": state.calls, "failures": state.failures})
            host, path = parsed.path[1:].split("/", 1)
            path = "/" + path
            query = parse_qs(parsed.query, keep_blank_values=True)
            data = self.body()
            state.calls.append({"method": self.command, "host": host, "path": path, "size": len(data)})
            if host == "content.googleusercontent.com":
                assert self.headers.get("Authorization") is None
                return self.send(b"payload")
            assert self.headers.get("Authorization") == "Bearer private-cloud-token"
            if host == "www.googleapis.com": return self.google(path, query, data)
            assert host in ("api.dropboxapi.com", "content.dropboxapi.com")
            return self.dropbox(host, path, data)
        def google(self, path, query, data):
            prefix = "/drive/v3/files"
            if path.startswith("/upload/drive/v3/files"):
                key = unquote(path[len("/upload/drive/v3/files"):].strip("/")) or None
                if self.command in ("POST", "PATCH"):
                    assert query["uploadType"] == ["resumable"]
                    metadata = json.loads(data)
                    size = int(self.headers["X-Upload-Content-Length"])
                    assert self.headers["X-Upload-Content-Type"] == "application/octet-stream"
                    state.serial += 1
                    sid = str(state.serial)
                    node = state.nodes["google"].get(key)
                    state.sessions[sid] = {"provider": "google", "key": key, "size": size, "data": bytearray(), "complete": False,
                                          "parent": node["parents"][0] if node else metadata["parents"][0],
                                          "name": node["name"] if node else metadata["name"]}
                    return self.send({}, headers={"Location": "https://www.googleapis.com/upload/drive/v3/files" +
                                     ("/" + key if key else "") + "?upload_id=" + sid})
                assert self.command == "PUT"
                session = state.sessions[query["upload_id"][0]]
                range_ = self.headers["Content-Range"]
                if session["complete"]:
                    return self.send(state.metadata("google", session["key"]))
                if range_.startswith("bytes */") and session["size"] != 0:
                    return self.send({}, 308, {"Range": "bytes=0-" + str(len(session["data"])-1)} if session["data"] else {})
                if session["size"] == 0:
                    assert range_ == "bytes */0" and not data
                else:
                    match = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)", range_)
                    assert match and tuple(map(int, match.groups())) == (len(session["data"]), len(session["data"])+len(data)-1, session["size"])
                session["data"].extend(data)
                if len(session["data"]) == session["size"]:
                    result = state.apply("google", session)
                    if state.mode == "final-failure": return self.send({}, 500)
                    if state.mode == "final-disconnect":
                        self.close_connection = True
                        self.connection.shutdown(socket.SHUT_RDWR)
                        self.connection.close()
                        return
                    return self.send(result, 201)
                assert len(session["data"]) < session["size"]
                return self.send({}, 308, {"Range": "bytes=0-" + str(len(session["data"])-1)})
            assert path.startswith(prefix)
            key = unquote(path[len(prefix):].strip("/")) or None
            if key:
                key = state.key(key)
                if self.command == "GET":
                    if state.mode == "read-retry" and state.retry_seen < 2:
                        state.retry_seen += 1
                        return self.send({}, 429)
                    if query.get("alt") == ["media"]:
                        if state.mode in ("cdn", "evil-redirect"):
                            url = "https://content.googleusercontent.com/file" if state.mode == "cdn" else "https://evil.example.test/file"
                            return self.send({}, 302, {"Location": url})
                        return self.send(state.nodes["google"][key]["data"])
                    return self.send(state.metadata("google", key))
                if self.command == "PATCH":
                    metadata = json.loads(data)
                    node = state.nodes["google"][key]
                    node["name"] = metadata["name"]
                    if "addParents" in query:
                        assert query["removeParents"] == [",".join(node["parents"])]
                        node["parents"] = query["addParents"]
                    return self.send({})
                if self.command == "DELETE":
                    del state.nodes["google"][key]
                    return self.send({})
            if self.command == "POST":
                metadata = json.loads(data)
                state.serial += 1
                key = "D" + str(state.serial)
                state.nodes["google"][key] = {"name": metadata["name"], "parents": metadata["parents"], "directory": True, "native": ""}
                return self.send({"id": key})
            assert self.command == "GET" and key is None
            parent = re.search(r"'([^']+)' in parents", query["q"][0])[1]
            keys = [key for key, node in state.nodes["google"].items() if parent in node["parents"]]
            if state.mode == "duplicate-id": keys = ["A", "A"]
            if state.mode == "cursor-cycle":
                return self.send({"files": [], "nextPageToken": "repeat"})
            return self.send({"files": [state.metadata("google", key) for key in keys]})
        def dropbox(self, host, path, data):
            assert path.startswith("/2/files/") or path.startswith("/2/sharing/")
            if path.startswith("/2/sharing/"):
                return self.send({"id": json.loads(data)["file"], "permissions": [
                    {"action": {".tag": name}, "allow": True}
                    for name in ("invite_viewer", "invite_editor", "create_view_link", "unshare")]})
            op = path[len("/2/files/"):]
            nodes = state.nodes["dropbox"]
            if host == "content.dropboxapi.com":
                argument = self.headers["Dropbox-API-Arg"]
                assert all(32 <= ord(c) <= 126 for c in argument)
                argument = json.loads(argument)
                if op == "download":
                    if state.mode == "partial-download":
                        self.send_response(200)
                        self.send_header("Content-Length", "7")
                        self.end_headers()
                        self.wfile.write(b"pay")
                        self.wfile.flush()
                        self.close_connection = True
                        return
                    return self.send(nodes[state.key(argument["path"])]["data"])
                if op == "upload_session/start":
                    assert argument == {"close": False} and not data
                    state.serial += 1
                    sid = str(state.serial)
                    state.sessions[sid] = {"provider": "dropbox", "data": bytearray(), "complete": False, "key": None}
                    return self.send({"session_id": sid})
                cursor = argument["cursor"]
                session = state.sessions[cursor["session_id"]]
                if op == "upload_session/append_v2":
                    assert argument["close"] is False
                    if session["complete"]:
                        return self.send({"error": {".tag": "closed"}}, 409)
                    if cursor["offset"] != len(session["data"]):
                        return self.send({"error": {".tag": "incorrect_offset", "correct_offset": len(session["data"])}}, 409)
                    session["data"].extend(data)
                    return self.send({})
                assert op == "upload_session/finish" and not data and cursor["offset"] == len(session["data"])
                commit = argument["commit"]
                assert commit["autorename"] is False and commit["strict_conflict"] is True
                result = state.apply("dropbox", session, commit)
                if state.mode == "final-failure": return self.send({}, 500)
                if state.mode == "final-disconnect":
                    self.close_connection = True
                    self.connection.shutdown(socket.SHUT_RDWR)
                    self.connection.close()
                    return
                return self.send(result)
            body = json.loads(data)
            if op == "get_metadata" and state.mode == "read-retry" and state.retry_seen < 2:
                state.retry_seen += 1
                return self.send({}, 429)
            if op == "get_metadata": return self.send(state.metadata("dropbox", state.key(body["path"])))
            if op in ("list_folder", "list_folder/continue"):
                if state.mode == "cursor-cycle": return self.send({"entries": [], "has_more": True, "cursor": "repeat"})
                parent = state.key(body["path"])
                keys = [key for key, node in nodes.items() if parent in node["parents"]]
                if state.mode == "duplicate-id": keys = ["A", "A"]
                return self.send({"entries": [state.metadata("dropbox", key) for key in keys], "has_more": False})
            if op == "delete_v2":
                del nodes[state.key(body["path"])]
                return self.send({})
            if op == "move_v2":
                key = state.key(body["from_path"])
                parent, name = body["to_path"].rsplit("/", 1)
                target = next(key for key, node in nodes.items() if node["native"] == parent)
                node = nodes[key]
                node.update(name=name, parents=[target], native=body["to_path"])
                assert body["autorename"] is False
                return self.send({})
            if op == "create_folder_v2":
                parent, name = body["path"].rsplit("/", 1)
                target = next(key for key, node in nodes.items() if node["native"] == parent)
                state.serial += 1
                nodes["D"+str(state.serial)] = {"name": name, "parents": [target], "native": body["path"], "directory": True}
                return self.send({})
            raise AssertionError("unexpected Dropbox operation " + op)
    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    server.daemon_threads = True
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield f"http://127.0.0.1:{server.server_port}", state
    finally:
        server.shutdown()
        server.server_close()
        thread.join()

if __name__ == "__main__":
    with cloud_peer() as (base, _):
        print(json.dumps({"base": base}), flush=True)
        input()
