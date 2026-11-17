"""Shared password-location initialization/ownership contract against pinned JVM and Rust."""
import argparse
import contextlib
import copy
import os
from pathlib import Path
import subprocess
import tempfile
from cloud_conformance import Bridge
from content_peer import content_peer

ROOT = Path(__file__).resolve().parent.parent

def config_for(base):
    return dict(protocol="WebDav", host=base, username="fixture", password="synthetic-password", pathSeparator="/",
                extras=dict(webdav=dict(authType="Basic"), cloud=dict(connectionId="content-fixture")))

def metadata_contract(bridges):
    password = "correct content password"
    with content_peer() as (base, state, tree, counts):
        config = config_for(base)
        first = bridges["jvm"]
        first.call("init", config=config)
        initial = first.call("inspect")
        assert initial == dict(available=True, writable=True, root=dict(path="/", reference=None), reference=None), initial
        reference = first.call("setup", password=password)
        assert reference["formatVersion"] == 1 and reference["enabled"]
        config["extras"]["contentEncryption"] = reference
        original = copy.deepcopy(tree)
        for name, bridge in bridges.items():
            bridge.call("init", config=config)
            inspected = bridge.call("inspect")
            assert inspected["reference"] == dict(reference, enabled=False), (name, inspected)
            assert inspected["root"] == reference["root"]
            if name != "jvm":
                assert bridge.call("status")["unlocked"] is False
                before = counts["writes"]
                assert bridge.call("setup", password=password) == reference
                assert counts["writes"] == before, "Existing initialization was overwritten"
            status = bridge.call("status")
            assert status == dict(scope='["password-location-v1","'+reference["vaultId"]+'"]',
                                  enabled=True, unlocked=True, backupVerified=False, available=True,
                                  hasKey=True, metadataProtectionAvailable=True), (name, status)
            bridge.call("enabled", enabled=True)
            bridge.call("lock")
            assert not bridge.call("status")["unlocked"]
            assert bridge.call("unlock", status=400, password="wrong") == "UnlockFailed"
            assert not bridge.call("status")["unlocked"]
            bridge.call("unlock", password=password)
            bridge.call("reset-context")
            assert bridge.call("status")["hasKey"] and not bridge.call("status")["unlocked"]
            bridge.call("unlock", password=password)
            readonly = copy.deepcopy(config)
            readonly["extras"]["cloud"]["readOnly"] = True
            bridge.call("init", config=readonly)
            assert not bridge.call("inspect")["writable"]
            assert bridge.call("setup", status=400, password=password) == "ReadOnly"
            assert bridge.call("enabled", status=400, enabled=True) == "ReadOnly"
            bridge.call("init", config=config)
            assert tree == original, "Metadata-only operations changed the remote location"
            print(name+": initialization, portable unlock, memory lock/context ownership and read-only contract passed", flush=True)
        assert not state["failures"], state["failures"]
    for name, bridge in bridges.items():
        with content_peer() as (base, state, tree, counts):
            config = config_for(base)
            bridge.call("init", config=config)
            state["mode"] = "fail-location-write"
            bridge.call("setup", status=500, password=password)
            before = copy.deepcopy(tree)
            assert counts["writes"] == 2 and sum(p.endswith(".location") for p in tree) == 1
            state["mode"] = "normal"
            # A failed final write has an observed descriptor; reconciling must not create a new identity.
            try:
                reference = bridge.call("setup", password=password)
            except BaseException:
                print(name, "diagnostic mode/counts/names:", state["mode"], counts,
                    [(p, len(v["data"]), v["data"][:8].hex()) for p,v in tree.items()], flush=True)
                raise
            assert tree == before
            config["extras"]["contentEncryption"] = reference
            bridge.call("init", config=config)
            assert bridge.call("status")["unlocked"]
            marker = "/.folderspan-vault/00000000-0000-4000-8000-000000000099.root"
            tree[marker] = dict(directory=False, data=b"preserve")
            assert bridge.call("inspect", status=400) == "InitializationConflict"
            assert tree[marker]["data"] == b"preserve"
            del tree[marker]
            descriptor = "/.folderspan-vault/"+reference["vaultId"]+".location"
            saved = tree.pop(descriptor)
            assert bridge.call("inspect", status=400) == "DamagedLocation"
            tree[descriptor] = saved
            assert bridge.call("inspect")["reference"]["vaultId"] == reference["vaultId"]
            assert not state["failures"], state["failures"]
            print(name+": uncertain initialization reconciliation and conflicting/missing material passed", flush=True)

