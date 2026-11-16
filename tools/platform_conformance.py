"""Shared v1 platform checks for the pinned JVM and the Rust host."""
import argparse
import collections
import http.client
import json
import secrets
import socket
import struct
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from protocol_conformance import authenticate_wss

class Runtime:
    def __init__(self, base, secret):
        self.base = base.rstrip("/")
        self.events = collections.deque()
        self.next_id = 0
        status, data = self.http("POST", "/api/web-ui/login",
                                 {"secret": secret, "protocolVersion": 1}, authenticated=False)
        assert status == 200, (status, data)
        self.token = data["sessionToken"]
        self.cache = data["host"]["cache"]
        self.socket = authenticate_wss(base, self.token, data["host"]["fingerprint"])

    def http(self, method, path, value=None, body=None, authenticated=True):
        if value is not None:
            body = json.dumps(value).encode()
        headers = {"Content-Type": "application/json"}
        if authenticated:
            headers.update({"X-FolderSpan-WebUi-Session": self.token, "X-FolderSpan-WebUi-Version": "1"})
        req = urllib.request.Request(self.base + path, data=body, method=method, headers=headers)
        try:
            response = urllib.request.urlopen(req, timeout=10)
        except urllib.error.HTTPError as response:
            return response.code, json.loads(response.read())
        with response:
            data = response.read()
            return response.status, json.loads(data) if data else None

    def send(self, header, body=b""):
        encoded = json.dumps(header, separators=(",", ":")).encode()
        body = struct.pack(">I", len(encoded)) + encoded + body
        mask = secrets.token_bytes(4)
        if len(body) < 126:
            length = bytes([128 | len(body)])
        elif len(body) < 65536:
            length = b"\xfe" + struct.pack(">H", len(body))
        else:
            length = b"\xff" + struct.pack(">Q", len(body))
        self.socket.sendall(b"\x82" + length + mask + bytes(v ^ mask[i % 4] for i, v in enumerate(body)))

    def exact(self, size):
        result = bytearray()
        while len(result) < size:
            part = self.socket.recv(size - len(result))
            if not part:
                raise EOFError("management socket closed")
            result.extend(part)
        return bytes(result)

    def receive(self):
        while True:
            first, second = self.exact(2)
            opcode = first & 15
            size = second & 127
            if size == 126:
                size = struct.unpack(">H", self.exact(2))[0]
            elif size == 127:
                size = struct.unpack(">Q", self.exact(8))[0]
            assert not second & 128 and size <= 4 + 32768 + 1048576
            data = self.exact(size)
            if opcode == 8:
                raise EOFError("management socket closed")
            if opcode == 9:
                assert len(data) < 126
                mask = secrets.token_bytes(4)
                self.socket.sendall(b"\x8a" + bytes([128 | len(data)]) + mask +
                                    bytes(v ^ mask[i % 4] for i, v in enumerate(data)))
                continue
            if opcode == 10:
                continue
            assert opcode == 2 and first & 128, "unexpected management frame fragmentation"
            length = struct.unpack(">I", data[:4])[0]
            header = json.loads(data[4:4 + length])
            if header["type"] == "heartbeat":
                self.send({"type": "heartbeat"})
                continue
            return header, data[4 + length:]

    def begin(self, method, path, value=None, body=None):
        self.next_id += 1
        if value is not None:
            body = json.dumps(value).encode()
        self.send({"type": "request", "id": self.next_id, "method": method,
                   "path": "/api/web-ui/platform" + path, "contentType": "application/json"}, body or b"")
        return self.next_id

    def command(self, method, path, value=None, body=None, status=200):
        identifier = self.begin(method, path, value, body)
        while True:
            header, payload = self.receive()
            if header["type"] == "event":
                self.events.append((header, payload))
                continue
            assert header["type"] == "response" and header["id"] == identifier, header
            assert header["status"] == status, (path, header, payload)
            return json.loads(payload)

    def event(self):
        if self.events:
            return self.events.popleft()
        header, payload = self.receive()
        assert header["type"] == "event", header
        return header, payload

    def close(self):
        self.socket.close()

def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]

