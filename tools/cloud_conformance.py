"""Provider contracts shared by the pinned JVM and Rust using test-only transport injection."""
import base64
import json
import os
from pathlib import Path
import select
import subprocess
import time
from cloud_peer import cloud_peer

class Bridge:
    def __init__(self, command, root, log, env=None):
        self.command, self.root, self.environment = command, root, env
        self.log = Path(log)
        self.error = self.log.open("wb")
        self.process = subprocess.Popen(command, cwd=root, env=env, stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=self.error, bufsize=0)
        self.buffer = b""
    def call(self, op, status=200, **value):
        self.process.stdin.write((json.dumps({"op": op, **value}, separators=(",", ":"))+"\n").encode())
        self.process.stdin.flush()
        deadline = time.monotonic()+25
        while True:
            while b"\n" not in self.buffer:
                remaining = deadline-time.monotonic()
                if remaining <= 0 or not select.select([self.process.stdout], [], [], remaining)[0]:
                    raise TimeoutError("provider contract response timed out; inspect "+str(self.log))
                part = os.read(self.process.stdout.fileno(), 65536)
                if not part:
                    raise RuntimeError("provider contract bridge exited; inspect "+str(self.log))
                self.buffer += part
            line, self.buffer = self.buffer.split(b"\n", 1)
            if not line.startswith(b"@CLOUD@"): continue
            result = json.loads(line[len(b"@CLOUD@"):])
            if result["status"] != status:
                summary = dict(result)
                value = json.dumps(summary.get("value"))
                if len(value) > 512: summary["value"] = f"<{len(value)} response characters>"
                raise AssertionError((op, status, summary))
            return result.get("value")
    def restart(self):
        command, root, log, env = self.command, self.root, self.log, self.environment
        self.close()
        self.__init__(command, root, log, env)

    def close(self):
        if self.process.poll() is None:
            try:
                self.process.stdin.write(b'{"op":"quit"}\n')
                self.process.stdin.close()
                self.process.wait(timeout=5)
            except (BrokenPipeError, subprocess.TimeoutExpired):
                self.process.kill()
                self.process.wait()
        self.error.close()

