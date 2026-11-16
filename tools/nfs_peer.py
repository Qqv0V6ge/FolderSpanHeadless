"""Private rootless Ganesha MEM fixture with actual data storage, shared by JVM/Rust checks."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import tempfile
import time

IMAGE = "localhost/folderspan-headless-rust-nfs-test:debian13"
DATA = bytes(range(256)) * 4096 + b"tail"
def u32(value):
    return struct.pack(">I", value)
def u64(value):
    return struct.pack(">Q", value)
def opaque(value):
    return u32(len(value)) + value + bytes((-len(value)) % 4)
def text(value):
    return opaque(value.encode())
class Reader:
    def __init__(self, data):
        self.data = data
        self.offset = 0
    def fixed(self, length):
        assert 0 <= length <= len(self.data) - self.offset
        data = self.data[self.offset:self.offset + length]
        self.offset += length
        return data
    def integer(self):
        return struct.unpack(">I", self.fixed(4))[0]
    def blob(self, limit=8 * 1024 * 1024):
        size = self.integer()
        assert size <= limit
        value = self.fixed(size)
        assert self.fixed((-size) % 4) == bytes((-size) % 4)
        return value
    def optional_attributes(self):
        present = self.integer()
        assert present in (0, 1)
        if present:
            self.fixed(84)
    def wcc(self):
        present = self.integer()
        assert present in (0, 1)
        if present:
            self.fixed(24)
        self.optional_attributes()
def exact(connection, size):
    data = bytearray()
    while len(data) < size:
        chunk = connection.recv(size - len(data))
        if not chunk:
            raise EOFError("NFS peer closed")
        data.extend(chunk)
    return bytes(data)
def record(connection):
    result = bytearray()
    for _ in range(128):
        marker = int.from_bytes(exact(connection, 4), "big")
        length = marker & 0x7fffffff
        assert length <= 8 * 1024 * 1024 - len(result)
        result.extend(exact(connection, length))
        if marker & 0x80000000:
            return bytes(result)
    raise ValueError("too many RPC fragments")
class Rpc:
    def __init__(self, port):
        self.connection = socket.create_connection(("127.0.0.1", port), timeout=2)
        self.connection.settimeout(10)
        self.xid = 0
    def close(self):
        self.connection.close()
    def call(self, program, version, procedure, args=b""):
        self.xid += 1
        credentials = u32(0) + text("Fixture") + u32(0) * 3
        body = b"".join(u32(x) for x in [self.xid, 0, 2, program, version, procedure, 1])
        body += opaque(credentials) + u32(0) * 2 + args
        self.connection.sendall(u32(0x80000000 | len(body)) + body)
        result = Reader(record(self.connection))
        assert (result.integer(), result.integer(), result.integer()) == (self.xid, 1, 0)
        result.integer()
        result.blob(1024)
        assert result.integer() == 0
        return result
def attributes(mode=None, size=None):
    return ((u32(0) if mode is None else u32(1) + u32(mode)) + u32(0) * 2 +
            (u32(0) if size is None else u32(1) + u64(size)) + u32(0) * 2)
def seed(port, mount_port):
    mount = Rpc(mount_port)
    try:
        root = mount.call(100005, 3, 1, text("/fixture"))
        assert root.integer() == 0
        root = root.blob(64)
    finally:
        mount.close()
    client = Rpc(port)
    def call(procedure, args):
        result = client.call(100003, 3, procedure, args)
        status = result.integer()
        assert status == 0, (procedure, status)
        return result
    def create(parent, name, directory=False):
        result = call(9 if directory else 8, opaque(parent) + text(name) +
                      (b"" if directory else u32(1)) + attributes(0o755 if directory else 0o644,
                                                                               None if directory else 0))
        handle = result.blob(64) if result.integer() else None
        if handle is None:
            handle = call(3, opaque(parent) + text(name)).blob(64)
        return handle
    try:
        create(root, "empty", True)
        child = create(root, "child", True)
        create(child, "nested")
        paged = create(root, "paged", True)
        for n in range(300):
            create(paged, f"{n:03}.txt")
        create(root, ".hidden")
        handle = create(root, "中文 &.txt")
        offset = 0
        while offset < len(DATA):
            data = DATA[offset:offset + 65536]
            result = call(7, opaque(handle) + u64(offset) + u32(len(data)) + u32(2) + opaque(data))
            result.wcc()
            count = result.integer()
            assert 0 < count <= len(data)
            offset += count
        received = bytearray()
        while True:
            result = call(6, opaque(handle) + u64(len(received)) + u32(65536))
            result.optional_attributes()
            count, eof = result.integer(), result.integer()
            data = result.blob(65536)
            assert count == len(data) and (count or eof)
            received.extend(data)
            if eof:
                break
        assert received == DATA, "Ganesha MEM must store actual test bytes"
        call(2, opaque(handle) + u32(0) * 5 + u32(2) + u32(1577836800) + u32(0) + u32(0))
        call(10, opaque(root) + text("link") + attributes(0o777) + text("/outside"))
    finally:
        client.close()

@contextlib.contextmanager
def peer():
    image = os.environ.get("FOLDERSPAN_NFS_TEST_IMAGE", IMAGE)
    with tempfile.TemporaryDirectory(prefix="folderspan-rust-nfs-") as tmp:
        root = Path(tmp)
        (root / "ganesha.conf").write_text("""NFS_CORE_PARAM {
 NFS_Port = 2049;
 MNT_Port = 20048;
 Enable_NLM = false;
 Enable_RQUOTA = false;
 Allow_Set_Io_Flusher_Fail = true;
}
NFS_KRB5 { Active_krb5 = false; }
NFSv4 { Graceless = true; Grace_Period = 0; Lease_Lifetime = 60; }
MEM { Inode_Size = 1114112; }
EXPORT {
 Export_Id = 1234;
 Path = /fixture;
 Pseudo = /fixture;
 Access_Type = RW;
 Protocols = 3,4;
 Transports = TCP;
 SecType = sys;
 Squash = No_Root_Squash;
 FSAL { Name = MEM; }
}
LOG { Default_Log_Level = WARN; }
""")
        script = """mkdir -p /run/ganesha /run/rpcbind /var/lib/nfs/ganesha
