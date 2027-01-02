import http.server
import json
import re
import threading
import unittest

from rental.__main__ import read_settings
from rental.service import MINUTE
from rental.telegram import WORDS, Api, Bot, Trouble
from tests import test_service
from tests.test_service import CHOICES

ANN, BEN, OWNER = 11, 22, 99
TOKEN = "123456:" + "a" * 35


class FakeTelegram:
    def __init__(self):
        self.news, self.calls = [], []

    def call(self, method, what, patience=15):
        json.dumps(what)
        if method == "getUpdates":
            return [n for n in self.news if n["update_id"] >= what["offset"]]
        self.calls.append((method, what))
        return True


class BotTest(unittest.TestCase):
    """What is set up for the service is good for the bot too."""

    begin, game, until, state = (getattr(test_service.ServiceTest, n) for n in ("begin", "game", "until", "state"))
    demo, join, passes = (getattr(test_service.ServiceTest, n) for n in ("demo", "join", "passes"))

    def setUp(self):
        test_service.ServiceTest.setUp(self)
        self.config.page, self.config.help = "https://example.org/server/", "https://t.me/example"
        self.telegram = FakeTelegram()
        self.bot = Bot(self.service, self.telegram, OWNER)

    def news(self, **what):
        self.telegram.news.append({"update_id": len(self.telegram.news) + 1} | what)
        self.telegram.calls = []
        self.bot.look(0)
        return self.telegram.calls

    def tells(self, user, text, language="en", chat="private"):
        """What the bot answers to a message, and the buttons below it."""
        calls = self.news(message={"from": {"id": user, "language_code": language}, "chat": {"id": user, "type": chat}, "text": text})
        return self.shown(calls[-1]) if calls else None

    def presses(self, user, data):
        message = {"message_id": 5, "chat": {"id": user, "type": "private"}}
        calls = self.news(callback_query={"id": "q", "from": {"id": user}, "message": message, "data": data})
        self.assertEqual(calls[0][0], "answerCallbackQuery", "or the button turns for ever")
        return self.shown(calls[-1])

    def shown(self, call):
        buttons = [b for row in call[1].get("reply_markup", {}).get("inline_keyboard", []) for b in row]
        for b in buttons:
            self.assertLessEqual(len(b.get("callback_data", "").encode()), 64)
        return call[1]["text"], {b["text"]: b.get("callback_data") or b["url"] for b in buttons}

    def started(self, user, address="1.2.3.4"):
        """A demo by way of the bot's link; its number and its key."""
        link = self.presses(user, "demo")[1]["Choose the level and the password"]
        self.assertTrue(link.startswith("https://example.org/server/#t="))
        key = self.service.start_demo(address, CHOICES, link.partition("#t=")[2])
        self.until(lambda: self.state(key) == "waiting")
        return self.service._mine(key).id, key

    def test_both_languages_say_the_same_things(self):
        self.assertEqual(WORDS["en"].keys(), WORDS["ru"].keys())
        for name, text in WORDS["en"].items():
            places = [sorted(re.findall(r"{\w+}", said)) for said in (text, WORDS["ru"][name])]
            self.assertEqual(*places, name)
        self.assertIn("Серверы", self.tells(ANN, "/start", "ru-RU")[0])
        self.assertIn("Co-op", self.tells(ANN, "/start", None)[0])

    def test_what_telegram_asks_of_bots(self):
        for order in ("/terms", "/support", "/paysupport", "/support@some_bot"):
            self.assertNotIn("{", self.tells(ANN, order)[0])
        self.assertIn("https://t.me/example", self.tells(ANN, "/support")[0])
        self.assertEqual(self.tells(ANN, "/id")[0], str(ANN))

    def test_a_server_from_start_to_end(self):
        number, key = self.started(ANN)
        text, buttons = self.presses(ANN, "mine")
        self.assertEqual(buttons[CHOICES.name], f"s:{number}")
        text, buttons = self.presses(ANN, f"s:{number}")
        self.assertIn(f"example.org:{self.service._mine(key).port}", text)
        self.assertIn(CHOICES.password, text)
        self.assertIn("2", self.presses(ANN, buttons["Change level"])[1])
        levels = self.presses(ANN, f"w:{number}:2")[1]
        self.assertIn(f"l:{number}:2_2_deserted_base", levels.values())
        self.presses(ANN, next(iter(levels.values())))
        self.until(lambda: self.service.state(key)["level"].startswith("2_"))
        self.presses(ANN, f"r:{number}")
        self.assertIn("Stop the server for everybody?", self.presses(ANN, f"x:{number}")[0])
        self.assertEqual(self.state(key), "waiting", "only asked so far")
        self.presses(ANN, f"y:{number}")
        self.assertEqual(self.state(key), "ended")
        self.assertIn("ended", self.presses(ANN, f"s:{number}")[0])
        self.assertIn("no server", self.presses(ANN, "mine")[0])

    def test_kicks_the_one_who_was_shown(self):
        number, key = self.started(ANN)
        self.join(key, 1, "Zoë with a very long name indeed 123456789")
        self.join(key, 2, "Kim")
        players = self.presses(ANN, f"p:{number}")[1]
        kick = players["Kick Kim"]
        self.presses(ANN, kick)
        self.until(lambda: len(self.service.state(key)["players"]) == 1)
        self.join(key, 2, "Lee")
        self.assertIn("not there", self.presses(ANN, kick)[0])
        self.assertEqual(len(self.service.state(key)["players"]), 2)
        self.presses(ANN, next(d for t, d in players.items() if t.startswith("Kick Zoë") and "minutes" in t))
        self.until(lambda: [p["name"] for p in self.service.state(key)["players"]] == ["Lee"])

    def test_nobody_reaches_the_server_of_another(self):
        number, key = self.started(ANN)
        before = self.service.state(key)
        for press in ("s", "p", "r", "x", "y", "w", "l"):
            for who in (BEN, OWNER):
                text, buttons = self.presses(who, f"{press}:{number}" + (":2_2_deserted_base" if press == "l" else ""))
                self.assertNotIn(before["password"], text)
        self.assertEqual(self.service.state(key)["level"], before["level"])
        self.assertEqual(self.state(key), "waiting")
        self.assertIn("no server", self.presses(BEN, "mine")[0])

    def test_one_demo_for_an_account(self):
        number, key = self.started(ANN)
        self.assertIn("running", self.presses(ANN, "demo")[0])
        self.join(key)
        self.until(lambda: self.state(key) == "playing")
        self.presses(ANN, f"y:{number}")
        said = self.presses(ANN, "demo")[0]
        code = self.service.code(user=ANN)
        self.assertIn(code, said)
        self.assertNotIn(str(ANN), code)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_used")
        self.assertEqual(self.service.info("1.2.3.4")["code"], self.service.code(address="1.2.3.4"))
        self.assertIn("Nobody", self.tells(OWNER, "/free")[0])
        self.assertIn("Nobody", self.tells(OWNER, "/free %")[0])
        self.assertIn("may have", self.tells(OWNER, f"/free {code.upper()}")[0])
        self.assertIn("link", self.presses(ANN, "demo")[0])
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_used", "that is the other code")

    def test_a_link_is_good_once_and_not_for_ever(self):
        self.started(ANN)
        refused = lambda ticket: test_service.ServiceTest.refused(self, "old_ticket", self.service.start_demo, "5.5.5.5", CHOICES, ticket)
        first = self.service.ticket(BEN)
        second = self.service.ticket(BEN)
        self.time += 31 * MINUTE
        for ticket in (first, second, "nonsense", "", 5, [1], {}):
            refused(ticket)
        used = self.service.ticket(BEN)
        self.service.start_demo("6.6.6.6", CHOICES, used)
        refused(used)

    def test_what_only_the_owner_may(self):
        number, key = self.started(ANN)
        for order in ("/all", f"/end {number}", "/pause", "/free 12345678", "/owner"):
            self.assertIn("Co-op servers", self.tells(BEN, order)[0], "as any other word")
        self.assertEqual(self.state(key), "waiting")
        told = self.tells(OWNER, "/all")[0]
        self.assertIn(f"{number}: {CHOICES.name}", told)
        self.assertNotIn(CHOICES.password, told)
        self.tells(OWNER, "/pause")
        self.assertIn("No new servers", self.presses(BEN, "demo")[0])
        self.assertEqual(self.service.info("7.7.7.7")["demo"], "paused")
        test_service.ServiceTest.refused(self, "paused", self.service.start_demo, "7.7.7.7", CHOICES)
        self.assertEqual(self.state(key), "waiting", "those that run go on")
        self.tells(OWNER, "/go")
        self.assertEqual(self.service.info("7.7.7.7")["demo"], "free")
        for wrong in ("/end", "/end x", "/end 777", "/end -1", "/end " + "9" * 40):
            self.tells(OWNER, wrong)
        self.tells(OWNER, f"/end {number}")
        self.assertEqual(self.state(key), "ended")
        self.assertEqual(self.tells(OWNER, "/all")[0], "No servers.")

    def test_without_an_owner_nobody_is_one(self):
        self.bot.owner = None
        self.assertIn("Co-op servers", self.tells(OWNER, "/all")[0])

    def test_nonsense_breaks_nothing(self):
        number, _ = self.started(ANN)
        for data in ("", ":", "s", "s:", "s:x", "s:-1", "s:" + "9" * 40, "s:\u0665", f"k:{number}", f"k:{number}:1", f"b:{number}:x:y:z", f"l:{number}", f"l:{number}:no", f"w:{number}:9", "zz:1:2"):
            self.presses(ANN, data)
        self.assertIsNone(self.tells(ANN, "/start", chat="group"))
        self.assertIsNotNone(self.tells(ANN, ""))
        with self.assertLogs("rental", "ERROR"):
            self.news(message={"chat": {"type": "private"}})
        self.assertIsNotNone(self.tells(ANN, "/start"), "the next one is answered")

    def test_a_flood_is_not_answered(self):
        answers = [self.tells(BEN, "/start") for _ in range(60)]
        self.assertIsNone(answers[-1])
        self.assertIn("Not so fast", self.presses(BEN, "mine")[0])
        self.assertIsNotNone(self.tells(ANN, "/start"))