def approvals(base, secret):
    runtime = Runtime(base, secret)
    peers = []
    try:
        port = free_port()
        listener = runtime.command("POST", "/listeners", {"kind": "link-share", "port": port, "callbackId": "approval"})
        for index in range(16):
            peer = socket.create_connection(("127.0.0.1", port), timeout=10)
            peer.sendall(f"GET /approval/{index} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n".encode())
            peers.append(peer)
        events = [runtime.event() for _ in peers]
        for header, payload in reversed(events):
            assert header["eventType"] == "http-request" and header["requiresReply"]
            handle = payload.decode()
            metadata = runtime.command("GET", f"/listeners/requests?handle={handle}")
            body = metadata["uri"].encode()
            runtime.send({"type": "reply", "id": header["id"]},
                         json.dumps({"status": 200, "headers": [], "contentLength": len(body)}).encode())
            assert runtime.http("PUT", f"/api/web-ui/platform/listeners/body?handle={handle}", body=body) == (200, True)
            assert runtime.command("POST", f"/listeners/body?handle={handle}") is True
        for index, peer in enumerate(peers):
            response = http.client.HTTPResponse(peer)
            response.begin()
            assert response.status == 200 and response.read() == f"/approval/{index}".encode()
        runtime.command("DELETE", "/resources?handle=" + listener["handle"])
        with socket.socket() as listener:
            listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            listener.bind(("127.0.0.1", port))
    finally:
        for peer in peers:
            peer.close()
        runtime.close()

def cancellation_and_capacity(base, secret):
    runtime = Runtime(base, secret)
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen()
    listener.settimeout(10)
    request_seen = threading.Event()
    peer_closed = threading.Event()
    failures = []
    def peer_worker():
        try:
            peer, _ = listener.accept()
            with peer:
                peer.settimeout(10)
                pending = b""
                while b"\r\n\r\n" not in pending:
                    part = peer.recv(4096)
                    assert part
                    pending += part
                request_seen.set()
                while peer.recv(4096):
                    pass
                peer_closed.set()
        except BaseException as error:
            failures.append(error)
            request_seen.set()
    thread = threading.Thread(target=peer_worker, daemon=True)
    thread.start()
    try:
        client = runtime.command("POST", "/http/clients", {})
        transfer = runtime.command("POST", "/http/requests", {
            "client": client["id"], "url": f"http://127.0.0.1:{listener.getsockname()[1]}/hold",
            "method": "GET", "headers": [], "contentLength": 0})
        runtime.command("POST", "/http/upload?handle=" + transfer["id"])
        assert request_seen.wait(10) and not failures
        identifiers = [runtime.begin("GET", "/http/response?handle=" + transfer["id"]) for _ in range(32)]
        excess = runtime.begin("GET", "/http/response?handle=" + transfer["id"])
        header, payload = runtime.receive()
        assert header["type"] == "response" and header["id"] == excess and header["status"] == 429, (header, payload)
        assert json.loads(payload)["code"] == "capacity"
        for identifier in identifiers:
            runtime.send({"type": "cancel", "id": identifier})
        # The next request must enter after cancelled jobs have released their slots.
        deadline = time.monotonic() + 5
        while True:
            identifier = runtime.begin("POST", "/devices/sign", body=b"conformance")
            header, payload = runtime.receive()
            assert header["id"] == identifier
            if header["status"] == 200:
                assert isinstance(json.loads(payload), str)
                break
            assert header["status"] == 429 and time.monotonic() < deadline
            time.sleep(.01)
        runtime.command("DELETE", "/resources?handle=" + transfer["id"])
        assert peer_closed.wait(5) and not failures
        runtime.command("DELETE", "/resources?handle=" + client["id"])
    finally:
        runtime.close()
        listener.close()
        thread.join(timeout=2)

def resource_capacity(base, secret):
    runtime = Runtime(base, secret)
    try:
        clients = [runtime.command("POST", "/http/clients", {})["id"] for _ in range(63)]
        failure = runtime.command("POST", "/http/clients", {}, status=409)
        assert failure["code"] == "resource_unavailable"
        runtime.command("DELETE", "/resources?handle=" + clients.pop())
        replacement = runtime.command("POST", "/http/clients", {})["id"]
        runtime.command("DELETE", "/resources?handle=" + replacement)
        for handle in clients:
            runtime.command("DELETE", "/resources?handle=" + handle)
    finally:
        runtime.close()