def stage_contract(bridges):
    import base64
    import stat
    for name, bridge in bridges.items():
        path = bridge.call("stage", entryId="stage-fixture")
        metadata = bridge.call("private-metadata", path=path)
        assert metadata["path"] == path and metadata["size"] == 0
        assert metadata["protocol"] == "Local" and metadata["isHidden"]
        assert metadata["mineType"] == "application/octet-stream"
        assert stat.S_IMODE(Path(path).stat().st_mode) == 0o600
        identity = bridge.call("stage-identity", path=path)
        data = bytes(i % 251 for i in range(1024*1024+13))
        for offset in range(0, len(data), 65536):
            part = data[offset:offset+65536]
            bridge.call("private-write", path=path, size=len(data), offset=offset,
                        bytes=base64.b64encode(part).decode())
        received = bytearray()
        for offset in range(0, len(data), 65536):
            received += base64.b64decode(bridge.call("private-read", path=path, offset=offset,
                                                     length=min(65536, len(data)-offset)))
        assert received == data
        assert base64.b64decode(bridge.call("private-read", path=path, offset=0, length=1024*1024)) == data[:1024*1024]
        assert bridge.call("stage-identity", path=path) == identity
        for args in (dict(offset=-1, length=1), dict(offset=0, length=1024*1024+1), dict(offset=len(data), length=1)):
            bridge.call("private-read", status=400, path=path, **args)
        bridge.call("private-write", status=400, path=path, size=1, offset=1, bytes="YQ==")
        bridge.call("private-read", status=400, path="/etc/passwd", offset=0, length=1)
        bridge.call("private-read", status=400, path=path, taskKey=18, offset=0, length=1)
        bridge.call("stage", status=400, entryId="other", taskReference="00000000-0000-4000-8000-000000000019")
        bridge.call("stage", status=400, entryId="other", taskKey=18)
        other = bridge.call("stage", entryId="other", taskKey=18,
                            taskReference="00000000-0000-4000-8000-000000000018")
        bridge.call("private-read", status=400, path=path, taskKey=18,
                    taskReference="00000000-0000-4000-8000-000000000018", offset=0, length=1)
        bridge.call("cleanup", taskKey=18, taskReference="00000000-0000-4000-8000-000000000018")
        assert not Path(other).exists()
        bridge.call("private-delete", path=path)
        bridge.call("private-delete", path=path)
        bridge.call("private-read", status=409, path=path, offset=0, length=0)
        replacement = bridge.call("stage", entryId="replacement")
        previous = bridge.call("stage-identity", path=replacement)
        sibling = Path(replacement).with_name("replacement-content")
        sibling.write_bytes(b"new stage bytes")
        sibling.replace(replacement)
        bridge.call("private-metadata", status=409, path=replacement)
        bridge.call("stage-complete", status=409, path=replacement, identity="wrong")
        bridge.call("stage-complete", path=replacement, identity=previous)
        current = bridge.call("stage-identity", path=replacement)
        assert current != previous
        assert base64.b64decode(bridge.call("private-read", path=replacement, offset=0, length=15)) == b"new stage bytes"
        bridge.call("reset-context")
        assert not Path(replacement).exists()
        bridge.call("private-metadata", status=400, path=replacement)
        fresh = bridge.call("stage", entryId="fresh")
        Path(fresh).unlink()
        target = Path(fresh).with_name("retained-target")
        target.write_bytes(b"preserve")
        Path(fresh).symlink_to(target)
        bridge.call("private-metadata", status=409, path=fresh)
        bridge.call("stage-complete", status=409, path=fresh, identity=bridge.call("stage-identity", status=409, path=fresh) or "invalid")
        bridge.call("reset-context")
        assert target.read_bytes() == b"preserve"
        Path(fresh).unlink(); target.unlink()
        print(name+": private staging ranges, task/context isolation, replacement admission and symlink denial passed", flush=True)

