"""Private rootless Samba fixture. Requires Podman and the selected Samba test image."""
import argparse
import contextlib
import json
import os
from pathlib import Path
import socket
import subprocess
import struct
import tempfile
import time

DEFAULT_IMAGE = "localhost/folderspan-headless-rust-smb-test:debian13"
PASSWORD = "fixture-smb-secret"
DOMAIN = "FSRUST"
USERNAME = "root"
SHARE = "fixture"
DATA = bytes(range(256)) * 8192 + b"tail"

@contextlib.contextmanager
def peer():
    image = os.environ.get("FOLDERSPAN_SMB_TEST_IMAGE", DEFAULT_IMAGE)
    protocol = os.environ.get("FOLDERSPAN_SMB_TEST_PROTOCOL", "SMB3_11")
    encrypted = os.environ.get("FOLDERSPAN_SMB_TEST_ENCRYPT", "0") == "1"
    if protocol not in ["SMB2_02", "SMB2_10", "SMB3_00", "SMB3_02", "SMB3_11"]:
        raise ValueError("invalid Samba test dialect")
    with tempfile.TemporaryDirectory(prefix="folderspan-rust-smb-") as tmp:
        root = Path(tmp)
        data = root / "data"
        data.mkdir()
        (root / "private").mkdir(mode=0o700)
        (root / "outside").mkdir()
        (root / "outside/sentinel").write_bytes(b"outside")
        (data / "中文 &.txt").write_bytes(DATA)
        (data / ".hidden").write_bytes(b"hidden")
        (data / "empty").mkdir()
        (data / "tree").mkdir()
        (data / "tree/a").write_bytes(b"a")
        (data / "tree/b").write_bytes(b"b")
        (data / "conflict").write_bytes(b"conflict")
        (data / "paged").mkdir()
        for n in range(300):
            (data / f"paged/{n:03}.txt").write_bytes(b"x")
        (data / "link").symlink_to("../outside", target_is_directory=True)
        os.utime(data / "中文 &.txt", (1577836800, 1577836800))
        (root / "smb.conf").write_text(f"""[global]
workgroup = {DOMAIN}
server role = standalone server
security = user
passdb backend = tdbsam:/fixture/private/passdb.tdb
private dir = /fixture/private
lock directory = /fixture/private/locks
state directory = /fixture/private/state
cache directory = /fixture/private/cache
pid directory = /fixture/private/pids
log file = /fixture/private/log.%m
smb ports = 445
server min protocol = {protocol}
server max protocol = {protocol}
server signing = mandatory
load printers = no
printing = bsd
disable spoolss = yes
map to guest = Never
[fixture]
path = /fixture/data
read only = no
valid users = root
browseable = yes
follow symlinks = no
store dos attributes = yes
smb encrypt = {"required" if encrypted else "off"}
""")
        script = """mkdir -p /run/samba/ncalrpc
for name in locks state cache pids; do mkdir -p "/fixture/private/$name"; done
printf 'fixture-smb-secret\\nfixture-smb-secret\\n' | smbpasswd -s -a -c /fixture/smb.conf root >/dev/null
exec smbd --foreground --no-process-group --debug-stdout -s /fixture/smb.conf"""
        container = None
        try:
            identifier = subprocess.check_output(["podman", "image", "inspect", "--format", "{{.Id}}", image],
                                                 text=True, timeout=15).strip()
            container = subprocess.check_output(["podman", "run", "-d", "-p", "127.0.0.1::445",
                "-v", str(root) + ":/fixture:Z", "--entrypoint", "sh", image, "-ec", script],
                text=True, timeout=30).strip()
            port = int(subprocess.check_output(["podman", "port", container, "445/tcp"],
                       text=True, timeout=15).strip().rsplit(":", 1)[1])
            for _ in range(100):
                try:
                    with socket.create_connection(("127.0.0.1", port), timeout=.2) as connection:
                        header = bytearray(64)
                        header[:4] = b"\xfeSMB"
                        struct.pack_into("<H", header, 4, 64)
                        struct.pack_into("<H", header, 14, 1)
                        packet = header + struct.pack("<HHHHI16sQH", 36, 1, 1, 0, 0, os.urandom(16), 0, 0x0202)
                        if protocol != "SMB2_02":
                            dialects = b"\x02SMB 2.002\0\x02SMB 2.???\0"
                            packet = b"\xffSMB\x72" + bytes(27) + b"\0" + struct.pack("<H", len(dialects)) + dialects
                        connection.sendall(len(packet).to_bytes(4, "big") + packet)
                        response = bytearray()
                        while len(response) < 68:
                            part = connection.recv(68 - len(response))
                            if not part:
                                raise OSError("Samba not ready")
                            response.extend(part)
                        if response[4:8] != b"\xfeSMB" or response[12:16] != bytes(4):
                            raise OSError("Samba not ready")
                        break
                except OSError:
                    time.sleep(.05)
            else:
                raise TimeoutError("private Samba did not start")
            version = subprocess.check_output(["podman", "exec", container, "smbd", "--version"],
                                              text=True, timeout=15).strip()
            yield {"port": port, "root": str(data), "image": identifier, "version": version, "protocol": protocol, "encrypted": encrypted}
        finally:
            if container:
                (Path(__file__).resolve().parents[1] / ".cache").mkdir(exist_ok=True)
                state = subprocess.run(["podman", "inspect", "--format", "{{.State.ExitCode}} {{.State.Error}}", container], capture_output=True, text=True, timeout=10, check=False)
                files = "\n".join(f.name+"\n"+f.read_text(errors="replace")[-4000:] for f in (root / "private").glob("log.*") if f.is_file())
                (Path(__file__).resolve().parents[1] / ".cache/smb-daemon.log").write_text(state.stdout+"\n"+files)
                logs = subprocess.run(["podman", "logs", container], capture_output=True, text=True, timeout=10, check=False)
                (Path(__file__).resolve().parents[1] / ".cache/smb-peer.log").write_text(logs.stdout + logs.stderr)
                subprocess.run(["podman", "rm", "-f", container], stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL, timeout=20, check=False)


