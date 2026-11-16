"""Loopback S3 fixture with independent SigV4 verification; never a runtime dependency."""
import argparse
import hashlib
import hmac
import http.server
import json
import re
import threading
import urllib.parse
import xml.etree.ElementTree as ET
from xml.sax.saxutils import escape

DATA = bytes(range(256)) * 8192 + b"tail"
TOKEN = "temporary +/& token"
BUCKET = "fixture-bucket"
REGION = "test-region"
ACCESS = "fixture-access"
SECRET = "fixture-secret"

class Peer(http.server.ThreadingHTTPServer):
    daemon_threads = True
    def __init__(self):
        super().__init__(("127.0.0.1", 0), Handler)
        self.lock = threading.RLock()
        self.objects = {"中文 &.txt": DATA, ".hidden": b"h", "empty/": b"", "child/": b"",
                        "child/nested": b"nested", "tree/": b"", "tree/a": b"a", "tree/b": b"b",
                        "source": b"source", "conflict": b"conflict"}
        self.objects.update({f"paged/{i:03}.txt": b"x" for i in range(300)})
        self.uploads = {}
        self.hits = []
        self.failures = []
        self.counter = 0
    def state(self):
        with self.lock:
            return {"objects": {k: {"size": len(v), "sha256": hashlib.sha256(v).hexdigest()}
                                for k, v in self.objects.items()},
                    "uploads": {k: {"key": v["key"], "parts": sorted(v["parts"])}
                                for k, v in self.uploads.items()},
                    "hits": self.hits.copy(), "failures": self.failures.copy()}