class ApiTest(unittest.TestCase):
    def setUp(self):
        heard = self.heard = []

        class Telegram(http.server.BaseHTTPRequestHandler):
            def do_POST(self):
                what = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
                method = self.path.rpartition("/")[2]
                heard.append((self.path, what))
                code, answer = {
                    "getMe": (200, b'{"ok": true, "result": {"id": 1}}'),
                    "sendMessage": (403, b'{"ok": false, "description": "Forbidden: bot was blocked by the user"}'),
                    "broken": (502, b"<html>"),
                }.get(method, (200, b"[]"))
                self.send_response(code)
                self.send_header("Content-Length", str(len(answer)))
                self.end_headers()
                self.wfile.write(answer)

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Telegram)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.api = Api(TOKEN, f"http://127.0.0.1:{self.server.server_address[1]}")

    def test_asks_and_hears(self):
        self.assertEqual(self.api.call("getMe", {"a": "ж"}), {"id": 1})
        self.assertEqual(self.heard, [(f"/bot{TOKEN}/getMe", {"a": "ж"})])

    def test_trouble_never_names_the_token(self):
        for method, why in (("sendMessage", "blocked by the user"), ("broken", "502"), ("strange", "TypeError")):
            with self.assertRaises(Trouble) as trouble:
                self.api.call(method, {})
            self.assertIn(why, str(trouble.exception))
            self.assertNotIn(TOKEN, repr(trouble.exception))
        with self.assertRaises(Trouble) as trouble:
            Api(TOKEN, "http://127.0.0.1:1").call("getMe", {}, 2)
        self.assertNotIn(TOKEN, repr(trouble.exception))
        for wrong in ("", "abc", TOKEN + "\n", TOKEN + " x"):
            with self.assertRaises(ValueError) as refused:
                Api(wrong)
            self.assertNotIn("aaaa", str(refused.exception))

    def test_the_settings(self):
        base = 'program="a"\ndata="b"\nwork="c"\nhost="d"\n'
        read_settings(base + 'page="https://example.org/"\ntelegram_token_file="x"\ntelegram_owner=5')
        for wrong in ('telegram_token_file="x"', 'page="http://example.org/"\ntelegram_token_file="x"', 'telegram_owner="5"', "telegram_owner=true", 'telegram_token="x"'):
            with self.assertRaises(SystemExit):
                read_settings(base + wrong)