rpcbind -f -w &
exec ganesha.nfsd -F -f /fixture/ganesha.conf -L /fixture/ganesha.log -p /fixture/ganesha.pid"""
        container = None
        try:
            image_id = subprocess.check_output(["podman", "image", "inspect", "--format", "{{.Id}}", image],
                                               text=True, timeout=15).strip()
            container = subprocess.check_output(["podman", "run", "-d", "--memory=2g",
                "-p", "127.0.0.1::2049", "-p", "127.0.0.1::20048", "-v", str(root) + ":/fixture:Z",
                "--entrypoint", "sh", image, "-ec", script], text=True, timeout=30).strip()
            ports = {}
            for service in [2049, 20048]:
                mapping = subprocess.check_output(["podman", "port", container, f"{service}/tcp"],
                                                  text=True, timeout=10).strip()
                if ":" not in mapping:
                    raise RuntimeError("Ganesha exited before exposing ports; inspect .cache/nfs-ganesha.log")
                ports[service] = int(mapping.rsplit(":", 1)[1])
            for _ in range(100):
                try:
                    client = Rpc(ports[2049])
                    try:
                        client.call(100003, 3, 0)
                    finally:
                        client.close()
                    break
                except (OSError, EOFError, AssertionError):
                    time.sleep(.05)
            else:
                raise TimeoutError("Ganesha did not complete an RPC NULL call")
            seed(ports[2049], ports[20048])
            version = subprocess.check_output(["podman", "exec", container, "dpkg-query", "-W",
                "-f", "${Version}", "nfs-ganesha"], text=True, timeout=10).strip()
            yield {"port": ports[2049], "mountPort": ports[20048], "image": image_id, "version": version}
        finally:
            if container:
                cache = Path(__file__).resolve().parents[1] / ".cache"
                cache.mkdir(exist_ok=True)
                try:
                    log = root / "ganesha.log"
                    if log.exists():
                        (cache / "nfs-ganesha.log").write_text(log.read_text(errors="replace")[-16000:])
                    logs = subprocess.run(["podman", "logs", container], capture_output=True,
                                           text=True, timeout=10, check=False)
                    (cache / "nfs-container.log").write_text(logs.stdout + logs.stderr)
                finally:
                    subprocess.run(["podman", "rm", "-f", container], stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL, timeout=20, check=False)


@contextlib.contextmanager
def fault_proxy(port, mode):
    """Alter confirmed WRITE stability or discard its ACK without replaying requests."""
    import socketserver
    import threading
    assert mode in ["drop_ack", "unstable", "commit_mismatch", "write_verifier_change", "observe"]
    counts = {"writes": 0, "commits": 0, "acks": 0, "renews": 0, "closes": 0, "failures": []}
    lock = threading.Lock()
    def request_kind(data):
        r = Reader(data)
        r.integer()
        assert r.integer() == 0 and r.integer() == 2
        program, version, procedure = r.integer(), r.integer(), r.integer()
        r.integer()
        r.blob(1024)
        r.integer()
        r.blob(1024)
        if program != 100003:
            return None
        if version == 3:
            return "write" if procedure == 7 else "commit" if procedure == 21 else None
        if version == 4 and procedure == 1:
            r.blob(1024)
            assert r.integer() == 0
            count = r.integer()
            op = r.integer()
            if count == 1 and op == 30:
                return "renew"
            if count == 2 and op == 22:
                r.blob(128)
                op = r.integer()
                return "write" if op == 38 else "commit" if op == 5 else "close" if op == 4 else None
        return None
    def successful(data):
        r = Reader(data)
        r.integer()
        assert r.integer() == 1 and r.integer() == 0
        r.integer()
        r.blob(1024)
        assert r.integer() == 0 and r.integer() == 0
    class Proxy(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                self.request.settimeout(45 if mode == "observe" else 10)
                with socket.create_connection(("127.0.0.1", port), timeout=45 if mode == "observe" else 10) as upstream:
                    while True:
                        request = record(self.request)
                        kind = request_kind(request)
                        upstream.sendall(u32(0x80000000 | len(request)) + request)
                        response = bytearray(record(upstream))
                        if kind == "write":
                            successful(response)
                            assert len(response) >= 16 and int.from_bytes(response[-16:-12], "big") > 0
                            with lock:
                                counts["writes"] += 1
                                counts["acks"] += 1
                                number = counts["writes"]
                            if mode == "drop_ack":
                                return
                            if mode != "observe":
                                response[-12:-8] = u32(0)
                            if mode == "write_verifier_change" and number > 1:
                                response[-1] ^= 1
                        elif kind == "commit":
                            successful(response)
                            with lock:
                                counts["commits"] += 1
                            if mode == "commit_mismatch":
                                response[-1] ^= 1
                        elif kind in ["renew", "close"]:
                            successful(response)
                            with lock:
                                counts[kind + "s"] += 1
                        self.request.sendall(u32(0x80000000 | len(response)) + response)
            except (EOFError, BrokenPipeError, ConnectionResetError):
                pass
            except BaseException as error:
                with lock:
                    counts["failures"].append(type(error).__name__ + ": " + str(error))
    class Server(socketserver.ThreadingTCPServer):
        daemon_threads = True
    server = Server(("127.0.0.1", 0), Proxy)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield server.server_address[1], counts
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    with peer() as info:
        print(json.dumps(info), flush=True)
        input()
