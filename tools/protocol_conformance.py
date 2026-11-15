"""Run the same HTTP compatibility probes against a JVM or Rust runtime."""
import base64
import hashlib
import secrets
import socket
import ssl
import struct
import urllib.parse
import argparse
import json
from pathlib import Path
import urllib.error
import urllib.request

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

def authenticate_wss(base, token, fingerprint):
    parsed = urllib.parse.urlsplit(base)
    connection = ssl._create_unverified_context().wrap_socket(
        socket.create_connection((parsed.hostname, parsed.port), timeout=10),
        server_hostname=parsed.hostname)
    try:
        assert hashlib.sha256(connection.getpeercert(binary_form=True)).hexdigest().upper() == fingerprint
        key = base64.b64encode(secrets.token_bytes(16)).decode()
        connection.sendall((f"GET /api/web-ui/socket HTTP/1.1\r\nHost: {parsed.netloc}\r\n"
                            f"Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
                            "Sec-WebSocket-Version: 13\r\n\r\n").encode())
        headers = b""
        while not headers.endswith(b"\r\n\r\n"):
            part = connection.recv(1)
            assert part and len(headers) < 16384
            headers += part
        assert headers.startswith(b"HTTP/1.1 101")
        accept = base64.b64encode(hashlib.sha1((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())
        assert accept.lower() in headers.lower()
        header = json.dumps({"type": "auth", "token": token, "version": 1}).encode()
        payload = struct.pack(">I", len(header)) + header
        mask = secrets.token_bytes(4)
        size = bytes([0x80 | len(payload)]) if len(payload) < 126 else bytes([0x80 | 126]) + struct.pack(">H", len(payload))
        connection.sendall(bytes([0x82]) + size + mask + bytes(b ^ mask[i % 4] for i, b in enumerate(payload)))
        def read_exact(size):
            result = b""
            while len(result) < size:
                part = connection.recv(size - len(result))
                assert part
                result += part
            return result
        frame = read_exact(2)
        assert frame[0] == 0x82 and not frame[1] & 0x80
        length = frame[1] & 127
        if length == 126:
            length = struct.unpack(">H", read_exact(2))[0]
        elif length == 127:
            length = struct.unpack(">Q", read_exact(8))[0]
        assert length <= 4 + 32768 + 1048576
        payload = read_exact(length)
        header_length = struct.unpack(">I", payload[:4])[0]
        response = json.loads(payload[4:4 + header_length])
        assert response["type"] == "authenticated" and response["status"] == 200
        return connection
    except BaseException:
        connection.close()
        raise

def run(base, secret):
    opener = urllib.request.build_opener(NoRedirect())
    def request(method, path, value=None, headers=None):
        body = None if value is None else json.dumps(value).encode()
        req = urllib.request.Request(base.rstrip("/") + path, data=body, method=method,
                                     headers={"Content-Type": "application/json", **(headers or {})})
        try:
            response = opener.open(req, timeout=10)
        except urllib.error.HTTPError as response:
            return response.code, json.loads(response.read())
        with response:
            return response.status, json.loads(response.read())
    status, value = request("GET", "/api/web-ui/bootstrap")
    assert status == 200 and value == {"mode": "attached", "protocolVersion": 1, "transport": "websocket"}
    assert request("POST", "/api/web-ui/login", {"secret": secret, "protocolVersion": 4})[0] == 426
    assert request("POST", "/api/web-ui/login", {"secret": "fmcp_invalid", "protocolVersion": 1})[0] == 401
    assert request("GET", "/api/web-ui/session")[0] == 426
    status, value = request("POST", "/api/web-ui/login", {"secret": secret, "protocolVersion": 1})
    assert status == 200 and value["ok"] is True and len(value["sessionToken"]) == 32
    token = value["sessionToken"]
    assert request("GET", "/api/web-ui/platform/files/content?path=/nonexistent",
                   headers={"Cookie": "folderspan_web_ui_session=" + token})[0] == 401
    headers = {"X-FolderSpan-WebUi-Session": token, "X-FolderSpan-WebUi-Version": "1"}
    assert request("GET", "/api/web-ui/platform/files/roots", headers=headers)[0] == 426
    connection = authenticate_wss(base, token, value["host"]["fingerprint"])
    try:
        assert request("POST", "/api/web-ui/logout", headers=headers) == (200, True)
    finally:
        connection.close()
    assert request("POST", "/api/web-ui/logout", headers=headers)[0] == 401
    print("HTTP/WSS v1 compatibility probes passed")

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--base-url", required=True)
    p.add_argument("--secret-file", type=Path, required=True)
    a = p.parse_args()
    run(a.base_url, a.secret_file.read_text().strip())
