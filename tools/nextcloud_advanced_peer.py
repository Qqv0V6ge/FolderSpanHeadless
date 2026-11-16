"""Synthetic Nextcloud history/OCS grants layered over the ordinary DAV peer."""
import base64
import contextlib
import datetime
import html
import urllib.parse
from nextcloud_peer import peer as dav_peer

HISTORY = {"1577836801": b"previous version\n", "1577836802": bytes(range(256)) * 1024}
FILE = "/selected/中文 &.txt"

@contextlib.contextmanager
def peer():
    grants = {}
    counter = [7000]
    stats = {"restores": 0, "creates": 0, "deletes": 0, "zoneReads": 0}
    def advanced(h, parsed, body, state, base, tree, counts):
        versions = "/nc/remote.php/dav/versions/alice-uid/versions/" + tree[FILE]["id"]
        shares = "/nc/ocs/v2.php/apps/files_sharing/api/v1/shares"
        capabilities = "/nc/ocs/v2.php/cloud/capabilities"
        if not (parsed.path.startswith(versions) or parsed.path.startswith(shares) or parsed.path == capabilities):
            return False
        assert h.headers.get("Authorization") == "Basic " + base64.b64encode(b"alice@example.test:private-app-password").decode()
        assert h.headers.get("OCS-APIRequest") == "true" or h.command == "GET" and parsed.path.startswith(versions)
        def send(code, value=b"", headers=None):
            h.send(code, value, headers)
            return True
        def ocs(data, status=100):
            return send(200, {"ocs": {"meta": {"statuscode": status}, "data": data}})
        if parsed.path == capabilities:
            stats["zoneReads"] += 1
            return ocs({"capabilities": {"core": {"user": {"timezone": state.get("timezone", "Asia/Shanghai")}}}})
        if parsed.path.startswith(versions):
            if state.get("versionsStatus"):
                return send(state["versionsStatus"], b"")
            revision = parsed.path[len(versions):].strip("/")
            if h.command == "PROPFIND":
                if revision and revision not in HISTORY:
                    return send(404)
                entries = []
                if not revision:
                    entries.append(f"<d:response><d:href>{versions}/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
                if h.headers.get("Depth") == "1" or revision:
                    for key, data in HISTORY.items():
                        if revision and key != revision:
                            continue
                        entries.append(f"<d:response><d:href>{versions}/{key}</d:href><d:propstat><d:prop><d:getcontentlength>{len(data)}</d:getcontentlength></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>")
                if state["mode"] == "duplicate-history" and len(entries) > 1:
                    entries.append(entries[-1])
                return send(207, ('<d:multistatus xmlns:d="DAV:">' + "".join(entries) + "</d:multistatus>").encode(), {"Content-Type": "application/xml"})
            if revision not in HISTORY:
                return send(404)
            if h.command == "GET":
                counts["reads"] += 1
                if state["mode"] == "version-redirect":
                    return send(302, b"", {"Location": base + "/forbidden"})
                return send(200, HISTORY[revision], {"Content-Type": "application/octet-stream"})
            if h.command == "MOVE":
                target = base + "/nc/remote.php/dav/versions/alice-uid/restore/" + tree[FILE]["id"]
                assert h.headers["Destination"] == target
                stats["restores"] += 1
                tree[FILE]["data"] = HISTORY[revision]
                return send(500 if state["mode"] == "restore-failed" else 201)
            return send(405)
        if state.get("sharesStatus"):
            return send(state["sharesStatus"])
        key = parsed.path[len(shares):].strip("/")
        if h.command == "GET":
            if key:
                return ocs(grants[key]) if key in grants else send(404)
            query = urllib.parse.parse_qs(parsed.query)
            assert query["path"] == [FILE] or query["path"] == ["/selected/paged"]
            selected = query["path"][0]
            return ocs([g for g in grants.values() if g["path"] == selected] + [{"share_type": 9}])
        if h.command == "POST":
            assert not key and h.headers["Content-Type"].startswith("application/x-www-form-urlencoded")
            form = {k: v[0] for k,v in urllib.parse.parse_qs(body.decode()).items()}
            assert form["sendMail"] == "false" and form["path"] == FILE
            counter[0] += 1
            key = str(counter[0])
            value = {"id": key, "path": FILE, "share_type": int(form["shareType"]),
                     "permissions": int(form["permissions"]), "uid_owner": "alice-uid",
                     "uid_initiator": "alice-uid", "url": base + "/public/" + key}
            if "shareWith" in form:
                value["share_with"] = form["shareWith"]
            if "expireDate" in form:
                datetime.date.fromisoformat(form["expireDate"])
                value["expiration"] = form["expireDate"] + " 23:59:59"
            grants[key] = value.copy()
            stats["creates"] += 1
            if state["mode"] == "bad-share-role":
                value["permissions"] = 31
            if state["mode"] == "unknown-share-id":
                value["id"] = "?"
            if state["mode"] == "bad-share-expiry":
                value["expiration"] = None
            if state["mode"] == "bad-share-path":
                value["path"] = "/outside"
            return ocs(value)
        if h.command == "DELETE":
            assert key and key in grants
            stats["deletes"] += 1
            if state["mode"] == "share-delete-failed":
                return send(500)
            del grants[key]
            return ocs([])
        return send(405)
    with dav_peer(extra=advanced) as (base, state, release, tree, counts):
        yield base, state, release, tree, counts, grants, stats
