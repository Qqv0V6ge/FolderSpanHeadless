import json
from pathlib import Path
import sys
import unittest
import urllib.error
import urllib.parse
import urllib.request

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
from browser_fixture import login_ui
from nextcloud_peer import peer


class BrowserAuthorizationTests(unittest.TestCase):
    def test_browser_confirmation_gates_poll_without_changing_default_peer(self):
        for require in (False, True):
            with self.subTest(require=require), peer(login_ui) as (base, state, _, _, _):
                state["browserApprovalRequired"] = require
                state["browserApproved"] = []
                request = urllib.request.Request(base + "/nc/index.php/login/v2", data=b"",
                                                 headers={"User-Agent": "FolderSpan"})
                with urllib.request.urlopen(request, timeout=3) as response:
                    flow = json.load(response)
                poll = urllib.request.Request(flow["poll"]["endpoint"],
                    data=urllib.parse.urlencode({"token": flow["poll"]["token"]}).encode())
                with self.assertRaises(urllib.error.HTTPError) as error:
                    urllib.request.urlopen(poll, timeout=3)
                self.assertEqual(error.exception.code, 404)
                error.exception.close()
                if require:
                    with self.assertRaises(urllib.error.HTTPError) as error:
                        urllib.request.urlopen(poll, timeout=3)
                    self.assertEqual(error.exception.code, 404)
                    error.exception.close()
                    with urllib.request.urlopen(flow["login"], timeout=3) as response:
                        self.assertIn(b"Authorize test account", response.read())
                    approve = flow["login"].replace("/login/test?", "/login/approve?")
                    with urllib.request.urlopen(urllib.request.Request(approve, data=b""), timeout=3) as response:
                        self.assertEqual(response.status, 200)
                with urllib.request.urlopen(poll, timeout=3) as response:
                    self.assertEqual(json.load(response)["loginName"], "alice@example.test")
                self.assertFalse(state["failures"])
