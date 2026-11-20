"""Seal and verify an externally built, pinned FolderSpan Web distribution."""
import argparse
import hashlib
import json
from pathlib import Path
import shutil

ROOT = Path(__file__).resolve().parents[1]
MANIFEST = "folderspan-web-artifact.json"

def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()

def inventory(root):
    files = {}
    for path in sorted(root.rglob("*")):
        if path.is_symlink():
            raise ValueError("Web artifacts cannot contain symbolic links")
        if path.is_file() and path != root / MANIFEST:
            files[path.relative_to(root).as_posix()] = digest(path)
    if "index.html" not in files:
        raise ValueError("Web artifact has no index.html")
    return files

def verify(root, lock):
    manifest = json.loads((root / MANIFEST).read_text())
    if manifest["upstreamCommit"] != lock["upstreamCommit"] or manifest["protocolVersion"] != 1:
        raise ValueError("Web artifact does not match the pinned protocol/source")
    edition = manifest.get("edition", "standard")
    if edition == "pro":
        if not lock.get("proCommit") or manifest.get("proCommit") != lock["proCommit"]:
            raise ValueError("Web artifact does not match the pinned Pro source")
        pins = lock.get("proWeb", {})
    elif edition == "standard":
        pins = lock.get("web", {})
    else:
        raise ValueError("Unknown Web artifact edition")
    actual = inventory(root)
    if manifest["files"] != actual:
        raise ValueError("Web artifact checksum mismatch, missing or extra file")
    tree_hash = hashlib.sha256(json.dumps(actual, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    pin = pins.get(manifest["kind"])
    if not pin or pin["treeSha256"] != tree_hash:
        raise ValueError("Web artifact is not pinned in upstream.lock.json")
    return manifest

def seal(source, output, kind, edition="standard"):
    source = source.resolve()
    output = output.resolve()
    if source == output or source in output.parents or output in source.parents or output.exists():
        raise ValueError("Output must be a new directory outside the source")
    files = inventory(source)
    lock_path = ROOT / "upstream.lock.json"
    lock = json.loads(lock_path.read_text())
    manifest = {"version": 1, "upstreamCommit": lock["upstreamCommit"], "protocolVersion": 1,
                "kind": kind, "edition": edition, "files": files}
    if edition == "pro":
        manifest["proCommit"] = lock["proCommit"]
    shutil.copytree(source, output)
    (output / MANIFEST).write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
    tree_hash = hashlib.sha256(json.dumps(files, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
    lock.setdefault("proWeb" if edition == "pro" else "web", {})[kind] = {
        "treeSha256": tree_hash, "fileCount": len(files)
    }
    verify(output, lock)
    lock_path.write_text(json.dumps(lock, ensure_ascii=False, indent=2) + "\n")
    return tree_hash

if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path)
    parser.add_argument("--output", type=Path, default=ROOT / "web-ui")
    parser.add_argument("--kind", choices=["js", "wasm"], default="js")
    parser.add_argument("--edition", choices=["standard", "pro"], default="standard")
    parser.add_argument("--verify", type=Path)
    args = parser.parse_args()
    if args.verify:
        verify(args.verify, json.loads((ROOT / "upstream.lock.json").read_text()))
        print("Web artifact verified")
    elif args.source:
        print(seal(args.source, args.output, args.kind, args.edition))
    else:
        parser.error("--source or --verify is required")