@contextlib.contextmanager
def uncertain_proxy(port):
    """Forward one signed conversation, then discard the first committed WRITE acknowledgement."""
    import socketserver
    import threading
    counts = {"writes": 0, "committed": 0, "failures": []}
    lock = threading.Lock()
    def frame(connection):
        def exact(size):
            result = bytearray()
            while len(result) < size:
                chunk = connection.recv(size - len(result))
                if not chunk:
                    raise EOFError
                result.extend(chunk)
            return bytes(result)
        header = exact(4)
        length = int.from_bytes(header, "big")
        if not 0 < length <= 16 * 1024 * 1024:
            raise ValueError("invalid SMB frame length")
        return header + exact(length)
    class Proxy(socketserver.BaseRequestHandler):
        def handle(self):
            try:
                self.request.settimeout(10)
                with socket.create_connection(("127.0.0.1", port), timeout=10) as upstream:
                    while True:
                        request = frame(self.request)
                        upstream.sendall(request)
                        is_write = request[4:8] == b"\xfeSMB" and request[16:18] == b"\x09\0"
                        if is_write:
                            with lock:
                                counts["writes"] += 1
                        while True:
                            response = frame(upstream)
                            pending = response[4:8] == b"\xfeSMB" and response[12:16] == b"\x03\x01\0\0"
                            if is_write and not pending:
                                if response[12:16] != bytes(4):
                                    raise ValueError("fixture WRITE did not commit")
                                with lock:
                                    counts["committed"] += 1
                                return
                            self.request.sendall(response)
                            if not pending:
                                break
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
        (Path(__file__).resolve().parents[1] / ".cache/smb-fault-counts.json").write_text(json.dumps(counts))
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    with peer() as info:
        print(json.dumps(info), flush=True)
        input()