def file_from_entry(entry):
    return dict(name=entry["name"], isDirectory=entry["isDirectory"], isHidden=entry["isHidden"],
                path=entry["path"], mineType="application/octet-stream", size=entry["size"],
                createdDate=entry["createdDate"], updatedDate=entry["updatedDate"],
                protocol="Network", protocolId="fixture", storageReference=entry["reference"])

def stage_bytes(bridge, data, entry="input"):
    import base64
    path = bridge.call("stage", entryId=entry)
    for offset in range(0, len(data), 65536):
        bridge.call("private-write", path=path, size=len(data), offset=offset,
                    bytes=base64.b64encode(data[offset:offset+65536]).decode())
    return path

def prepare_bytes(bridge, data, entry="input"):
    path = stage_bytes(bridge, data, entry)
    source = dict(name="synthetic-input", isDirectory=False, isHidden=False, path="/synthetic-input",
                  mineType="application/octet-stream", size=len(data), createdDate=0, updatedDate=0, protocol="Local")
    prepared = bridge.call("prepare", path=path, file=source, entryId=entry)
    assert not Path(path).exists(), "Consumed plaintext stage survived prepare"
    bridge.call("private-metadata",status=409,path=path)
    bridge.call("private-delete",path=path)
    return source, prepared

def upload_prepared(bridge, prepared):
    bridge.call("upload-file", source=prepared["path"], path=prepared["target"], size=prepared["size"])
    return bridge.call("stat", path=prepared["target"])

def download_published(bridge, file, expected):
    resolved = bridge.call("resolve-download", file=file)
    assert resolved["file"]["size"] == len(expected) and resolved["size"] >= len(expected)
    stage = bridge.call("stage", entryId="download")
    identity = bridge.call("stage-identity", path=stage)
    bridge.call("download-file", path=resolved["target"], destination=stage, size=resolved["size"])
    bridge.call("stage-complete", path=stage, identity=identity)
    destination = bridge.call("stage", entryId="destination")
    Path(destination).write_bytes(b"previous-content")
    bridge.call("publish", path=stage, destination=destination, file=resolved["file"])
    assert not Path(stage).exists() and Path(destination).read_bytes() == expected
    assert bridge.call("private-metadata", path=destination)["size"] == len(expected)
    return resolved