def cloud(bridge, protocol):
    with cloud_peer() as (base, state):
        prefix = "id:" if protocol == "Dropbox" else ""
        config = {"protocol": protocol, "host": "https://unused.example.test", "username": "", "password": "",
                  "extras": {"cloud": {"accountId": "official_fixture_account_123456", "rootId": prefix+"R" if prefix else "root",
                                       "connectionId": "fixture"}}}
        def init():
            bridge.call("init", base=base, config=config)
        def path(value, identifier=None, parent=None):
            selected = {"path": value}
            if identifier is not None:
                selected["reference"] = {"id": prefix+identifier}
                if parent is not None: selected["reference"]["parentId"] = prefix+parent
            return selected
        def blob(data): return base64.b64encode(data).decode()
        def calls(name):
            return sum(call["path"].endswith(name) for call in state.calls)
        init()
        entries = bridge.call("list", path=path("/"))
        assert [e["reference"]["id"] for e in entries if e["name"] == "same.txt"] == [prefix+"A", prefix+"B"]
        for entry in entries:
            assert set(entry["reference"]) == {"id", "parentId", "ancestorId", "ancestorPath", "content"}
        bridge.call("stat", status=409, path=path("/same.txt"))
        assert bridge.call("stat", path=path("/stale-label", "B", "R"))["name"] == "same.txt"
        assert base64.b64decode(bridge.call("download", path=path("/stale-label", "B", "R"), size=7)) == b"payload"
        bridge.call("stat", status=409, path=path("/outside", "O"))
        destination = {"path": "/target/new.txt", "reference": {"ancestorId": prefix+"P", "ancestorPath": "/target"}}
        bridge.call("move", path=path("/source/old.txt", "F", "S"), destination=destination)
        assert bridge.call("stat", path=path("/target/new.txt", "F", "P"))["name"] == "new.txt"
        bridge.call("move", status=400, path=path("/target/new.txt", "F", "P"), destination=destination)
        data = bytes(n % 251 for n in range(300001))
        target = "/新 😀 .bin "
        bridge.call("upload", path=path(target), bytes=blob(data))
        entry = next(e for e in bridge.call("list", path=path("/")) if e["name"] == target[1:])
        exact = {"path": target, "reference": entry["reference"]}
        assert base64.b64decode(bridge.call("download", path=exact, size=len(data))) == data
        bridge.call("rename", path=exact, destination="/尾部 .txt ")
        exact["path"] = "/尾部 .txt "
        bridge.call("upload", path=exact, bytes=blob(b"replacement"))
        assert base64.b64decode(bridge.call("download", path=exact, size=11)) == b"replacement"
        bridge.call("delete", path=exact, directory=False)
        bridge.call("mkdir", path=path("/folder"))
        bridge.call("mkdir", path=path("/folder"))
        bridge.call("delete", path=path("/folder"), directory=True)
        bridge.call("create", path=path("/zero"))
        assert bridge.call("stat", path=path("/zero"))["size"] == 0

        session = bridge.call("upload-start", path=path("/resume.bin"), size=524289)
        assert not any(word in json.dumps(session) for word in ("private-", "upload_id", "secret", "binding"))
        handle = session["handle"]
        bridge.call("upload-chunk", status=400, handle=handle, offset=1, bytes=blob(b"x"))
        session = bridge.call("upload-chunk", handle=handle, offset=0, bytes=blob(b"3"*262144))
        assert session["confirmedOffset"] == 262144
        session = bridge.call("upload-query", handle=handle)
        assert session["confirmedOffset"] == 262144
        if protocol == "GoogleDrive":
            assert bridge.call("upload-finish", handle=handle)["status"] == "UPLOADING"
        else: bridge.call("upload-finish", status=400, handle=handle)

        owner = bridge.call("owner")
        reference = {"sessionId": "12345678-1234-1234-1234-123456789abc", "ownerRuntimeId": owner,
                     "connectionId": "network:"+protocol+":fixture", "source": {},
                     "target": {"path": "/resume.bin"}, "sourceVersion": "size-time", "confirmedOffset": 262144}
        bridge.call("persistence-save", taskKey=17, reference=reference, handle=handle)
        bridge.call("persistence-load", status=409, taskKey=18, reference=reference)
        bridge.call("persistence-load", status=409, taskKey=17, reference={**reference, "sourceVersion": "changed"})
        bridge.call("persistence-save", status=400, taskKey=17, reference={**reference, "confirmedOffset": 1}, handle=handle)
        session = bridge.call("persistence-load", taskKey=17, reference=reference)
        handle = session["handle"]
        assert session["confirmedOffset"] == 262144
        bridge.restart()
        init()
        session = bridge.call("persistence-load", taskKey=17, reference=reference)
        handle = session["handle"]
        assert session["confirmedOffset"] == 262144

        state.mode = "final-failure"
        session = bridge.call("upload-chunk", handle=handle, offset=262144, bytes=blob(b"7"*262145))
        if protocol == "Dropbox": session = bridge.call("upload-finish", handle=handle)
        assert session["status"] == "UNCERTAIN"
        before = len(state.calls)
        state.mode = ""
        session = bridge.call("upload-query", handle=handle)
        assert len(state.calls) == before+1
        if protocol == "GoogleDrive":
            assert session["status"] == "COMPLETED" and session["confirmedOffset"] == 524289
            assert bridge.call("upload-finish", handle=handle)["status"] == "COMPLETED"
        else:
            assert session["status"] == "UNCERTAIN"
            bridge.call("upload-finish", status=400, handle=handle)
        bridge.call("persistence-delete", taskKey=17, reference=reference)
        assert bridge.call("persistence-load", taskKey=17, reference=reference) is None
        cancel = bridge.call("upload-start", path=path("/cancel"), size=10)
        assert bridge.call("upload-cancel", handle=cancel["handle"])["status"] == "CANCELLED"
        bridge.call("upload-query", status=400, handle=cancel["handle"])

        state.mode = "cursor-cycle"
        bridge.call("list", status=409, path=path("/"))
        state.mode = "duplicate-id"
        bridge.call("list", status=409, path=path("/"))
        state.mode = "read-retry"
        state.retry_seen = 0
        bridge.call("stat", status=500 if protocol == "GoogleDrive" else 200, path=path("/same.txt", "B"))
        if protocol == "GoogleDrive":
            state.mode = "cdn"
            assert base64.b64decode(bridge.call("download", path=path("/same.txt", "B"), size=7)) == b"payload"
            state.mode = "evil-redirect"
            bridge.call("download", status=409, path=path("/same.txt", "B"), size=7)
        state.mode = ""
        versions(bridge, protocol, state)
        shares(bridge, protocol, state)
        if protocol == "Dropbox":
            assert bridge.call("manifest") is False
            for mode in ("manifest-present","manifest-empty","manifest-retry"):
                state.mode = mode
                state.retry_seen = 0
                assert bridge.call("manifest") is True
            for mode, status in (("manifest-invalid-revision",400),("manifest-oversized",409),("manifest-permission",500)):
                state.mode = mode
                bridge.call("manifest",status=status)
            state.mode = ""
        assert not state.failures, state.failures

