"""Run the same local file contract against the pinned JVM and Rust hosts on Linux."""
import argparse
import grp
import http.client
from pathlib import Path
import pwd
import socket
import tempfile
from types import SimpleNamespace
from urllib.parse import urlencode, urlsplit

from benchmark_hosts import BASE, ROOT, host
from platform_conformance import Runtime


def check(runtime, directory):
    directory.mkdir()
    sample = directory / "note.txt"
    data = b"local file parity"
    sample.write_bytes(data)
    readonly = directory / "read-only.txt"
    readonly.write_bytes(data)
    readonly.chmod(0o444)
    child = directory / "sample.dir"
    child.mkdir()
    for name in ("picture.JPG", "no-extension", "other.unknown", ".HIDDEN", "trailing."):
        (directory / name).touch()

    def command(method, op, payload=None, status=200, **query):
        path = "/files/" + op + ("?" + urlencode(query) if query else "")
        return runtime.command(method, path, payload, status=status)

    def content(status, expected, **query):
        endpoint = urlsplit(runtime.base)
        connection = http.client.HTTPConnection(endpoint.hostname, endpoint.port, timeout=10)
        try:
            connection.request(
                "GET",
                "/api/web-ui/platform/files/content?" + urlencode({"path": sample, **query}),
                headers={"X-FolderSpan-WebUi-Session": runtime.token, "X-FolderSpan-WebUi-Version": "1"},
            )
            response = connection.getresponse()
            body = response.read()
            assert response.status == status, (query, response.status)
            if status == 200:
                assert body == expected, query
        finally:
            connection.close()

    handle = command("POST", "directories", {"path": str(directory)})["id"]
    listing = command("GET", "directories", handle=handle)
    assert listing["finished"] and not listing["issues"]
    entries = {entry["name"]: entry["mineType"] for entry in listing["entries"]}
    assert entries == {
        "note.txt": ".txt", "read-only.txt": ".txt", "sample.dir": "", "picture.JPG": ".jpg",
        "no-extension": "", "other.unknown": ".unknown", ".HIDDEN": ".hidden", "trailing.": "",
    }, entries
    for target, size in ((sample, len(data)), (child, -1)):
        details = command("GET", "details", path=target)
        st = target.stat()
        assert details["size"] == size, details
        assert details["user"] == pwd.getpwuid(st.st_uid).pw_name, details
        assert details["userGroup"] == grp.getgrgid(st.st_gid).gr_name, details
        assert details["permissions"] == st.st_mode & 0o777, details

    def set_time(path, millis, status=200):
        return command("POST", "set-modified-time", {"path": str(path), "millis": millis}, status=status)

    mtime = 1_600_000_500_000
    for target in (sample, readonly, child):
        assert set_time(target, mtime) is True
        assert target.stat().st_mtime_ns // 1_000_000 == mtime
    for millis in (0, -1):
        set_time(sample, millis, status=400)
        assert sample.stat().st_mtime_ns // 1_000_000 == mtime
    link = directory / "link"
    link.symlink_to(sample)
    set_time(link, mtime + 1_000, status=403)
    assert sample.stat().st_mtime_ns // 1_000_000 == mtime

    assert command("GET", "directory-writable", path=sample) is False
    assert command("GET", "directory-writable", path=child) is True
    assert command("GET", "canonical", path=child / "absent" / "file", allowMissing="true") is None
    assert command("GET", "canonical", path=child / "file", allowMissing="true") == str(child.resolve() / "file")
    command("POST", "directories", {"path": str(child)}, status=400, includeDirectoryEntryCount="invalid")
    handle = command("POST", "directories", {"path": str(directory)}, includeDirectoryEntryCount="false")["id"]
    entries = command("GET", "directories", handle=handle)["entries"]
    assert next(entry for entry in entries if entry["name"] == child.name)["size"] == -1

    assert command("POST", "mkdirs", {"path": str(sample)}) is True
    assert sample.read_bytes() == data
    nested = child / "new" / "deeper"
    for _ in range(2):
        assert command("POST", "mkdirs", {"path": str(nested)}) is True
        assert nested.is_dir()
    content(200, data, offset="invalid", length="invalid")
    content(200, data[1:5], offset=1, length=4)
    content(400, b"", offset=-1)
    content(400, b"", length=0)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jvm-distribution", type=Path, required=True)
    parser.add_argument("--rust-binary", type=Path, required=True)
    args = parser.parse_args()
    options = SimpleNamespace(binary=args.rust_binary.resolve(), web_root=ROOT / "web-ui",
                              jvm_distribution=args.jvm_distribution.resolve())
    with socket.socket() as probe:
        assert probe.connect_ex(("127.0.0.1", 12043)) != 0, "Port 12043 is already in use"
    with tempfile.TemporaryDirectory(prefix="local-file-contract-", dir=ROOT / ".cache") as temp:
        root = Path(temp)
        for name in ("jvm", "rust"):
            with host(name, root / name, options) as (_, secret, _):
                runtime = Runtime(BASE, secret)
                try:
                    check(runtime, root / (name + "-files"))
                finally:
                    runtime.close()
            print(f"{name}: file classification, attributes, timestamps, and path/range responses passed", flush=True)


if __name__ == "__main__":
    main()