def logical_contract(bridges):
    import base64
    password = "correct content password"
    for author_name, author in bridges.items():
        with content_peer() as (base, state, tree, counts):
            config = config_for(base)
            author.call("init", config=config)
            reference = author.call("setup", password=password)
            config["extras"]["contentEncryption"] = reference
            for bridge in bridges.values():
                bridge.call("init", config=config)
                bridge.call("unlock", password=password)
            data = b"portable content\x00\xe4\xb8\xad" * 70000
            source, prepared = prepare_bytes(author, data)
            assert prepared["size"] > len(data) and prepared["target"]["path"].endswith(".object")
            assert author.call("upload-encryption", entryId="input")
            author.call("begin", entryId="input", path=dict(path="/hello.txt"))
            changed_stage = stage_bytes(author, b"changed source")
            assert author.call("prepare", status=400, path=changed_stage, file=source, entryId="input") == "SourceChanged"
            assert not Path(changed_stage).exists()
            author.call("cleanup", status=409)
            entry = upload_prepared(author, prepared)
            author.call("record", entryId="input", entry=entry)
            assert tree[prepared["target"]["path"]]["data"].startswith(b"FSPANENC")
            for reader_name, reader in bridges.items():
                listing = reader.call("list", path=dict(path="/"))
                assert [e["name"] for e in listing] == ["hello.txt"], listing
                file = file_from_entry(listing[0])
                assert file["size"] == len(data) and not listing[0]["isHidden"]
                download_published(reader, file, data)
                print(author_name+" -> "+reader_name+": encrypted upload/commit, logical list and authenticated publication passed", flush=True)
            old_file = file_from_entry(author.call("list", path=dict(path="/"))[0])
            author.call("mkdir", path=dict(path="/folder"))
            author.call("rename", path=dict(path="/hello.txt", reference=old_file["storageReference"]),
                        destination=dict(path="/folder/renamed.txt"))
            moved = author.call("resolve-download", file=old_file)
            assert moved["file"]["path"] == "/folder/renamed.txt", moved
            # A pathname collision must not silently hide ordinary provider data.
            tree["/folder"] = dict(directory=True, data=b"")
            tree["/folder/renamed.txt"] = dict(directory=False, data=b"unobserved data")
            assert author.call("list", status=400, path=dict(path="/")) == "Conflict"
            del tree["/folder/renamed.txt"]; del tree["/folder"]
            for reader in bridges.values():
                assert reader.call("list", path=dict(path="/folder"))[0]["name"] == "renamed.txt"
                download_published(reader, old_file, data)
            resolved = author.call("resolve-download", file=old_file)
            damaged = author.call("stage", entryId="damaged")
            damaged_bytes = bytearray(tree[prepared["target"]["path"]]["data"])
            damaged_bytes[-1] ^= 1
            Path(damaged).write_bytes(damaged_bytes)
            destination = author.call("stage", entryId="preserved")
            Path(destination).write_bytes(b"retain previous destination")
            author.call("publish", status=409, path=damaged, destination=destination, file=resolved["file"])
            assert not Path(damaged).exists() and Path(destination).read_bytes() == b"retain previous destination"
            author.call("delete", path=dict(path="/folder"), directory=True)
            assert author.call("list", path=dict(path="/")) == []
            assert prepared["target"]["path"] in tree, "Logical deletion destroyed immutable recovery data"
            author.call("cleanup")
            tree["/ordinary.txt"] = dict(directory=False, data=b"FSPANENC ordinary user bytes")
            tree["/raw"] = dict(directory=True, data=b"")
            tree["/raw/note"] = dict(directory=False, data=b"ordinary nested bytes")
            # The pinned generic DAV provider exposes directory dates as -1; binding rejects that metadata.
            before = copy.deepcopy(tree)
            author.call("rename", status=400, path=dict(path="/raw"), destination=dict(path="/bound"))
            assert tree == before
            del tree["/raw/note"]; del tree["/raw"]
            author.call("mkdir", path=dict(path="/virtual"))
            target = author.call("upload-target", path=dict(path="/virtual/note"))
            ordinary_stage = stage_bytes(author, b"ordinary nested bytes")
            author.call("upload-file", source=ordinary_stage, path=target, size=len(b"ordinary nested bytes"))
            old_nested = file_from_entry(author.call("list", path=dict(path="/virtual"))[0])
            author.call("rename", path=dict(path="/virtual"), destination=dict(path="/bound"))
            for reader in bridges.values():
                ordinary = next(e for e in reader.call("list", path=dict(path="/")) if e["name"] == "ordinary.txt")
                download_published(reader, file_from_entry(ordinary), tree["/ordinary.txt"]["data"])
                moved = reader.call("resolve-download", file=old_nested)
                assert moved["file"]["path"] == "/bound/note"
                download_published(reader, old_nested, b"ordinary nested bytes")
            author.call("delete", path=dict(path="/bound"), directory=True)
            assert "/virtual" in tree and "/virtual/note" not in tree
            tree["/virtual/concurrent"] = dict(directory=False, data=b"preserve new ordinary data")
            assert author.call("list", status=400, path=dict(path="/")) == "Conflict"
            assert tree["/virtual/concurrent"]["data"] == b"preserve new ordinary data"
            del tree["/virtual/concurrent"]
            assert [e["name"] for e in author.call("list", path=dict(path="/"))] == ["ordinary.txt"]
            author.call("cleanup")
            print(author_name+": ordinary classification, bound directory relocation and post-delete data visibility passed", flush=True)
            assert not state["failures"], state["failures"]

