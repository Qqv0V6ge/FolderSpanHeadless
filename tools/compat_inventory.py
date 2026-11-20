"""Inventory literal routes/selectors in the immutable upstream host bridge."""
import argparse
import hashlib
import json
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
PREFIXES = {
    "WebUiPlatform.jvm.kt": "",
    "WebUiNetworkPlatform.kt": "/networks",
    "WebUiStoragePlatform.kt": "/storage",
    "WebUiStorageContentPlatform.kt": "/storage/content/",
    "WebUiStorageAdvancedPlatform.kt": "/networks/advanced/",
    "WebUiDevicePlatform.kt": "/devices/",
    "WebUiOfficialSignaling.kt": "/devices/",
    "WebUiDeviceStreams.kt": "/devices/",
    "WebUiHttpListener.jvm.kt": "/listeners",
    "WebUiOutboundHttp.jvm.kt": "/http",
    "WebUiCompression.jvm.kt": "/compression",
}

def generate(source):
    records = []
    for name, prefix in PREFIXES.items():
        relative = Path("core/src/jvmMain/kotlin/com/folderspan/service/webui") / name
        text = (source / relative).read_text()
        sha = hashlib.sha256(text.encode()).hexdigest()
        if name == "WebUiCompression.jvm.kt":
            for method, path in [("POST","/compression"),("GET","/compression"),("PUT","/compression"),("POST","/compression/finish")]:
                records.append({"kind":"route","method":method,"path":"/api/web-ui/platform"+path,"source":str(relative),"line":text[:text.index('if (request.method == "POST"' if method=="POST" and path=="/compression" else '"'+method+'" ->')].count("\n")+1,"sha256":sha,"implemented":True})

        for match in re.finditer(r'"(GET|POST|PUT|DELETE)"\s+(?:to\s+|&& operation ==\s+)"([^"]*)"', text):
            method, suffix = match.groups()
            path = "/api/web-ui/platform" + prefix + suffix
            if name == "WebUiCompression.jvm.kt":
                continue
            records.append({"kind": "route", "method": method, "path": path,
                            "source": str(relative), "line": text[:match.start()].count("\n") + 1,
                            "sha256": sha, "implemented": name in {"WebUiPlatform.jvm.kt", "WebUiOfficialSignaling.kt"}})
        for line, value in enumerate(text.splitlines(), 1):
            selectors = re.findall(r'operation\s*==\s*"([a-z][a-z0-9-]*)"', value)
            if "->" in value:
                selectors += re.findall(r'"([a-z][a-z0-9-]*)"', value.split("->")[0])
            for selector in sorted(set(selectors)):
                records.append({"kind": "selector", "selector": selector, "source": str(relative),
                                "line": line, "sha256": sha, "implemented": False})
    assert {Path(record["source"]).name for record in records} == set(PREFIXES), "A bridge source has no inventory records"
    return records

if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--upstream", type=Path, required=True)
    a = p.parse_args()
    records = generate(a.upstream)
    dest = ROOT / "compatibility"
    dest.mkdir(exist_ok=True)
    (dest / "routes.json").write_text(json.dumps(records, ensure_ascii=False, indent=2) + "\n")
    print(f"Inventoried {len(records)} literal routes/selectors; dynamic contracts require the capability matrix")
