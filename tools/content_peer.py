"""Stateful generic DAV peer for password-location contracts; all bytes are synthetic."""
import base64
import contextlib
import copy
import html
import posixpath
import urllib.parse
from storage_peer import peer as account_peer

@contextlib.contextmanager
def content_peer():
    tree = {"/": {"directory": True, "data": b""}}
    counts = {"writes": 0, "reads": 0, "mutations": 0}
    def dav(handler, parsed, body, state, base):
        if not parsed.path.startswith("/dav"): return False
        assert parsed.path == "/dav" or parsed.path.startswith("/dav/")
        expected = "Basic "+base64.b64encode(b"fixture:synthetic-password").decode()
        assert handler.headers.get("Authorization") == expected
        path = urllib.parse.unquote(parsed.path[4:]).rstrip("/") or "/"
        assert path.startswith("/") and all(p not in (".", "..") for p in path.split("/"))
        def reply(status, data=b"", mime="application/xml"):
            handler.send(status, data, {"Content-Type": mime})
            return True
        method = handler.command
        if method == "PROPFIND":
            if path not in tree: return reply(404)
            keys = [path]
            if handler.headers.get("Depth") == "1":
                keys += [key for key in list(tree) if key != path and posixpath.dirname(key) == path]
            entries = []
            for key in keys:
                node = tree[key]
                href = "/dav"+key+("/" if node["directory"] and key != "/" else "")
                props = "<d:collection/>" if node["directory"] else ""
                entries.append("<d:response><d:href>"+html.escape(urllib.parse.quote(href, safe="/"))+"</d:href>"
                    "<d:propstat><d:prop><d:displayname>"+html.escape(key.rsplit("/", 1)[1] or "/")+
                     "</d:displayname><d:resourcetype>"+props+"</d:resourcetype><d:getlastmodified>Tue, 14 Nov 2023 22:13:20 GMT</d:getlastmodified><d:creationdate>2023-11-14T22:13:20Z</d:creationdate><d:getcontentlength>"+
                    str(len(node["data"]))+"</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
            return reply(207, ('<d:multistatus xmlns:d="DAV:">'+''.join(entries)+'</d:multistatus>').encode())
        if method == "GET":
            if path not in tree or tree[path]["directory"]: return reply(404)
            counts["reads"] += 1
            return reply(200, tree[path]["data"], "application/octet-stream")
        if method == "MKCOL":
            if path in tree: return reply(405)
            if posixpath.dirname(path) not in tree: return reply(409)
            tree[path] = dict(directory=True, data=b"")
            counts["mutations"] += 1
            return reply(201)
        if method == "PUT":
            parent = tree.get(posixpath.dirname(path))
            if parent is None or not parent["directory"] or tree.get(path, {}).get("directory"): return reply(409)
            assert len(body) <= 4*1024*1024
            counts["writes"] += 1
            counts["mutations"] += 1
            tree[path] = dict(directory=False, data=body)
            if state["mode"] == "fail-location-write" and path.endswith(".location"): return reply(500)
            if state["mode"] == "fail-commit-write" and path.endswith(".commit"): return reply(500)
            return reply(201)
        if method == "DELETE":
            if path not in tree: return reply(404)
            assert path != "/"
            for key in list(tree):
                if key == path or key.startswith(path+"/"): del tree[key]
            counts["mutations"] += 1
            return reply(204)
        if method in ("COPY", "MOVE"):
            destination = urllib.parse.urlsplit(handler.headers["Destination"])
            assert destination.netloc == urllib.parse.urlsplit(base).netloc and destination.path.startswith("/dav/")
            target = urllib.parse.unquote(destination.path[4:]).rstrip("/") or "/"
            if path not in tree: return reply(404)
            if target in tree and handler.headers.get("Overwrite") == "F": return reply(412)
            if posixpath.dirname(target) not in tree: return reply(409)
            for key in list(tree):
                if key == target or key.startswith(target+"/"): del tree[key]
            for key, node in list(tree.items()):
                if key == path or key.startswith(path+"/"):
                    tree[target+key[len(path):]] = copy.deepcopy(node)
                    if method == "MOVE": del tree[key]
            counts["mutations"] += 1
            return reply(201)
        return reply(405)
    with account_peer(extra=dav) as (base, state, release):
        yield base+"/dav/", state, tree, counts
