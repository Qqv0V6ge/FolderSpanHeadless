"""Shared OAuth wire checks. Both hosts use their distribution broker installation hook."""
import json
import time

def oauth(base, secret, runtime_type, state):
    runtime = runtime_type(base, secret)
    handles, accounts = set(), set()
    def call(op, value=None, status=200):
        return runtime.command("POST", "/storage/" + op, value or {}, status=status)
    def listing():
        result = runtime.command("GET", "/storage/accounts")
        assert "private-" not in json.dumps(result)
        return result
    def start(protocol="GoogleDrive", replace=None, sharing=False):
        request = {"protocol": protocol}
        if replace is not None: request["replaceAccountId"] = replace
        if sharing: request["permissions"] = ["SHARING"]
        result = call("start", request)
        assert result["userCode"] == "ABCD" and "private-" not in json.dumps(result)
        assert result.get("acceptedPermissions", []) == (["SHARING"] if sharing else [])
        handles.add(result["handle"])
        return result["handle"]
    def authorize(protocol="GoogleDrive", replace=None, sharing=False):
        handle = start(protocol, replace, sharing)
        result = call("poll", {"handle": handle})
        assert result["status"] == "pending" and result.get("account") is None
        result = call("poll", {"handle": handle})
        assert result["status"] == "authorized" and "private-" not in json.dumps(result)
        handles.remove(handle)
        account = result["account"]
        accounts.add(account["id"])
        assert account["kind"] == protocol and account["label"] == "Alice"
        assert not account.get("needsAuthorization", False)
        call("poll", {"handle": handle}, status=400)
        return account
    def wait_count(key, target):
        deadline = time.monotonic() + 4
        while state[key] < target and time.monotonic() < deadline:
            time.sleep(.01)
        assert state[key] == target, (key, state[key], target)
    original = {a["id"] for a in listing()}
    try:
        call("start", {"protocol": "GoogleDrive", "permissions": ["SHARING"]}, status=400)
        google = authorize()
        dropbox = authorize("Dropbox")
        authorize("Dropbox", dropbox["id"], True)
        for mode in ("missing-scopes", "other-account"):
            state["mode"] = mode
            handle = start("GoogleDrive", google["id"], True)
            assert call("poll", {"handle": handle})["status"] == "pending"
            before = state["revokes"]
            call("poll", {"handle": handle}, status=409)
            wait_count("revokes", before+1)
            before = state["cancels"]
            call("cancel", {"handle": handle})
            handles.remove(handle)
            wait_count("cancels", before+1)
        assert state["forgets"] == 2
        state["mode"] = ""
        assert authorize("GoogleDrive", google["id"], True)["id"] == google["id"]
        handle = start("Dropbox")
        other = runtime_type(base, secret)
        try:
            other.command("POST", "/storage/poll", {"handle": handle}, status=400)
        finally:
            other.close()
        before = state["cancels"]
        call("cancel", {"handle": handle})
        handles.remove(handle)
        wait_count("cancels", before+1)
        state["mode"] = "denied"
        handle = start()
        before = state["cancels"]
        assert call("poll", {"handle": handle})["status"] == "denied"
        handles.remove(handle)
        wait_count("cancels", before+1)
        state["mode"] = ""
        for _ in range(32): start()
        before = state["cancels"]
        starts = state["starts"]
        call("start", {"protocol": "Dropbox"}, status=409)
        # JVM checks capacity after start and cancels the returned ticket; Rust reserves it first.
        extra = state["starts"] - starts
        assert extra in (0, 1)
        for handle in list(handles):
            call("cancel", {"handle": handle})
            handles.remove(handle)
        wait_count("cancels", before+32+extra)
        state["mode"] = "revoke-failed"
        before = state["revokes"]
        call("remove", {"id": google["id"]}, status=409)
        accounts.remove(google["id"])
        wait_count("revokes", before+1)
        assert all(a["id"] != google["id"] for a in listing())
        state["mode"] = ""
        call("remove", {"id": dropbox["id"]})
        accounts.remove(dropbox["id"])
        assert {a["id"] for a in listing()} == original
        assert not state["failures"], state["failures"]
    finally:
        state["mode"] = ""
        for handle in handles:
            runtime.command("DELETE", "/resources?handle=" + handle)
        for account in accounts:
            call("remove", {"id": account})
        runtime.close()
