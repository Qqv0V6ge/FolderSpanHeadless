"""Account/repository-token Seafile API and a separate unauthenticated file server."""
import argparse
import contextlib
import email.parser
import email.policy
import json
import posixpath
import threading
import urllib.parse
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from storage_peer import peer as accounts_peer, LIB_A
DATA = bytes(range(256)) * 8192 + b"tail"

@contextlib.contextmanager
def peer(extra=None):
    tree = {"/": None, "/selected": None, "/selected/empty": None, "/selected/paged": None,
            "/selected/中文 file ": DATA, "/selected/.hidden": b"x"}
    tree.update({f"/selected/paged/item{i:03}": b"" for i in range(300)})
    counts = {"writes": 0, "reads": 0, "links": 0, "mutations": 0, "early": 0, "failures": []}
    ready = threading.Event()
    outer = {}
    def send(handler, code, data=b"", headers=None):
        if not isinstance(data, bytes):
            data = json.dumps(data).encode()
        handler.send_response(code)
        handler.send_header("Content-Length", str(len(data)))
        for k, v in (headers or {}).items():
            handler.send_header(k, v)
        try:
            handler.end_headers()
            handler.wfile.write(data)
        except ConnectionError:
            pass
    def transfer(path, operation="download"):
        mode = outer["state"]["mode"]
        query = urllib.parse.urlencode({"path": path, "ticket": "private-signed"})
        if operation == "download":
            operation = {"redirect": "redirect", "cycle": "cycle", "leave-origin": "leave-origin"}.get(mode, operation)
        url = files + "/" + operation + "?" + query
        if mode == "other-transfer-host":
            url = url.replace("127.0.0.1", "localhost")
        return url
    class FileHandler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"
        def log_message(self, *_):
            pass
        def do_GET(self):
            try:
                assert not self.headers.get("Authorization"), "unexpected authorization"
                assert self.headers.get("Accept-Encoding") == "identity", "unexpected encoding"
                url = urllib.parse.urlsplit(self.path)
                query = urllib.parse.parse_qs(url.query)
                path = query["path"][0]
                assert query["ticket"] and set(query["ticket"]) == {"private-signed"}, "unexpected ticket values"
                assert len(set(query["path"])) == 1, "conflicting transfer paths"
                if url.path == "/redirect":
                    return send(self, 302, headers={"Location": files + "/download?" + url.query})
                if url.path == "/cycle":
                    return send(self, 302, headers={"Location": self.path})
                if url.path == "/leave-origin":
                    return send(self, 302, headers={"Location": outer["base"] + "/forbidden"})
                assert url.path == "/download", "unexpected download path"
                if path not in tree or tree[path] is None:
                    return send(self, 404)
                counts["reads"] += 1
                send(self, 200, tree[path], {"Content-Type": "application/octet-stream"})
            except ConnectionError:
                self.close_connection = True
            except BaseException as error:
                counts["failures"].append(type(error).__name__ + ": file request: " + str(error))
                send(self, 500)
        def do_POST(self):
            try:
                assert not self.headers.get("Authorization")
                url = urllib.parse.urlsplit(self.path)
                query = urllib.parse.parse_qs(url.query)
                assert url.path == "/upload" and query["ticket"] == ["private-signed"] and query["ret-json"] == ["1"]
                if outer["state"]["mode"] == "early-success":
                    for _ in range(32):
                        line = self.rfile.readline(8192)
                        if line.lower().startswith(b"content-type: application/octet-stream"):
                            assert self.rfile.readline(2) == b"\r\n"
                            break
                    else:
                        raise AssertionError("missing multipart file header")
                    counts["early"] += 1
                    self.close_connection = True
                    return send(self, 200, [{"name": "early", "size": 0}])
                length = int(self.headers["Content-Length"])
                assert length <= 4 * 1024 * 1024
                body = self.rfile.read(length)
                message = email.parser.BytesParser(policy=email.policy.default.clone(utf8=True)).parsebytes(
                    b"Content-Type: " + self.headers["Content-Type"].encode() + b"\r\nMIME-Version: 1.0\r\n\r\n" + body)
                assert message.is_multipart()
                parts = list(message.iter_parts())
                assert len(parts) == 3
                fields = {p.get_param("name", header="content-disposition"): p for p in parts}
                parent = fields["parent_dir"].get_payload(decode=True).decode()
                assert parent == query["path"][0] and tree[parent] is None
                assert fields["replace"].get_payload(decode=True) == b"1"
                name = fields["file"].get_param("filename", header="content-disposition")
                data = fields["file"].get_payload(decode=True)
                assert name and "/" not in name and "\r" not in name and "\n" not in name
                destination = parent.rstrip("/") + "/" + name
                tree[destination] = data
                counts["writes"] += 1
                counts["mutations"] += 1
                mode = outer["state"]["mode"]
                if mode == "upload-failed":
                    return send(self, 500)
                send(self, 200, [{"name": "wrong" if mode == "wrong-metadata" else name, "size": len(data)}])
            except ConnectionError:
                self.close_connection = True
            except BaseException as error:
                counts["failures"].append(type(error).__name__ + ": multipart request")
                send(self, 500)
    server = ThreadingHTTPServer(("127.0.0.1", 0), FileHandler)
    server.daemon_threads = True
    files = "http://127.0.0.1:" + str(server.server_port)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    def api(handler, parsed, body, state, base):
        query = urllib.parse.parse_qs(parsed.query)
        if extra is not None and extra(handler,parsed,body,state,base,tree,counts,transfer):
            return True
        if parsed.path == "/control/tree":
            return handler.send(200, {"names": list(tree), **counts}) or True
        repo_token = parsed.path.startswith("/repo/")
        prefixes = ["/repo/api/v2.1/via-repo-token/",
                    "/sf/api2/repos/" + LIB_A + "/", "/sf/api/v2.1/repos/" + LIB_A + "/"]
        prefix = next((p for p in prefixes if parsed.path.startswith(p)), None)
        if prefix is None:
            return False
        token = handler.headers.get("Authorization")
        assert token in (["Bearer private-repo-rw", "Bearer private-repo-ro"] if repo_token else ["Bearer private-seafile"])
        operation = parsed.path[len(prefix):].strip("/")
        selected = query.get("path" if repo_token else "p", ["/"])[0].rstrip("/") or "/"
        assert selected == "/" or selected.startswith("/selected")
        method = handler.command
        if method == "GET" and operation == "dir":
            if selected not in tree or tree[selected] is not None:
                return handler.send(404, {}) or True
            entries = [{"name": key.rsplit("/", 1)[1], "type": "dir" if value is None else "file",
                        "size": -1 if value is None else len(value), "mtime": 1577836800}
                       for key, value in tree.items() if key != selected and posixpath.dirname(key) == selected]
            if state["mode"] == "bad-name":
                entries.append({"name": "../escape", "type": "file"})
            if state["mode"] == "duplicate" and entries:
                entries.append(entries[0])
            result = {"dirent_list": entries, "user_perm": "rw" if token.endswith("-rw") else "r"} if repo_token else entries
            return handler.send(200, result) or True
        if method == "GET" and operation in ["file", "download-link", "upload-link"]:
            if operation != "upload-link" and (selected not in tree or tree[selected] is None):
                return handler.send(404, {}) or True
            counts["links"] += 1
            return handler.send(200, transfer(selected, "upload" if operation == "upload-link" else "download")) or True
        if method == "DELETE" and operation in ["file", "dir"]:
            if selected not in tree:
                return handler.send(404, {}) or True
            for key in list(tree):
                if key == selected or key.startswith(selected + "/"):
                    del tree[key]
            counts["mutations"] += 1
            return handler.send(200, b"") or True
        if method == "POST" and operation in ["file", "dir"]:
            form = urllib.parse.parse_qs(body.decode())
            action = form["operation"][0]
            if action == "mkdir":
                assert operation == "dir" and selected not in tree and tree[posixpath.dirname(selected)] is None
                tree[selected] = None
            else:
                assert action == "rename" and selected in tree
                destination = posixpath.dirname(selected).rstrip("/") + "/" + form["newname"][0]
                assert destination not in tree
                for key in list(tree):
                    if key == selected or key.startswith(selected + "/"):
                        tree[destination + key[len(selected):]] = tree.pop(key)
            counts["mutations"] += 1
            return handler.send(200, b"") or True
        return handler.send(405, {}) or True
    try:
        with accounts_peer(extra=api) as (base, state, release):
            outer.update(base=base, state=state)
            ready.set()
            yield base, state, release, tree, counts
            assert not counts["failures"], counts["failures"]
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    with peer() as (base, _, _, _, _):
        print(json.dumps({"base": base}), flush=True)
        input()
