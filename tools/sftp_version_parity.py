"""Exercise SFTP v3-v6 using the real pinned Apache server and both production providers."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile

from cloud_conformance import Bridge
from content_location_parity import compile_bridge

ROOT = Path(__file__).resolve().parent.parent

def contract(bridge, config, root, name, version):
    bridge.call("init", config=config)
    entries = bridge.call("provider-list", path=dict(path="/"))
    by_name = {e["name"]: e for e in entries}
    assert by_name["中文 &.txt"]["size"] == len(b"unicode")
    assert by_name["中文 &.txt"]["updatedDate"] == 1700000000000
    assert by_name["link"]["isSymbolicLink"] and by_name["link"]["isSymbolicLinkKnown"]
    assert by_name[".hidden"]["isHidden"]
    assert ".." not in by_name
    assert bridge.call("provider-list", path=dict(path="/empty")) == []
    bridge.call("provider-list", status=403, path=dict(path="/link"))
    prefix = f"/{name}-{version}"
    def mutate(operation, path, destination="", directory=False):
        return bridge.call("provider-mutate", operation=operation, path=dict(path=path),
                           destination=dict(path=destination), directory=directory)
    assert mutate("/mkdir", prefix, directory=True)
    assert mutate("/create", prefix+"/trailing space ")
    assert mutate("/rename", prefix+"/trailing space ", prefix+"/renamed")
    assert mutate("/copy", prefix+"/renamed", prefix+"/copied")
    assert mutate("/delete", prefix+"/copied")
    source = root/(name+"-source")
    data = bytes(range(256))*8192+b"tail"
    source.write_bytes(data)
    target = dict(path=prefix+"/uploaded")
    assert bridge.call("upload-file", source=str(source), path=target, size=len(data))
    remote = bridge.call("stat", path=target)
    assert remote["size"] == len(data)
    destination = root/(name+"-download")
    assert bridge.call("download-file", path=target, destination=str(destination), size=len(data))
    assert destination.read_bytes() == data
    assert mutate("/delete", prefix+"/uploaded")
    assert mutate("/delete", prefix+"/renamed")
    assert mutate("/delete-empty-directory", prefix, directory=True)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--java-home", type=Path, required=True)
    args = parser.parse_args()
    java, output, production = compile_bridge(args.java_home)
    peer_classes = ROOT/".cache/sftp-version-peer"
    peer_classes.mkdir(parents=True, exist_ok=True)
    subprocess.run([args.java_home/"bin/javac", "-cp", production, "-d", peer_classes,
                    ROOT/"tools/SftpVersionPeer.java"], check=True, cwd=ROOT)
    with tempfile.TemporaryDirectory(prefix="sftp-version-parity-", dir=ROOT/".cache") as temp:
        state = Path(temp)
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
                bridges[name] = Bridge(command, ROOT, ROOT/f".cache/sftp-version-{name}-bridge.log", env)
            for version in (3, 4, 5, 6):
                remote = state/("remote-"+str(version))
                remote.mkdir()
                for directory in ("dir", "empty"): (remote/directory).mkdir()
                for filename, data in (("中文 &.txt", b"unicode"), (".hidden", b"hidden")):
                    target = remote/filename
                    target.write_bytes(data)
                    os.utime(target, (1700000000, 1700000000))
                (remote/"link").symlink_to("dir")
                with (ROOT/f".cache/sftp-version-{version}-peer.log").open("wb") as error:
                    peer = subprocess.Popen([str(java), "-Xmx256m", "-cp", str(peer_classes)+os.pathsep+production,
                            "SftpVersionPeer", str(remote), str(version)], stdin=subprocess.PIPE,
                            stdout=subprocess.PIPE, stderr=error)
                    try:
                        ready = json.loads(peer.stdout.readline())
                        config = dict(protocol="SFTP", host=f"127.0.0.1:{ready['port']}", username="alice",
                                      password="secret", extras=dict(sftp=dict(knownHosts=ready["knownHosts"])))
                        for name, bridge in bridges.items():
                            contract(bridge, config, state, name, version)
                            print(f"{name}: real Apache SFTP v{version} metadata, paths, empty directories, "
                                  "copy/rename/delete and 2 MiB IO passed", flush=True)
                    finally:
                        if peer.poll() is None:
                            peer.stdin.write(b"x"); peer.stdin.flush()
                            try: peer.wait(timeout=10)
                            except subprocess.TimeoutExpired: peer.kill(); peer.wait()
        finally:
            for bridge in bridges.values(): bridge.close()

if __name__ == "__main__":
    main()
