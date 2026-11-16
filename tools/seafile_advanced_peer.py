"""Independent Seafile native history/grant model layered onto the file/account peer."""
import contextlib
import json
import urllib.parse
from seafile_peer import peer as files_peer
from storage_peer import LIB_A

FILE = "/selected/中文 file "
DIRECTORY = "/selected/empty"
OLD = "/selected/older name"
A, B = "a" * 40, "b" * 40
FA, FB = "1" * 40, "2" * 40
VERSIONS = {A: b"previous contents\n", B: bytes(range(256)) * 1024}

@contextlib.contextmanager
def peer():
    grants, invitations = {}, {}
    counts = {"restores":0, "creates":0, "deletes":0, "invites":0, "invitationDeletes":0}
    counter = [8000]
    restored = ["f" * 40]
    def advanced(h, parsed, body, state, base, tree, ordinary, transfer):
        repo = "/sf/api2/repos/" + LIB_A + "/"
        api = "/sf/api/v2.1/repos/" + LIB_A + "/file/"
        links = "/sf/api/v2.1/share-links/"
        known = parsed.path == repo or parsed.path.startswith(links) or parsed.path in [
            api+"history/", api, repo+"file/revision/",
            repo+"file/detail/", repo+"dir/shared_items/"]
        # The ordinary file mutation URL is shared by native reversion.
        revert = parsed.path == api and h.command == "POST"
        if not known and not revert:
            return False
        if parsed.path == api and not revert:
            return False
        assert h.headers.get("Authorization") == "Bearer private-seafile"
        query = urllib.parse.parse_qs(parsed.query)
        def send(code, value=None):
            h.send(code, {} if value is None else value)
            return True
        if parsed.path == repo:
            assert h.command == "GET"
            return send(200, {"permission":state.get("permission","rw")})
        if parsed.path == api+"history/":
            if state.get("historyStatus"):
                return send(state["historyStatus"])
            assert h.command == "GET" and query["limit"] == ["50"]
            commit = query.get("commit_id",[None])[0]
            assert query["path"] == [FILE if commit is None else OLD]
            key, identity, historical = (A, FA, FILE) if commit is None else (B, FB, OLD)
            assert commit in [None, B]
            item = {"commit_id":key,"rev_file_id":identity,"path":historical,
                    "size":len(VERSIONS[key]),"ctime":"2020-01-01T00:00:00Z"}
            if commit is None:
                item["rev_renamed_old_path"] = OLD
            if state["mode"] == "history-escape":
                item["path"] = "/outside"
            if state["mode"] == "history-bad-id":
                item["rev_file_id"] = "bad"
            values = [item]
            if state["mode"] == "history-duplicate":
                values.append(item.copy())
            if state["mode"] == "history-oversize":
                values = [{**item,"commit_id":f"{i:040x}"} for i in range(51)]
            return send(200, {"data":values,"next_start_commit":B if commit is None else False})
        if parsed.path == repo+"file/revision/":
            assert h.command == "GET"
            key = query["commit_id"][0]
            assert key in VERSIONS and query["p"] == [FILE if key == A else OLD]
            tree["/history/"+key] = VERSIONS[key]
            return send(200, transfer("/history/"+key))
        if parsed.path == api and h.command == "POST":
            form = urllib.parse.parse_qs(body.decode())
            assert form["operation"] == ["revert"] and query["p"] == [FILE]
            key = form["commit_id"][0]
            assert key == A
            counts["restores"] += 1
            tree[FILE] = VERSIONS[key]
            restored[0] = FA
            return send(500 if state["mode"] == "restore-failed" else 200)
        if parsed.path == repo+"file/detail/":
            assert h.command == "GET" and query["p"] == [FILE]
            return send(200, {"id":FB if state["mode"] == "restore-wrong" else restored[0],"size":len(tree[FILE])})
        if parsed.path == repo+"dir/shared_items/":
            assert query["p"] == [DIRECTORY] and query["share_type"] == ["user"]
            if h.command == "GET":
                if state.get("invitationStatus"):
                    return send(state["invitationStatus"])
                return send(200,list(invitations.values()))
            if h.command == "PUT":
                form = {k:v[0] for k,v in urllib.parse.parse_qs(body.decode()).items()}
                assert form["share_type"] == "user" and form["username"] not in invitations
                recipient = form["username"]
                value = {"share_type":"user","user_info":{"name":recipient},"permission":form["permission"],"is_admin":False}
                invitations[recipient] = value.copy()
                counts["invites"] += 1
                if state["mode"] == "invitation-wrong-role":
                    value["is_admin"] = True
                if state["mode"] == "invitation-unknown":
                    value["user_info"] = {"name":"other"}
                return send(200, {"success":[value],"failed":[{"name":"other"}] if state["mode"] == "invitation-partial" else []})
            if h.command == "DELETE":
                recipient = query["username"][0]
                assert recipient in invitations
                counts["invitationDeletes"] += 1
                del invitations[recipient]
                return send(200)
            return send(405)
        if parsed.path.startswith(links):
            if state.get("linksStatus"):
                return send(state["linksStatus"])
            token = parsed.path[len(links):].strip("/")
            if h.command == "GET":
                if token:
                    return send(200,grants[token]) if token in grants else send(404)
                assert query["repo_id"] == [LIB_A] and query["per_page"] == ["100"]
                selected = query["path"][0]
                assert selected in [FILE,DIRECTORY]
                page = int(query["page"][0])
                values = [v for v in grants.values() if v["path"] == selected]
                if state.get("pagedLinks") and page == 1:
                    values = [{"repo_id":LIB_A,"path":selected,"token":f"page{i}","link":base+"/s/"+str(i),
                               "permissions":{"can_download":True,"can_edit":False,"can_upload":False}} for i in range(100)]
                elif page > 1:
                    values = []
                return send(200,values)
            if h.command == "POST":
                assert not token and h.headers["Content-Type"].startswith("application/json")
                value = json.loads(body)
                assert value["repo_id"] == LIB_A and value["path"] in [FILE,DIRECTORY]
                assert value["permissions"] == {"can_edit":False,"can_upload":False,"can_download":True}
                counter[0] += 1
                token = "pub"+str(counter[0])
                created = {"repo_id":LIB_A,"path":value["path"],"token":token,
                           "link":base+"/s/"+token,"permissions":value["permissions"],
                           "expire_date":value.get("expiration_time")}
                if state["mode"] == "link-wrong-role":
                    created["permissions"] = {**value["permissions"],"can_edit":True}
                if state["mode"] == "link-bad-expiry":
                    created["expire_date"] = None
                if state["mode"] == "link-wrong-path":
                    created["path"] = "/selected/other"
                grants[token] = created.copy()
                counts["creates"] += 1
                if state["mode"] == "link-unknown":
                    created["token"] = "bad/token"
                return send(500 if state["mode"] == "link-create-failed" else 200,created)
            if h.command == "DELETE":
                assert token in grants
                counts["deletes"] += 1
                if state.get("deleteStatus"):
                    return send(state["deleteStatus"])
                del grants[token]
                return send(200)
            return send(405)
        return False
    with files_peer(extra=advanced) as (base,state,release,tree,ordinary):
        yield base,state,release,tree,ordinary,grants,invitations,counts
