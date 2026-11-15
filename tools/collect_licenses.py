"""Collect Cargo dependency license texts without shipping dependency source trees."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
def main(target):
    metadata = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", target], cwd=ROOT))
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    selected = set()
    pending = [metadata["resolve"]["root"]]
    while pending:
        node = pending.pop()
        if node in selected:
            continue
        selected.add(node)
        pending.extend(dep["pkg"] for dep in nodes[node]["deps"] if any(kind["kind"] != "dev" for kind in dep["dep_kinds"]))
    output = ROOT / ".cache/third-party-licenses" / target
    output.mkdir(parents=True, exist_ok=True)
    index = []
    for package in metadata["packages"]:
        if package["id"] not in selected or package["name"] == "folderspan-headless-rust":
            continue
        source = Path(package["manifest_path"]).parent
        dest = output / (package["name"] + "-" + package["version"])
        dest.mkdir(exist_ok=True)
        texts = []
        for path in sorted(source.rglob("*")):
            if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
                relative = path.relative_to(source)
                target = dest / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(path, target)
                texts.append(relative.as_posix())
        if not texts and package["name"] == "yasna" and package["version"] == "0.5.2":
            # shortcut: yasna 0.5.2 omits separate license files; review this override when upgrading it.
            shutil.copy2(ROOT / "LICENSE", dest / "LICENSE-APACHE")
            notice = (source / "src/lib.rs").read_text().split("\n\n", 1)[0]
            (dest / "NOTICE").write_text(notice + "\n")
            texts = ["LICENSE-APACHE", "NOTICE"]
        if not texts:
            raise ValueError("License texts missing for " + package["name"])
        index.append({"name": package["name"], "version": package["version"], "license": package["license"], "texts": texts})
    (output / "index.json").write_text(json.dumps(index, indent=2) + "\n")
    print(f"Collected licenses for {len(index)} packages")
if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True)
    main(parser.parse_args().target)
