"""Shared ordinary-edition account authorization checks; no real account is used."""
import json
from storage_peer import peer, LIB_A, LIB_B

def storage(base, secret, runtime_type):
    with peer() as (server, state, _):
        runtime = runtime_type(base, secret)
        handles = set()
        accounts = set()
        try:
            def call(op, value=None, status=200):
                return runtime.command("POST", "/storage/" + op, value or {}, status=status)
            def listing():
                result = runtime.command("GET", "/storage/accounts")
                assert "private-" not in json.dumps(result)
                return result
            original = {a["id"] for a in listing()}
            def begin(replace=None):
                request = {"protocol": "Nextcloud", "server": server + "/nc"}
                if replace is not None:
                    request["replaceAccountId"] = replace
                result = call("start", request)
                assert result["loginUrl"] == server + "/nc/login/test"
                assert not result.get("userCode", "") and not result.get("acceptedPermissions", [])
                handles.add(result["handle"])
                assert "private-" not in json.dumps(result)
                return result["handle"]
            def authorize(handle):
                result = call("poll", {"handle": handle})
                assert result["status"] == "pending" and result.get("account") is None
                result = call("poll", {"handle": handle})
                assert result["status"] == "authorized" and "private-" not in json.dumps(result)
                handles.discard(handle)
                accounts.add(result["account"]["id"])
                return result["account"]
            for protocol in ["GoogleDrive", "Dropbox"]:
                call("start", {"protocol": protocol}, status=409)
            assert state["starts"] == 0
            for mode, status in [("other-origin", 400), ("other-path", 400), ("redirect", 500),
                                  ("oversize", 409), ("invalid-json", 409)]:
                state["mode"] = mode
                call("start", {"protocol": "Nextcloud", "server": server + "/nc"}, status=status)
                assert state["forbidden"] == 0
            state["mode"] = "normal"
            handle = begin()
            other = runtime_type(base, secret)
            try:
                other.command("POST", "/storage/poll", {"handle": handle}, status=400)
            finally:
                other.close()
            account = authorize(handle)
            assert account["kind"] == "Nextcloud" and account["username"] == "alice@example.test"
            assert account["label"] == "Alice" and account["server"] == server + "/nc"
            assert not account.get("needsAuthorization", False)
            call("poll", {"handle": handle}, status=400)
            handle = begin(account["id"])
            state["mode"] = "other-account"
            assert call("poll", {"handle": handle})["status"] == "pending"
            before = state["revokes"]
            call("poll", {"handle": handle}, status=409)
            assert state["revokes"] == before + 1
            assert next(a for a in listing() if a["id"] == account["id"])["label"] == "Alice"
            call("cancel", {"handle": handle})
            handles.discard(handle)
            state["mode"] = "normal"
            replacement = authorize(begin(account["id"]))
            assert replacement["id"] == account["id"]
            handle = begin()
            call("cancel", {"handle": handle})
            handles.discard(handle)
            call("poll", {"handle": handle}, status=400)
            before = state["revokes"]
            state["mode"] = "revoke-failed"
            accounts.discard(account["id"])
            call("remove", {"id": account["id"]}, status=409)
            assert state["revokes"] == before + 1 and not any(a["id"] == account["id"] for a in listing())
            state["mode"] = "normal"
            seafile = call("seafile", {"server": server + "/sf", "token": "private-seafile"})
            accounts.add(seafile["id"])
            assert "private-" not in json.dumps(seafile)
            libraries = call("libraries", {"id": seafile["id"]})
            assert [(lib["id"], lib.get("readOnly", False)) for lib in libraries] == [(LIB_A, False), (LIB_B, True)]
            call("seafile", {"server": server + "/repo", "token": "private-repo-rw",
                            "repoToken": True, "libraryId": "wrong"}, status=400)
            for token, read_only in [("private-repo-rw", False), ("private-repo-ro", True)]:
                repo = call("seafile", {"server": server + "/repo", "token": token, "repoToken": True})
                accounts.add(repo["id"])
                assert repo["libraryId"] == LIB_A and repo.get("readOnly", False) == read_only
                library = call("libraries", {"id": repo["id"]})
                assert len(library) == 1 and library[0]["id"] == LIB_A and library[0].get("readOnly", False) == read_only
            call("seafile", {"server": server + "/repo", "token": "private-repo-rw",
                            "repoToken": True, "replaceAccountId": seafile["id"]}, status=409)
            call("start", {"protocol": "Nextcloud", "server": server + "/nc", "permissions": ["SHARING"]}, status=400)
            runtime.command("POST", "/storage/start", body=b"{", status=409)
            for _ in range(32):
                begin()
            call("start", {"protocol": "Nextcloud", "server": server + "/nc"}, status=409)
            for handle in list(handles):
                call("cancel", {"handle": handle})
                handles.remove(handle)
            handle = begin()
            call("cancel", {"handle": handle})
            handles.discard(handle)
            for identifier in list(accounts):
                call("remove", {"id": identifier})
                accounts.remove(identifier)
            assert {a["id"] for a in listing()} == original
            assert not state["failures"] and not state["forbidden"], state
        finally:
            for handle in handles:
                runtime.command("DELETE", "/resources?handle=" + handle)
            for identifier in accounts:
                call("remove", {"id": identifier})
            runtime.close()