class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def reply(self, status=200, body=b"", headers=None):
        self.send_response(status)
        self.send_header("Content-Length", str((headers or {}).get("Content-Length",len(body))))
        self.send_header("Connection", "close")
        for name, value in (headers or {}).items():
            if name.lower() != "content-length":
                self.send_header(name, value)
        self.end_headers()
        self.close_connection = True
        if self.command != "HEAD":
            try:
                self.wfile.write(body)
            except (BrokenPipeError, ConnectionResetError):
                pass
    def error(self, code, message):
        self.reply(code, f"<Error><Code>{message}</Code></Error>".encode())
    def verify(self):
        p = urllib.parse.urlsplit(self.path)
        parts = re.fullmatch(
            r"AWS4-HMAC-SHA256 Credential=([^/]+)/([^,]+), SignedHeaders=([^,]+), Signature=([0-9a-f]{64})",
            self.headers.get("Authorization", ""))
        assert parts, "missing SigV4"
        access, scope, names, signature = parts.groups()
        day, region, service, terminal = scope.split("/")
        assert (access, region, service, terminal) == (ACCESS, REGION, "s3", "aws4_request")
        date = self.headers["X-Amz-Date"]
        assert re.fullmatch(r"\d{8}T\d{6}Z", date) and day == date[:8]
        assert self.headers["X-Amz-Security-Token"] == TOKEN
        expected_names = ["host", "x-amz-content-sha256", "x-amz-date", "x-amz-security-token"]
        if self.headers.get("X-Amz-Copy-Source"):
            expected_names.append("x-amz-copy-source")
            assert self.headers["X-Amz-Content-SHA256"] == hashlib.sha256(b"").hexdigest()
        else:
            assert self.headers["X-Amz-Content-SHA256"] == "UNSIGNED-PAYLOAD"
        assert names.split(";") == sorted(expected_names)
        quote = lambda s: urllib.parse.quote(s, safe="-_.~")
        query = "&".join(quote(k) + "=" + quote(v) for k, v in
                         sorted(urllib.parse.parse_qsl(p.query, keep_blank_values=True)))
        headers = "".join(name + ":" + " ".join(self.headers[name].split()) + "\n"
                          for name in names.split(";"))
        canonical = "\n".join([self.command, p.path, query, headers, names,
                               self.headers["X-Amz-Content-SHA256"]])
        text = "\n".join(["AWS4-HMAC-SHA256", date, scope, hashlib.sha256(canonical.encode()).hexdigest()])
        key = ("AWS4" + SECRET).encode()
        for value in [day, region, service, terminal]:
            key = hmac.new(key, value.encode(), hashlib.sha256).digest()
        assert hmac.compare_digest(signature, hmac.new(key, text.encode(), hashlib.sha256).hexdigest()), "bad SigV4"
        prefix = "/base%20path/" + BUCKET
        assert p.path == prefix or p.path.startswith(prefix + "/"), "wrong endpoint or bucket"
        return urllib.parse.unquote(p.path[len(prefix):].lstrip("/")), dict(
            urllib.parse.parse_qsl(p.query, keep_blank_values=True))
    def listing(self, query):
        prefix = query.get("prefix", "")
        if prefix == "repeat/":
            return b"<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>same</NextContinuationToken></ListBucketResult>"
        if prefix == "malformed/":
            return b"<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>"
        if prefix == "outside/":
            return b"<ListBucketResult><IsTruncated>false</IsTruncated><Contents><Key>source</Key><Size>6</Size></Contents></ListBucketResult>"
        if prefix == "bad-parent/":
            raise ValueError("denied parent listing")
        delimiter = query.get("delimiter")
        prefixes = set()
        objects = []
        for key in sorted(self.server.objects):
            if not key.startswith(prefix):
                continue
            suffix = key[len(prefix):]
            if delimiter and delimiter in suffix:
                prefixes.add(prefix + suffix.split(delimiter)[0] + delimiter)
            else:
                objects.append(key)
        records = [("dir", key) for key in sorted(prefixes)] + [("file", key) for key in objects]
        offset = 0
        if query.get("continuation-token"):
            match = re.fullmatch(r"next (\d+) \+/&中", query["continuation-token"])
            assert match, "bad cursor"
            offset = int(match[1])
        count = min(128, int(query.get("max-keys", "128")))
        selected = records[offset:offset + count]
        next_offset = offset + len(selected)
        has_more = next_offset < len(records)
        text = ['<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/">',
                "<IsTruncated>" + str(has_more).lower() + "</IsTruncated>"]
        for kind, key in selected:
            if kind == "dir":
                text.append("<CommonPrefixes><Prefix>" + escape(key) + "</Prefix></CommonPrefixes>")
            else:
                text.append(f"<Contents><Key>{escape(key)}</Key><Size>{len(self.server.objects[key])}</Size>"
                            "<LastModified>2020-01-01T00:00:00Z</LastModified></Contents>")
        if has_more:
            text.append(f"<NextContinuationToken>{escape(f'next {next_offset} +/&中')}</NextContinuationToken>")
        text.append("</ListBucketResult>")
        return "".join(text).encode()
    def handle_request(self):
        try:
            if self.path == "/__state" and self.command == "GET":
                self.reply(body=json.dumps(self.server.state()).encode())
                return
            key, query = self.verify()
            length = int(self.headers.get("Content-Length", "0"))
            assert 0 <= length <= 32 * 1024 * 1024
            self.connection.settimeout(5)
            body = self.rfile.read(length)
            # A cancelled body is not a successful storage request.
            if len(body) != length:
                return
            with self.server.lock:
                self.server.hits.append({"method": self.command, "key": key, "query": query,
                                         "size": len(body), "copy": self.headers.get("X-Amz-Copy-Source", "")})
                if "uploadId" in query:
                    upload = self.server.uploads.get(query["uploadId"])
                    if not upload:
                        self.error(404, "NoSuchUpload")
                    elif self.command == "PUT":
                        part = int(query["partNumber"])
                        upload["parts"][part] = body
                        if key == "failed-multipart" and part == 2:
                            self.error(500, "UncertainPart")
                        else:
                            self.reply(headers={"ETag": '"' + hashlib.md5(body).hexdigest() + '"'})
                    elif self.command == "DELETE":
                        del self.server.uploads[query["uploadId"]]
                        self.reply(204)
                    elif self.command == "POST":
                        if key == "complete-error":
                            self.reply(body=b"<Error><Code>InvalidPart</Code></Error>")
                            return
                        root = ET.fromstring(body)
                        assert root.tag == "CompleteMultipartUpload"
                        result = []
                        for n, part in enumerate(root.findall("Part"), 1):
                            assert int(part.findtext("PartNumber")) == n
                            data = upload["parts"][n]
                            assert part.findtext("ETag") == '"' + hashlib.md5(data).hexdigest() + '"'
                            result.append(data)
                        self.server.objects[key] = b"".join(result)
                        del self.server.uploads[query["uploadId"]]
                        if key == "complete-uncertain":
                            self.error(500, "UncertainCommit")
                        else:
                            self.reply(body=b"<CompleteMultipartUploadResult><ETag>complete</ETag></CompleteMultipartUploadResult>")
                    else:
                        self.error(400, "BadUploadOperation")
                elif "uploads" in query and self.command == "POST":
                    self.server.counter += 1
                    identifier = f"upload {self.server.counter} +/&中"
                    self.server.uploads[identifier] = {"key": key, "parts": {}}
                    self.reply(body=f"<InitiateMultipartUploadResult><UploadId>{escape(identifier)}</UploadId></InitiateMultipartUploadResult>".encode())
                elif self.command == "GET" and query.get("list-type") == "2":
                    self.reply(body=self.listing(query))
                elif self.command == "HEAD":
                    if key in self.server.objects:
                        self.reply(headers={"Content-Length": str(len(self.server.objects[key]))})
                    else:
                        self.error(404, "NoSuchKey")
                elif self.command == "GET":
                    if key == "redirect":
                        self.reply(301, headers={"Location": "/outside/secret"})
                    elif key in self.server.objects:
                        self.reply(body=self.server.objects[key])
                    else:
                        self.error(404, "NoSuchKey")
                elif self.command == "PUT":
                    source = self.headers.get("X-Amz-Copy-Source")
                    if source:
                        if key == "copy-error" or key == "broken-tree/b":
                            self.reply(body=b"<Error><Code>CopyFailed</Code></Error>")
                            return
                        assert source.startswith(BUCKET + "/")
                        original = urllib.parse.unquote(source[len(BUCKET) + 1:])
                        if original not in self.server.objects:
                            self.error(404, "NoSuchKey")
                            return
                        self.server.objects[key] = self.server.objects[original]
                        self.reply(body=b"<CopyObjectResult><ETag>copy</ETag><LastModified>2020-01-01T00:00:00Z</LastModified></CopyObjectResult>")
                    else:
                        self.server.objects[key] = body
                        self.error(500, "UncertainWrite") if key == "uncertain" else self.reply()
                elif self.command == "DELETE":
                    self.server.objects.pop(key, None)
                    self.reply(204)
                else:
                    self.error(400, "UnsupportedOperation")
        except (BrokenPipeError, ConnectionResetError, TimeoutError):
            pass
        except BaseException as error:
            with self.server.lock:
                self.server.failures.append(str(error))
            self.error(500, "FixtureFailure")
    do_GET = do_HEAD = do_PUT = do_POST = do_DELETE = handle_request
    def log_message(self, *args):
        pass

def start():
    server = Peer()
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    return server, thread

if __name__ == "__main__":
    argparse.ArgumentParser().parse_args()
    server, thread = start()
    print(json.dumps({"port": server.server_port}), flush=True)
    try:
        threading.Event().wait()
    except KeyboardInterrupt:
        pass
    finally:
        server.shutdown()
        server.server_close()
        thread.join(timeout=2)
