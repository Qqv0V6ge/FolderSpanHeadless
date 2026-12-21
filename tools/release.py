"""Record a tagged Headless portable release and its paired Web artifacts."""

import hashlib
import json
import os
from pathlib import Path
import re
import sys
import tomllib

tag = os.environ["GITHUB_REF_NAME"]
commit = os.environ["GITHUB_SHA"]
semver_tag = r"v(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
sha = r"[a-f0-9]{40}"
if not re.fullmatch(semver_tag, tag) or not re.fullmatch(sha, commit):
    raise SystemExit("Headless release requires a stable tag and a full commit SHA.")

config = json.loads(Path("release-inputs.json").read_text(encoding="utf-8"))
if (not all(re.fullmatch(sha, config.get(key) or "") for key in ("clientCommit", "docsCommit"))
        or config.get("webKind") not in {"js", "wasm"}):
    raise SystemExit("Pin the reviewed documentation commit, companion client commit and Web kind in release-inputs.json.")

if sys.argv[1:] == ["prepare"]:
    version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
    if tag != f"v{version}":
        raise SystemExit("Headless tag must match Cargo.toml.")
    with Path(os.environ["GITHUB_OUTPUT"]).open("a", encoding="utf-8") as output:
        output.write(f"client={config['clientCommit']}\ndocs={config['docsCommit']}\nkind={config['webKind']}\n")
elif len(sys.argv) == 3 and sys.argv[1] == "lock":
    directory = Path(sys.argv[2])
    upstream = json.loads((directory / "upstream.lock.json").read_text(encoding="utf-8"))
    pro = config.get("hostCommit") is not None
    expected_host = config["hostCommit"] if pro else commit
    web = upstream.get("proWeb" if pro else "web", {})
    if (upstream.get("upstreamCommit") != config["clientCommit"]
            or upstream.get("hostCommit") != expected_host or config["webKind"] not in web
            or (pro and upstream.get("headlessProCommit") != commit)):
        raise SystemExit("The Web lock does not match the release source commits and Web kind.")
    archives = sorted(file for file in directory.iterdir() if file.name.endswith((".zip", ".tar.gz")))
    if not archives:
        raise SystemExit("No Headless portable packages were produced.")
    assets = []
    for archive in archives:
        with archive.open("rb") as stream:
            assets.append({"name": archive.name, "sha256": hashlib.file_digest(stream, "sha256").hexdigest()})
    result = {"product": "headless-pro" if pro else "headless", "version": tag[1:], "tag": tag, "commit": commit,
              "repository": os.environ["GITHUB_REPOSITORY"], "compatibility": upstream,
              "docs": {"repository": "Qqv0V6ge/file-manager-docs", "commit": config["docsCommit"]}, "assets": assets}
    (directory / "release-lock.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
else:
    raise SystemExit("Usage: release.py prepare | lock ASSET_DIRECTORY")
