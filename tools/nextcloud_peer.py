"""Nextcloud DAV tree layered onto the account peer, with stable IDs and fault modes."""
import argparse
import contextlib
import copy
import html
import json
import posixpath
import urllib.parse
from storage_peer import peer as accounts_peer

DATA = bytes(range(256)) * 8192 + b"tail"

@contextlib.contextmanager
def peer(extra=None):
    tree = {}
    counter = [1000]
    counts = {"writes": 0, "reads": 0, "mutations": 0}
    def node(directory=False, data=b""):
        counter[0] += 1
        return {"id": str(counter[0]), "directory": directory, "data": data}
    tree["/"] = node(True)
    tree["/empty"] = node(True)
    tree["/selected"] = node(True)
    tree["/selected/中文 &.txt"] = node(data=DATA)
    tree["/selected/.hidden"] = node(data=b"x")
    tree["/selected/paged"] = node(True)
    tree["/selected/space "] = node(data=b"literal")
    tree["/selected/space"] = node(data=b"alias")
    for i in range(300):
        tree[f"/selected/paged/item{i:03}"] = node()
    def dav(handler, parsed, body, state, base):
        if parsed.path == "/control/tree":
            return handler.send(200, {"nodes": {key: {k:v for k,v in value.items() if k != "data"} for key,value in tree.items()}, **counts}) or True
        if extra is not None and extra(handler, parsed, body, state, base, tree, counts):
            return True
        prefix = "/nc/remote.php/dav/files/alice-uid"
        if not parsed.path.startswith(prefix):
            return False
        import base64
        assert handler.headers.get("Authorization") == "Basic " + base64.b64encode(b"alice@example.test:private-app-password").decode()
        path = urllib.parse.unquote(parsed.path[len(prefix):]).rstrip("/") or "/"
        assert path.startswith("/") and all(part not in [".", ".."] for part in path.split("/"))
        mode = state["mode"]
        def response(code, data=b"", content_type="application/xml"):
            handler.send(code, data, {"Content-Type": content_type})
            return True
        def properties(key):
            item = tree[key]
            href = prefix + key + ("/" if item["directory"] and key != "/" else "")
            href = urllib.parse.quote(href, safe="/&")
            identifier = item["id"]
            if mode == "changed-id":
                identifier = str(int(identifier) + 99999)
            if mode == "bad-id":
                identifier = "invalid"
            props = "<d:collection/>" if item["directory"] else ""
            name = key.rsplit("/", 1)[1] or "/"
            return (f"<d:response><d:href>{html.escape(href)}</d:href>"
                    "<d:propstat><d:prop><oc:fileid>999999</oc:fileid></d:prop><d:status>HTTP/1.1 404 Not Found</d:status></d:propstat>"
                    f"<d:propstat><d:prop><oc:fileid>{identifier}</oc:fileid><oc:permissions>{state.get('permissions', 'RW')}</oc:permissions>"
                    f"<d:displayname>{html.escape(name)}</d:displayname><d:resourcetype>{props}</d:resourcetype>"
                    f"<d:getcontentlength>{len(item['data'])}</d:getcontentlength>"
                    "<d:getlastmodified>Wed, 01 Jan 2020 00:00:00 GMT</d:getlastmodified>"
                    "</d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
        method = handler.command
        if method == "PROPFIND":
            assert handler.headers.get("OCS-APIRequest") == "true" or "<oc:fileid" not in body.decode()
            if path not in tree:
                return response(404)
            keys = [path]
            if handler.headers.get("Depth") == "1":
                keys += [key for key in tree if key != path and posixpath.dirname(key) == path]
            result = ('<d:multistatus xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns">' +
                      "".join(properties(key) for key in keys) + "</d:multistatus>").encode()
            if mode == "dtd":
                result = b'<!DOCTYPE d:multistatus [<!ENTITY secret "unsafe">]>' + result
            return response(207, result)
        if method == "GET":
            if path not in tree or tree[path]["directory"]:
                return response(404)
            counts["reads"] += 1
            return response(200, tree[path]["data"], "application/octet-stream")
        if method == "PUT":
            if posixpath.dirname(path) not in tree or tree.get(path, {}).get("directory"):
                return response(409)
            item = tree.get(path, node())
            item["data"] = body
            tree[path] = item
            counts["writes"] += 1
            counts["mutations"] += 1
            if mode == "write-failed":
                return response(500)
            return response(201)
        if method == "MKCOL":
            if path in tree:
                return response(405)
            if posixpath.dirname(path) not in tree:
                return response(409)
            tree[path] = node(True)
            counts["mutations"] += 1
            return response(201)
        if method == "DELETE":
            if path not in tree:
                return response(404)
            assert path != "/"
            for key in list(tree):
                if key == path or key.startswith(path + "/"):
                    del tree[key]
            counts["mutations"] += 1
            return response(204)
        if method in ["COPY", "MOVE"]:
            destination = urllib.parse.urlsplit(handler.headers["Destination"])
            assert destination.netloc == urllib.parse.urlsplit(base).netloc and destination.path.startswith(prefix)
            to = urllib.parse.unquote(destination.path[len(prefix):]).rstrip("/") or "/"
            if path not in tree:
                return response(404)
            if to in tree and handler.headers.get("Overwrite") == "F":
                return response(412)
            if posixpath.dirname(to) not in tree:
                return response(409)
            for key in list(tree):
                if key == to or key.startswith(to + "/"):
                    del tree[key]
            for key in list(tree):
                if key == path or key.startswith(path + "/"):
                    value = copy.deepcopy(tree[key])
                    if method == "COPY":
                        value["id"] = node()["id"]
                    tree[to + key[len(path):]] = value
                    if method == "MOVE":
                        del tree[key]
            counts["mutations"] += 1
            return response(201)
        return response(405)
    with accounts_peer(extra=dav) as (base, state, release):
        yield base, state, release, tree, counts

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    with peer() as (base, _, _, _, _):
        print(json.dumps({"base": base}), flush=True)
        input()
