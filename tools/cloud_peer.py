"""Independent, bounded Google Drive/Dropbox API model for injected HTTP transports."""
import contextlib
import hashlib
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
        self.share_deletes = []
        self.google_permissions = {"B": {
            "owner": {"id": "owner", "type": "user", "role": "owner", "emailAddress": "owner@example.test"},
            "inherited": {"id": "inherited", "type": "user", "role": "reader", "emailAddress": "inherited@example.test",
                          "permissionDetails": [{"inherited": True}]},
        }}
        self.dropbox_links = {}
        self.dropbox_members = {"B": {"users": [
            {"user": {"account_id": "dbid:owner", "email": "owner@example.test"}, "access_type": {".tag": "owner"},
             "permissions": [{"action": {".tag": "remove"}, "allow": True}]}
        ], "groups": [], "invitees": []}}
        self.sessions = {}
        self.revisions = {
            "google": {"B": [{"id": "r1", "data": b"previous", "keepForever": False},
                             {"id": "r2", "data": b"earlier", "keepForever": True}]},
            "dropbox": {"B": [{"id": "abc000001", "data": b"previous"},
                              {"id": "abc000002", "data": b"earlier"}]},
        }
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
                    "webViewLink": "https://drive.google.com/file/d/" + key + "/view",
                    "md5Checksum": "invalid" if self.mode == "restore-wrong-checksum" else hashlib.md5(node.get("data", b"")).hexdigest(),
                    "capabilities": {"canAddChildren": True, "canEdit": True, "canReadRevisions": True, "canShare": self.mode != "share-permission-denied"}}
        return {".tag": "folder" if node.get("directory") else "file", "id": "id:" + key, "name": node["name"],
                "size": len(node.get("data", b"")), "path_display": node["native"],
                "server_modified": "2026-01-01T00:00:00Z", "rev": node.get("rev", "abcdef123"), "sharing_info": {"read_only": False},
                "content_hash": "invalid" if self.mode == "restore-wrong-checksum" else self.dropbox_hash(node.get("data", b""))}
    @staticmethod
    def dropbox_hash(data):
        blocks = b"".join(hashlib.sha256(data[i:i+4*1024*1024]).digest() for i in range(0, len(data), 4*1024*1024))
        return hashlib.sha256(blocks).hexdigest()
    def revision_metadata(self, provider, key, revision):
        if provider == "google":
            return {"id": revision["id"], "size": str(len(revision["data"])), "keepForever": revision["keepForever"],
                    "modifiedTime": "2025-12-01T00:00:00Z", "md5Checksum": hashlib.md5(revision["data"]).hexdigest()}
        value = self.metadata(provider, key)
        value.update(size=len(revision["data"]), rev=revision["id"], server_modified="2025-12-01T00:00:00Z",
                     content_hash=self.dropbox_hash(revision["data"]))
        return value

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
                if isinstance(commit["mode"], dict):
                    assert commit["mode"] == {".tag": "update", "update": nodes[key].get("rev", "abcdef123")}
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
                      "data": bytes(session["data"]), "rev": f"{self.serial+1:09x}"}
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
            parts = [unquote(p) for p in path[len(prefix):].strip("/").split("/")]
            if len(parts) >= 2 and parts[1] == "permissions":
                return self.google_sharing(parts[0], parts[2] if len(parts) > 2 else None, query, data)
            if len(parts) >= 2 and parts[1] == "revisions":
                key = parts[0]
                revisions = state.revisions["google"].get(key, [])
                if len(parts) == 2:
                    page = 1 if query.get("pageToken") == ["next"] else 0
                    return self.send({"revisions": [state.revision_metadata("google", key, revisions[page])],
                                      "nextPageToken": "next" if page == 0 else None})
                revision = next((v for v in revisions if v["id"] == parts[2]), None)
                if revision is None: return self.send({}, 404)
                if self.command == "PATCH":
                    assert json.loads(data) == {"keepForever": True}
                    revision["keepForever"] = True
                    return self.send({})
                if query.get("alt") == ["media"]:
                    assert revision["keepForever"]
                    return self.send(revision["data"])
                return self.send(state.revision_metadata("google", key, revision))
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
        def google_sharing(self, key, permission_id, query, data):
            permissions = state.google_permissions.setdefault(key, {})
            if self.command == "GET":
                if permission_id is not None:
                    value = permissions.get(permission_id)
                    return self.send(value or {}, 200 if value else 404)
                values = list(permissions.values())
                page = 1 if query.get("pageToken") == ["nextperm"] else 0
                entries = values[1:] if page else values[:1]
                return self.send({"permissions": entries, "nextPageToken": "nextperm" if page == 0 and len(values) > 1 else None})
            if self.command == "DELETE":
                if state.mode == "share-rollback-failed": return self.send({}, 500)
                state.share_deletes.append(permission_id)
                if state.mode != "share-still-visible": permissions.pop(permission_id, None)
                return self.send(b"")
            assert self.command == "POST" and permission_id is None
            body = json.loads(data)
            assert body["type"] in ("anyone", "user") and body["role"] in ("reader", "writer", "commenter")
            if body["type"] == "anyone": assert body["allowFileDiscovery"] is False
            state.serial += 1
            identifier = "permission-" + str(state.serial)
            value = {"id": identifier, **body, "permissionDetails": [{"inherited": False}]}
            if state.mode in ("share-wrong-role", "share-rollback-failed", "share-existing-id"):
                value["role"] = "writer" if body["role"] != "writer" else "reader"
            permissions[identifier] = value.copy()
            if state.mode == "share-existing-id":
                permissions.pop(identifier)
                value["id"] = "owner"
            if state.mode == "share-unknown-identity": value["id"] = ""
            return self.send(value)

        def dropbox_sharing(self, operation, body):
            if operation == "get_file_metadata":
                if state.mode == "share-permission-denied": return self.send({}, 403)
                return self.send({"id": body["file"], "permissions": [
                    {"action": {".tag": name}, "allow": True}
                    for name in ("invite_viewer", "invite_editor", "create_view_link", "unshare")]})
            if operation == "list_shared_links":
                if "cursor" in body:
                    _, key, offset = body["cursor"].split(":")
                    offset = int(offset)
                else:
                    assert body["direct_only"] is True
                    key, offset = state.key(body["path"]), 0
                links = state.dropbox_links.get(key, [])
                more = len(links) > offset + 1
                return self.send({"links": links[offset:offset+1], "has_more": more, "cursor": f"links:{key}:{offset+1}"})
            if operation in ("list_file_members", "list_file_members/continue"):
                if operation.endswith("/continue"): key = body["cursor"]
                else:
                    assert body["include_inherited"] is False and body["limit"] == 100
                    key = state.key(body["file"])
                return self.send(state.dropbox_members.setdefault(key, {"users": [], "groups": [], "invitees": []}))
            if operation == "create_shared_link_with_settings":
                key = state.key(body["path"])
                settings = body["settings"]
                assert settings["access"] == {".tag": "viewer"} and settings["audience"] == {".tag": "public"}
                assert settings["allow_download"] is True
                state.serial += 1
                url = f"https://www.dropbox.com/s/{state.serial}/shared"
                role = "editor" if state.mode in ("share-wrong-role", "share-rollback-failed") else "viewer"
                result = {"id": "id:"+key, "url": url, "link_permissions": {
                    "link_access_level": {".tag": role}, "can_revoke": True,
                    "effective_audience": {".tag": "public"}}}
                if "expires" in settings: result["expires"] = settings["expires"]
                state.dropbox_links.setdefault(key, []).append(json.loads(json.dumps(result)))
                if state.mode == "share-unknown-identity": result["url"] = ""
                return self.send(result)
            if operation == "revoke_shared_link":
                if state.mode == "share-rollback-failed": return self.send({}, 500)
                state.share_deletes.append(body["url"])
                if state.mode != "share-still-visible":
                    for links in state.dropbox_links.values():
                        links[:] = [link for link in links if link["url"] != body["url"]]
                return self.send(b"")
            if operation == "add_file_member":
                assert body["quiet"] is False and len(body["members"]) == 1
                member = body["members"][0]
                assert member[".tag"] == "email"
                key = state.key(body["file"])
                role = body["access_level"][".tag"]
                if state.mode in ("share-wrong-role", "share-rollback-failed"):
                    role = "editor" if role != "editor" else "viewer"
                value = {"invitee": {"email": member["email"]}, "access_type": {".tag": role},
                         "permissions": [{"action": {".tag": "remove"}, "allow": True}]}
                state.dropbox_members.setdefault(key, {"users": [], "groups": [], "invitees": []})["invitees"].append(value)
                outcome = {"result": {".tag": "success", "success": {".tag": role}}}
                return self.send([outcome, outcome] if state.mode == "share-unknown-identity" else [outcome])
            assert operation == "remove_file_member_2", operation
            if state.mode == "share-rollback-failed": return self.send({}, 500)
            key = state.key(body["file"])
            selector = body["member"]
            state.share_deletes.append(json.dumps(selector))
            if state.mode != "share-still-visible":
                members = state.dropbox_members[key]
                def selected(member):
                    if selector[".tag"] == "email":
                        return member.get("user", member.get("invitee", {})).get("email", "").lower() == selector["email"].lower()
                    return (member.get("user", {}).get("account_id") == selector["dropbox_id"] or
                            member.get("group", {}).get("group_id") == selector["dropbox_id"])
                for kind in ("users", "groups", "invitees"): members[kind][:] = [m for m in members[kind] if not selected(m)]
            return self.send({".tag": "success"})

        def dropbox(self, host, path, data):
            assert path.startswith("/2/files/") or path.startswith("/2/sharing/")
            if path.startswith("/2/sharing/"):
                return self.dropbox_sharing(path[len("/2/sharing/"):], json.loads(data))
            op = path[len("/2/files/"):]
            nodes = state.nodes["dropbox"]
            if host == "content.dropboxapi.com":
                argument = self.headers["Dropbox-API-Arg"]
                assert all(32 <= ord(c) <= 126 for c in argument)
                argument = json.loads(argument)
                if op == "download":
                    if argument["path"].endswith("/.folderspan-content.json"):
                        assert argument["path"] == "/Scope/.folderspan-content.json"
                        if state.mode == "manifest-permission":
                            return self.send({"error_summary":"path/no_permission/"},409)
                        if not state.mode.startswith("manifest-"):
                            return self.send({"error_summary":"path/not_found/synthetic"},409)
                        if state.mode == "manifest-retry" and state.retry_seen < 2:
                            state.retry_seen += 1
                            return self.send({},503)
                        revision = "invalid!" if state.mode == "manifest-invalid-revision" else "abcdef123"
                        body = (b"" if state.mode == "manifest-empty" else
                                b"x"*(4*1024*1024+1) if state.mode == "manifest-oversized" else b"{}")
                        return self.send(body,headers={"Dropbox-API-Result":json.dumps({"rev":revision})})
                    if argument["path"].startswith("rev:"):
                        revision = next(v for versions in state.revisions["dropbox"].values() for v in versions
                                        if v["id"] == argument["path"][4:])
                        return self.send(revision["data"])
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
            if op == "get_metadata":
                if body["path"].startswith("rev:"):
                    for key, versions in state.revisions["dropbox"].items():
                        for version in versions:
                            if version["id"] == body["path"][4:]:
                                return self.send(state.revision_metadata("dropbox", key, version))
                    return self.send({}, 409)
                return self.send(state.metadata("dropbox", state.key(body["path"])))
            if op == "list_revisions":
                key = state.key(body["path"])
                assert body["mode"] == {".tag": "id"} and body["limit"] == 100
                versions = state.revisions["dropbox"][key]
                page = 1 if "before_rev" in body else 0
                return self.send({"entries": [state.revision_metadata("dropbox", key, versions[page])], "has_more": page == 0})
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