def publication_recovery_contract(bridges):
    for name, bridge in bridges.items():
        with content_peer() as (base, state, tree, counts):
            config = config_for(base)
            bridge.call("init", config=config)
            reference = bridge.call("setup", password="correct content password")
            config["extras"]["contentEncryption"] = reference
            bridge.call("init", config=config)
            data = b"interrupted-publication" * 1000
            source, prepared = prepare_bytes(bridge, data, "recovery")
            bridge.call("begin", entryId="recovery", path=dict(path="/recover.txt"))
            entry = upload_prepared(bridge, prepared)
            state["mode"] = "fail-commit-write"
            bridge.call("record", status=500, entryId="recovery", entry=entry)
            bridge.call("cleanup", status=409)
            committed_writes = counts["writes"]
            state["mode"] = "normal"
            bridge.call("reset-context")
            assert not bridge.call("status")["unlocked"]
            bridge.call("unlock", password="correct content password")
            again = stage_bytes(bridge, data, "recovery")
            reconciled = bridge.call("prepare", entryId="recovery", path=again, file=source)
            assert reconciled["committed"] and reconciled["uploaded"] and reconciled["path"] == ""
            assert counts["writes"] == committed_writes, "Reconciliation replayed remote writes"
            bridge.call("begin", entryId="recovery", path=dict(path="/recover.txt"))
            bridge.call("cleanup")
            listing = bridge.call("list", path=dict(path="/"))
            assert [e["name"] for e in listing] == ["recover.txt"]
            # A previously observed commit cannot disappear from authenticated history.
            commit = next(p for p in tree if p.endswith(".commit"))
            saved = tree.pop(commit)
            bridge.call("list", status=409, path=dict(path="/"))
            tree[commit] = saved
            assert bridge.call("list", path=dict(path="/"))[0]["size"] == len(data)
            assert not state["failures"], state["failures"]
            print(name+": uncertain commit reconciliation, restart unlock and rollback detection passed", flush=True)

def compile_bridge(java_home):
    production = os.pathsep.join(p for p in (ROOT/".cache/jvm-classpath.txt").read_text().strip().split(os.pathsep)
                                if Path(p).exists())
    cache = Path.home()/".gradle/caches/modules-2/files-2.1"
    compiler = str(next(cache.glob("org.jetbrains.kotlin/kotlin-compiler-embeddable/2.4.21/*/kotlin-compiler-embeddable-2.4.21.jar")))
    java = java_home/"bin/java"
    output = ROOT/".cache/content-location-jvm-bridge"
    output.mkdir(parents=True, exist_ok=True)
    subprocess.run([java, "-Xmx512m", "-cp", compiler+os.pathsep+production,
        "org.jetbrains.kotlin.cli.jvm.K2JVMCompiler", "-no-stdlib", "-no-reflect", "-jvm-target", "17",
        "-classpath", production, "-Xfriend-paths="+str(ROOT/".cache/upstream/core/build/libs/core-jvm.jar"),
        "-d", output, ROOT/"tools/ContentLocationContractMain.kt"], check=True, cwd=ROOT)
    return java,output,production


@contextlib.contextmanager
def provider_bridges(java, output, production, state, label):
    commands = [
        ("jvm", [str(java), "-Xmx256m", "-Duser.home="+str(state/"jvm-home"),
                 "-Djava.util.prefs.userRoot="+str(state/"prefs"), "-cp", str(output)+os.pathsep+production,
                 "com.folderspan.service.network.ContentLocationContractMainKt", str(state/"jvm")],
         {**os.environ, "XDG_DATA_HOME":str(state/"jvm-data"), "XDG_CACHE_HOME":str(state/"jvm-cache"),
          "XDG_CONFIG_HOME":str(state/"jvm-config")}),
        ("rust", ["cargo", "test", "--locked", "--lib", "networks::content::tests::contract_bridge",
                  "--", "--exact", "--ignored", "--nocapture"],
         {**os.environ, "CARGO_BUILD_JOBS":"4", "FOLDERSPAN_CONTENT_LOCATION_BRIDGE":"1",
          "FOLDERSPAN_CONTENT_LOCATION_STATE":str(state/"rust")}),
    ]
    bridges = {}
    try:
        for name, command, env in commands:
            bridges[name] = Bridge(command, ROOT, ROOT/f".cache/{label}-{name}-bridge.log", env)
        yield bridges
    finally:
        for bridge in bridges.values(): bridge.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    args = parser.parse_args()
    java,output,production=compile_bridge(args.java_home)
    with tempfile.TemporaryDirectory(prefix="content-location-parity-", dir=ROOT/".cache") as temp:
        state = Path(temp)
        with provider_bridges(java,output,production,state,"content-location") as bridges:
            metadata_contract(bridges)
            stage_contract(bridges)
            logical_contract(bridges)
            publication_recovery_contract(bridges)

if __name__ == "__main__":
    main()