def eventually(check, seconds=5):
    deadline = time.monotonic() + seconds
    while not check():
        assert time.monotonic() < deadline, "runtime cleanup did not finish"
        time.sleep(.01)

def port_available(port):
    try:
        with socket.socket() as listener:
            listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            listener.bind(("127.0.0.1", port))
        return True
    except OSError:
        return False

def disconnect_cleanup(base, secret):
    runtime = Runtime(base, secret)
    cache = Path(runtime.cache)
    port = free_port()
    runtime.command("POST", "/listeners", {"kind": "link-share", "port": port, "callbackId": "disconnect"})
    runtime.command("POST", "/files/create", {"path": str(cache / "owned-file")})
    runtime.close()
    eventually(lambda: not cache.exists())
    eventually(lambda: port_available(port))
    assert runtime.http("GET", "/api/web-ui/platform/files/content?path=/nonexistent")[0] == 401

def event_overflow(base, secret):
    runtime = Runtime(base, secret)
    sender = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    probe = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    try:
        runtime.command("POST", "/devices/udp/listen", {"port": port, "callbackId": "overflow"})
        runtime.socket.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
        closed = False
        deadline = time.monotonic() + 8
        while time.monotonic() < deadline:
            for _ in range(128):
                sender.sendto(bytes(range(256)) * 8, ("127.0.0.1", port))
            if runtime.http("GET", "/api/web-ui/platform/files/content?path=/nonexistent")[0] == 401:
                closed = True
                break
            time.sleep(.01)
        assert closed, "event overflow did not close the owning session"
    finally:
        sender.close()
        runtime.close()


def oversized_packet(base, secret):
    runtime = Runtime(base, secret)
    try:
        runtime.begin("POST", "/devices/sign", body=b"x" * (1048576 + 1))
        try:
            runtime.receive()
            raise AssertionError("oversized packet was accepted")
        except (EOFError, OSError):
            pass
        assert runtime.http("GET", "/api/web-ui/platform/files/content?path=/nonexistent")[0] == 401
    finally:
        runtime.close()

def lease_expiry(base, secret):
    runtime = Runtime(base, secret)
    try:
        runtime.command("POST", "/http/clients", {})
        time.sleep(65)
        assert runtime.http("GET", "/api/web-ui/platform/files/content?path=/nonexistent")[0] == 401
        eventually(lambda: not Path(runtime.cache).exists())
    finally:
        runtime.close()
    print("Platform v1 lease expiry passed without management heartbeats")



def listener_limits(base, secret):
    runtime = Runtime(base, secret)
    try:
        port = free_port()
        listener = runtime.command("POST", "/listeners", {"kind": "mcp", "port": port, "lanAccess": False, "callbackId": "limits"})
        for method, size in [("GET", 1), ("POST", 1048576 + 1)]:
            peer = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
            try:
                peer.putrequest(method, "/mcp")
                peer.putheader("Content-Length", str(size))
                peer.endheaders()
                response = peer.getresponse()
                assert response.status == 413
                assert json.loads(response.read()) == {"error": "request body exceeds limit"}
            finally:
                peer.close()
        peer = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            peer.putrequest("POST", "/api/share/upload")
            peer.putheader("Transfer-Encoding", "chunked")
            peer.endheaders()
            response = peer.getresponse()
            assert response.status == 413
            response.read()
        finally:
            peer.close()
        runtime.command("POST", "/devices/sign", body=b"boundary")
        assert not runtime.events, "invalid request reached the browser callback"
        runtime.command("DELETE", "/resources?handle=" + listener["handle"])
    finally:
        runtime.close()



