import hashlib
import importlib.util
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import web_artifact
spec = importlib.util.spec_from_file_location("portable_package", Path(__file__).resolve().parents[1] / "tools/package.py")
portable = importlib.util.module_from_spec(spec)
spec.loader.exec_module(portable)

class ArtifactTests(unittest.TestCase):
    def test_missing_extra_and_tampered_files_are_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            (root / "index.html").write_text("fixed")
            files = web_artifact.inventory(root)
            tree = hashlib.sha256(json.dumps(files, sort_keys=True, separators=(",", ":")).encode()).hexdigest()
            lock = {"upstreamCommit": "pin", "web": {"js": {"treeSha256": tree}}}
            manifest = {"upstreamCommit": "pin", "protocolVersion": 1, "kind": "js", "files": files}
            (root / web_artifact.MANIFEST).write_text(json.dumps(manifest))
            web_artifact.verify(root, lock)
            (root / "extra").write_text("unexpected")
            with self.assertRaises(ValueError):
                web_artifact.verify(root, lock)
            (root / "extra").unlink()
            (root / "index.html").write_text("changed")
            with self.assertRaises(ValueError):
                web_artifact.verify(root, lock)
            (root / "index.html").unlink()
            with self.assertRaises(ValueError):
                web_artifact.verify(root, lock)

    def test_binary_target_must_match(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "binary"
            header = bytearray(64)
            header[:5] = b"\x7fELF\x02"
            header[18:20] = (62).to_bytes(2, "little")
            path.write_bytes(header)
            portable.validate_binary(path, "x86_64-unknown-linux-gnu")
            with self.assertRaises(ValueError):
                portable.validate_binary(path, "aarch64-unknown-linux-gnu")

if __name__ == "__main__":
    unittest.main()
