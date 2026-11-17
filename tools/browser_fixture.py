"""Private, synthetic browser acceptance hosts. Stop with SIGTERM or the private stop file."""
import contextlib
import json
import os
from pathlib import Path
import signal
import tempfile
import threading
from types import SimpleNamespace
import urllib.parse

from benchmark_hosts import host
from nextcloud_peer import peer
from smoke import start, stop

ROOT = Path(__file__).resolve().parents[1]
INFO = ROOT / ".cache/browser-fixture.json"


def login_ui(handler, parsed, body, state, base, *_):
    if parsed.path not in ("/nc/login/test", "/nc/login/approve"):
        return False
    flow = urllib.parse.parse_qs(parsed.query).get("flow", [""])[0]
    token = "private-poll-" + flow
    if token not in state["polls"]:
        handler.send(404, {})
        return True
    if parsed.path.endswith("/approve"):
        assert handler.command == "POST"
        if token not in state["browserApproved"]:
            state["browserApproved"].append(token)
        content = b"<!doctype html><title>Authorized</title><h1>FolderSpan test authorization completed</h1>"
    else:
        assert handler.command == "GET"
        content = ('<!doctype html><html lang="en"><title>Nextcloud fixture authorization</title>'
                   '<h1>Authorize FolderSpan test account</h1><p>All account data is synthetic.</p>'
                   '<form method="post" action="/nc/login/approve?flow=' + flow + '">'
                   '<button type="submit">Authorize test account</button></form></html>').encode()
    handler.send(200, content, {"Content-Type": "text/html; charset=utf-8"})
    return True


def main():
    assert not INFO.exists(), "An earlier browser fixture must be stopped first"
    stopped = threading.Event()
    for number in (signal.SIGINT, signal.SIGTERM):
        signal.signal(number, lambda *_: stopped.set())
    with tempfile.TemporaryDirectory(prefix="browser-final-", dir=ROOT / ".cache") as temp, contextlib.ExitStack() as stack:
        root = Path(temp)
        files = root / "files"
        files.mkdir()
        (files / "原始文件.txt").write_text("FolderSpan browser fixture\n")
        (files / "目录").mkdir()
        (files / "目录/空文件").touch()
        (files / "尾部空格 ").write_bytes(b"literal filename")
        (files / "上传样本.bin").write_bytes(bytes(range(256)) * 32768)
        nextcloud, state, _, _, _ = stack.enter_context(peer(login_ui))
        state["browserApprovalRequired"] = True
        state["browserApproved"] = []
        info = {"pid": os.getpid(), "root": str(root), "files": str(files),
                "nextcloud": nextcloud + "/nc", "nextcloudControl": nextcloud + "/control",
                "stopFile": str(root / "stop")}
        for kind, web in (("js", ROOT / "web-ui"), ("wasm", ROOT / ".cache/web-ui-wasm-860e821f")):
            data = root / kind
            data.mkdir()
            environment = {**os.environ, "XDG_DATA_HOME": str(data / "xdg")}
            process, base, secret, _ = start(ROOT / "target/release/folderspan-headless-rust",
                                             data / "data", web, environment)
            stack.callback(stop, process)
            info[kind] = {"base": base, "secret": secret}
        args = SimpleNamespace(web_root=ROOT / "web-ui",
                               jvm_distribution=ROOT / ".cache/upstream/app/headlessRuntime/build/compose/binaries/main/app/FolderSpan-Runtime")
        _, secret, _ = stack.enter_context(host("jvm", root / "jvm", args))
        info["jvm"] = {"base": "http://127.0.0.1:12043", "secret": secret}
        descriptor = os.open(INFO, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(descriptor, "w") as stream:
            json.dump(info, stream)
        try:
            print(json.dumps({name: value["base"] for name, value in info.items() if isinstance(value, dict)}), flush=True)
            while not stopped.wait(.5) and not (root / "stop").exists():
                pass
        finally:
            INFO.unlink()


if __name__ == "__main__":
    main()