def http_directory(base, secret):
    import base64
    import http.server
    data = bytes(range(256)) * 8192 + b"tail"
    expected_auth = "Basic " + base64.b64encode(b"alice:secret").decode()
    hits = []
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            assert self.headers.get("Authorization") == expected_auth
            hits.append(self.path)
            if self.path == "/archive/":
                body = b"<a href='r%C3%A9sum%C3%A9%2B.txt'>wrong title</a><a href='child/'>child</a><a href='../outside'>bad</a><script><a href='fake'>fake</a></script>"
                self.send_response(200)
                self.send_header("Content-Type", "text/html")
            elif self.path == "/archive/redirect":
                self.send_response(302)
                self.send_header("Location", f"http://localhost:{self.server.server_port}/archive/data")
                body = b""
            else:
                self.send_response(200)
                self.send_header("Content-Type", "application/octet-stream")
                body = data
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        def log_message(self, *args):
            pass
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    runtime = Runtime(base, secret)
    try:
        config = {"protocol": "HttpDirectory", "host": f"http://127.0.0.1:{server.server_port}/archive/",
                  "username": "alice", "password": "secret"}
        connection = runtime.command("POST", "/networks", {"callbackId": "network", "config": config})["id"]
        caps = runtime.command("POST", "/networks/capabilities", {"handle": connection, "path": ""})
        assert caps.get("read", True) and not caps.get("write", True) and not caps.get("rename", True)
        cursor = runtime.command("POST", "/networks/directories", {"handle": connection, "path": "/"})["id"]
        page = runtime.command("GET", "/networks/directories?handle=" + cursor)
        assert page["finished"] is True
        assert [e["name"] for e in page["entries"]] == ["résumé+.txt", "child"]
        assert page["entries"][0]["path"] == "/résumé+.txt"
        assert all(e["size"] == -1 for e in page["entries"])
        before = len(hits)
        failure = runtime.command("POST", "/networks/create", {"handle": connection, "path": "/write"}, status=409)
        assert failure["code"] == "resource_unavailable" and len(hits) == before
        transfer = runtime.command("POST", "/networks/download", {
            "handle": connection, "path": "/résumé+.txt", "size": len(data)})["id"]
        received = bytearray()
        while True:
            req = urllib.request.Request(runtime.base + "/api/web-ui/platform/networks/downloads?handle=" + transfer,
                headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"})
            with urllib.request.urlopen(req, timeout=10) as response:
                part = response.read()
                assert len(part) <= 1048576
                received.extend(part)
                if response.headers["X-FolderSpan-End"] == "true":
                    break
                assert int(response.headers["X-FolderSpan-Size"]) == len(data)
        assert received == data
        runtime.command("DELETE", "/resources?handle=" + transfer)
        before = len(hits)
        transfer = runtime.command("POST", "/networks/download", {"handle": connection, "path": "/redirect"})["id"]
        status, failure = runtime.http("GET", "/api/web-ui/platform/networks/downloads?handle=" + transfer)
        assert status == 409 and failure["code"] == "resource_unavailable" and len(hits) == before + 1
        runtime.command("DELETE", "/resources?handle=" + transfer)
        runtime.command("DELETE", "/resources?handle=" + connection)
    finally:
        runtime.close()
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)


def run(base, secret):
    approvals(base, secret)
    listener_limits(base, secret)
    cancellation_and_capacity(base, secret)
    resource_capacity(base, secret)
    http_directory(base, secret)
    from webdav_conformance import webdav
    webdav(base, secret, Runtime)
    from ftp_conformance import ftp, ftps
    ftp(base, secret, Runtime)
    ftps(base, secret, Runtime)
    from sftp_conformance import sftp
    sftp(base, secret, Runtime)
    from s3_conformance import s3
    s3(base, secret, Runtime)
    from smb_conformance import smb
    smb(base, secret, Runtime)
    from nfs_conformance import nfs
    nfs(base, secret, Runtime)
    from storage_conformance import storage
    storage(base, secret, Runtime)
    from nextcloud_conformance import nextcloud
    nextcloud(base, secret, Runtime)
    from advanced_conformance import nextcloud_advanced
    nextcloud_advanced(base, secret, Runtime)
    from seafile_conformance import seafile
    seafile(base, secret, Runtime)
    from seafile_advanced_conformance import seafile_advanced
    seafile_advanced(base, secret, Runtime)
    disconnect_cleanup(base, secret)
    event_overflow(base, secret)
    oversized_packet(base, secret)
    print("Platform v1 shared checks passed: 16 concurrent reverse approvals; 32 cancel/429 slots; 64 owned resources")

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base-url", required=True)
    parser.add_argument("--secret-file", type=Path, required=True)
    args = parser.parse_args()
    run(args.base_url, args.secret_file.read_text().strip())
    lease_expiry(args.base_url, args.secret_file.read_text().strip())
