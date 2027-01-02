import http.client
import json
import sys
import tempfile
import threading
import unittest
from pathlib import Path

from rental.__main__ import EXAMPLE, read_settings, the_secret
from rental.service import Config, Service
from rental.web import Limit, Server
from tests.test_choices import GOOD

FAKE = [sys.executable, str(Path(__file__).with_name("fake_game.py"))]
JSON = {"Content-Type": "application/json"}


class WebTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.service = Service(Config(program=FAKE, work=Path(folder.name), secret=b"s", stopping=0.5, memory_to_spare=0))
        self.addCleanup(lambda: self.service.close())
        self.server = Server(("127.0.0.1", 0), self.service)
        threading.Thread(target=self.server.serve_forever, args=(0.02,), daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def ask(self, method, path, body=None, headers=None):
        line = http.client.HTTPConnection(*self.server.server_address, timeout=10)
        if body is not None and not isinstance(body, (str, bytes)):
            body = json.dumps(body)
        line.request(method, path, body, headers or {})
        answer = line.getresponse()
        data = json.loads(answer.read())
        line.close()
        return answer.status, data

    def test_a_demo_and_its_panel(self):
        status, info = self.ask("GET", "/server/api/info")
        self.assertEqual((status, info["demo"], info["minutes"]), (200, "free", 15))
        self.assertEqual(info["levels"][0], ["1_1_jungle", "1-1 Jungle"])
        status, made = self.ask("POST", "/server/api/demo", GOOD, JSON)
        self.assertEqual(status, 200)
        mine = {"X-Server-Key": made["key"]}
        status, state = self.ask("GET", "/server/api/server", headers=mine)
        self.assertEqual((status, state["state"], state["name"]), (200, "starting", "Anna's game"))
        self.assertEqual(self.ask("POST", "/server/api/server/restart", {}, JSON | mine), (409, {"error": "starting"}))
        self.assertEqual(self.ask("POST", "/server/api/demo", GOOD, JSON), (403, {"error": "demo_running"}))
        self.assertEqual(self.ask("POST", "/server/api/server/stop", {}, JSON | mine), (200, {}))
        self.assertEqual(self.ask("GET", "/server/api/server", headers=mine)[1]["why"], "stopped")
        kick = {"seat": 1, "name": "Ann", "for_a_while": True}
        self.assertEqual(self.ask("POST", "/server/api/server/kick", kick, JSON | mine), (410, {"error": "ended"}))

    def test_what_is_turned_away(self):
        demo = "/server/api/demo"
        bad = (400, {"error": "bad_request"})
        self.assertEqual(self.ask("POST", demo, GOOD), bad, "a form of another page")
        self.assertEqual(self.ask("POST", demo, GOOD, {"Content-Type": "text/plain"}), bad)
        for body in ("", "{", "[]", "3", b"\xff\xfe", "[" * 4000, json.dumps(GOOD | {"x": "y" * 4096})):
            self.assertEqual(self.ask("POST", demo, body, JSON), bad, body[:20])
        self.assertEqual(self.ask("POST", demo, GOOD | {"level": "x"}, JSON), (400, {"error": "bad_level"}))
        for path in ("/", "/server/", "/server/api/", "/server/api/demo", "/server/api/../secret", "/server/server.js"):
            self.assertEqual(self.ask("GET", path)[0], 404, path)
        for key in ("", "x", "../", "' OR 1=1"):
            self.assertEqual(self.ask("GET", "/server/api/server", headers={"X-Server-Key": key})[0], 404)
        self.assertEqual(self.service.store.running(), [])

    def test_who_asks_is_what_the_web_server_says(self):
        mine = JSON | {"X-Forwarded-For": "9.9.9.9, 1.2.3.4"}
        self.assertEqual(self.ask("POST", "/server/api/demo", GOOD, mine)[0], 200)
        for made_up in ("1.2.3.4", "8.8.8.8, 1.2.3.4"):
            self.assertEqual(self.ask("GET", "/server/api/info", headers={"X-Forwarded-For": made_up})[1]["demo"], "demo_running")
        self.assertEqual(self.ask("GET", "/server/api/info", headers={"X-Forwarded-For": "1.2.3.4, 8.8.8.8"})[1]["demo"], "free")

    def test_too_many_requests(self):
        answers = [self.ask("POST", "/server/api/demo", "{", JSON)[0] for _ in range(21)]
        self.assertEqual(answers, [400] * 20 + [429])
        other = JSON | {"X-Forwarded-For": "4.4.4.4"}
        self.assertEqual(self.ask("POST", "/server/api/demo", "{", other)[0], 400, "others are not held up")
        self.assertEqual(self.ask("GET", "/server/api/info")[0], 200)
        now = [0.0]
        limit = Limit(1, lambda: now[0])
        self.assertEqual([limit.allows("a"), limit.allows("a"), limit.allows("b")], [True, False, True])
        now[0] = 60.0
        self.assertTrue(limit.allows("a"))


class SettingsTest(unittest.TestCase):
    def test_the_settings(self):
        self.assertEqual(read_settings(EXAMPLE)["host"], "example.org")
        for text in (EXAMPLE + "\nmost_demo = 1", 'host = "x"'):
            with self.assertRaises(SystemExit):
                read_settings(text)

    def test_the_secret_stays_the_same(self):
        with tempfile.TemporaryDirectory() as folder:
            work = Path(folder) / "new"
            secret = the_secret(work)
            self.assertEqual(len(secret), 32)
            self.assertEqual(the_secret(work), secret)
            (work / "secret").write_bytes(b"")
            with self.assertRaises(SystemExit):
                the_secret(work)