def versions(bridge, protocol, state):
    prefix = "id:" if protocol == "Dropbox" else ""
    path = {"path": "/same.txt", "reference": {"id": prefix+"B", "parentId": prefix+"R"}}
    page = bridge.call("versions", path=path)
    assert len(page["entries"]) == 1 and page["nextCursor"] is not None
    version = page["entries"][0]
    assert version["size"] == 8 and version["file"]["reference"]["id"] == prefix+"B"
    assert json.loads(version["connectionBinding"]) == [
        protocol, "official_fixture_account_123456", "fixture", prefix+"R" if prefix else "root", ""]
    second = bridge.call("versions", path=path, cursor=page["nextCursor"])
    assert len(second["entries"]) == 1 and second["nextCursor"] is None
    bridge.call("versions", status=400, path=path, cursor="")
    directory = {"path": "/target", "reference": {"id": prefix+"P"}}
    bridge.call("versions", status=400 if protocol == "GoogleDrive" else 500, path=directory)
    bridge.call("version-read", status=400, version={**version, "connectionBinding": "other"})
    bridge.call("version-restore", status=400, version=version, confirmed=False)
    forged = {**version, "file": {"path": "/outside", "reference": {"id": prefix+"O"}}}
    bridge.call("version-read", status=409, version=forged)
    if protocol == "GoogleDrive":
        bridge.call("version-read", status=409, version=version)
    else:
        assert base64.b64decode(bridge.call("version-read", version=version)) == b"previous"
    restored = bridge.call("version-restore", version=version, confirmed=True)
    assert restored["reference"]["id"] == prefix+"B" and restored["size"] == 8
    assert base64.b64decode(bridge.call("version-read", version=version)) == b"previous"
    assert base64.b64decode(bridge.call("download", path=path, size=8)) == b"previous"
    state.mode = "restore-wrong-checksum"
    bridge.call("version-restore", status=409, version=version, confirmed=True)
    state.mode = ""

def shares(bridge, protocol, state):
    prefix = "id:" if protocol == "Dropbox" else ""
    path = {"path": "/same.txt", "reference": {"id": prefix+"B", "parentId": prefix+"R"}}
    role = "reader" if protocol == "GoogleDrive" else "viewer"
    def listing():
        entries, cursor, seen = [], None, set()
        for _ in range(100):
            page = bridge.call("shares", path=path, **({"cursor": cursor} if cursor is not None else {}))
            entries += page["entries"]
            cursor = page["nextCursor"]
            if cursor is None: return entries
            assert cursor not in seen
            seen.add(cursor)
        raise AssertionError("share cursor limit")
    def create(request, status=200, confirmed=True):
        return bridge.call("share-create", status=status, path=path, request=request, confirmed=confirmed)
    def revoke(share, status=200):
        return bridge.call("share-revoke", status=status, share=share)
    owner = next(s for s in listing() if s["role"] == "owner")
    assert owner["canRevoke"] is False
    revoke(owner, 400)
    request = {"kind": "LINK", "role": role}
    create(request, 400, False)
    create({**request, "role": "owner"}, 400)
    expiry = int(time.time()*1000)+120000
    if protocol == "GoogleDrive": create({**request, "expiresAt": expiry}, 400)
    link = create(request if protocol == "GoogleDrive" else {**request, "expiresAt": expiry})
    assert link["kind"] == "LINK" and link["role"] == role and link["url"]
    revoke({**link, "connectionBinding": "other"}, 400)
    revoke({**link, "canRevoke": False}, 400)
    revoke({**link, "role": "owner"}, 400)
    assert any(s["id"] == link["id"] and s["kind"] == "LINK" for s in listing())
    revoke(link)
    invite_request = {"kind": "INVITATION", "role": "writer" if protocol == "GoogleDrive" else "viewer",
                      "recipient": "Guest@Example.test"}
    if protocol == "GoogleDrive": invite_request["expiresAt"] = expiry
    invitation = create(invite_request)
    assert invitation["kind"] == "INVITATION" and invitation["recipient"].lower() == "guest@example.test"
    create({**invite_request, "recipient": "guest@example.test"}, 400)
    revoke(invitation)
    before = len(state.share_deletes)
    state.mode = "share-wrong-role"
    create(request, 409)
    assert len(state.share_deletes) == before+1
    state.mode = ""
    assert not any(s["kind"] == "LINK" for s in listing())
    if protocol == "GoogleDrive":
        before = len(state.share_deletes)
        state.mode = "share-existing-id"
        create(request, 409)
        assert len(state.share_deletes) == before
        state.mode = ""
        assert any(s["id"] == "owner" and s["role"] == "owner" for s in listing())
    before = len(state.share_deletes)
    state.mode = "share-unknown-identity"
    create(request, 400)
    assert len(state.share_deletes) == before
    state.mode = ""
    for share in listing():
        if share["kind"] == "LINK": revoke(share)
    state.mode = "share-rollback-failed"
    create(request, 409)
    state.mode = ""
    for share in listing():
        if share["kind"] == "LINK": revoke(share)
    link = create(request)
    before = len(state.share_deletes)
    state.mode = "share-still-visible"
    revoke(link, 409)
    assert len(state.share_deletes) == before+1
    state.mode = ""
    revoke(link)
    state.mode = "share-permission-denied"
    bridge.call("shares", status=500, path=path)
    state.mode = ""
