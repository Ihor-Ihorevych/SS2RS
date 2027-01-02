import http.server
import json
import re
import threading
import unittest
from unittest import mock

from rental.__main__ import read_settings
from rental.choices import Choices
from rental.service import MINUTE
from rental.telegram import WORDS, Api, Bot, Trouble
from tests import test_service
from tests.test_choices import GOOD
from tests.test_service import CHOICES

ANN, BEN, OWNER = 11, 22, 99
TOKEN = "123456:" + "a" * 35


class FakeTelegram:
    def __init__(self):
        self.news, self.calls, self.fails = [], [], {}

    def call(self, method, what, patience=15):
        json.dumps(what)
        if method == "getUpdates":
            return [n for n in self.news if n["update_id"] >= what["offset"]]
        self.calls.append((method, what))
        if method in self.fails:
            raise self.fails[method]
        return "https://t.me/$" + what["payload"] if method == "createInvoiceLink" else True


class BotTest(unittest.TestCase):
    """What is set up for the service is good for the bot too."""

    begin, game, until, state = (getattr(test_service.ServiceTest, n) for n in ("begin", "game", "until", "state"))
    demo, join, passes, refused = (getattr(test_service.ServiceTest, n) for n in ("demo", "join", "passes", "refused"))

    def setUp(self):
        test_service.ServiceTest.setUp(self)
        self.config.page, self.config.help = "https://example.org/server/", "https://t.me/example"
        self.telegram = FakeTelegram()
        self.bot = Bot(self.service, self.telegram, OWNER)

    def news(self, **what):
        self.telegram.news.append({"update_id": len(self.telegram.news) + 1} | what)
        self.telegram.calls = []
        self.bot.look(0)
        self.bot.work()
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
        self.ticket = link.partition("#t=")[2]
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

    def test_a_link_is_good_for_a_while(self):
        refused = lambda ticket: test_service.ServiceTest.refused(self, "old_ticket", self.service.start_demo, "5.5.5.5", CHOICES, ticket)
        first = self.service.ticket(BEN)
        second = self.service.ticket(BEN)
        self.time += 31 * MINUTE
        for ticket in (first, second, "nonsense", "", 5, [1], {}):
            refused(ticket)
        used = self.service.ticket(BEN)
        with mock.patch.object(self.service, "_start_game", side_effect=OSError("?")), self.assertLogs("rental"):
            self.refused("did_not_start", self.service.start_demo, "6.6.6.6", CHOICES, used)
        key = self.service.start_demo("6.6.6.6", CHOICES, used)
        self.assertEqual(len(self.service.servers_of(BEN)), 1, "it was not used up")
        self.refused("demo_running", self.service.start_demo, "7.7.7.7", CHOICES, used)
        self.until(lambda: self.state(key) == "waiting")
        self.join(key)
        self.until(lambda: self.state(key) == "playing")
        self.service.stop(key)
        self.refused("demo_used", self.service.start_demo, "7.7.7.7", CHOICES, used)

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
        press = {"id": "q", "from": {"id": BEN}, "message": {"message_id": 5, "chat": {"id": BEN, "type": "private"}}, "data": "mine"}
        self.assertEqual(self.news(callback_query=press), [], "an answer takes as long as what it refuses")
        self.assertIsNotNone(self.tells(ANN, "/start"))

    def test_presses_from_while_it_was_away(self):
        number, key = self.started(ANN)
        press = {"id": "q", "from": {"id": ANN}, "message": {"message_id": 5, "chat": {"id": ANN, "type": "private"}}, "data": f"y:{number}"}
        self.telegram.fails["answerCallbackQuery"] = Trouble("answerCallbackQuery: 400 Bad Request: query is too old and response timeout expired")
        self.news(callback_query=press)
        self.assertEqual(self.state(key), "waiting", "nobody waits for that any more")
        self.telegram.fails["answerCallbackQuery"] = Trouble("answerCallbackQuery: TimeoutError")
        self.assertEqual(self.news(callback_query=press)[-1][0], "editMessageText", "a slow line is another thing")
        self.assertEqual(self.state(key), "ended")

    def test_the_owners_end_is_not_the_players_fault(self):
        for _ in range(4):
            number, key = self.started(ANN)
            self.tells(OWNER, f"/end {number}")
            self.assertEqual(self.service.state(key)["why"], "stopped_by_owner")
            self.until(lambda: not self.service._games)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "free")

    def test_a_name_is_no_order(self):
        self.demo("5.5.5.5", Choices.read(GOOD | {"name": "/pause"}))
        self.assertNotIn("/", self.tells(OWNER, "/all")[0])

    # Stars

    def sells(self):
        self.config.rental = True

    def rents(self, payer=ANN, hours=1, stars=15):
        key = self.service.order_server("1.2.3.4", CHOICES, hours)
        return key, self.telegram.calls[-1][1]["payload"]

    def asks_to_pay(self, payer, payload, stars=15, currency="XTR", language="en"):
        ask = {"id": "p", "from": {"id": payer, "language_code": language}, "currency": currency, "total_amount": stars, "invoice_payload": payload}
        (method, answer), = self.news(pre_checkout_query=ask)
        self.assertEqual(method, "answerPreCheckoutQuery")
        self.assertEqual("error_message" in answer, not answer["ok"])
        return answer["ok"]

    def payment(self, payer, payload, charge="c1", stars=15):
        payment = {"currency": "XTR", "total_amount": stars, "invoice_payload": payload, "telegram_payment_charge_id": charge}
        return {"from": {"id": payer}, "chat": {"id": payer, "type": "private"}, "successful_payment": payment}

    def test_from_the_link_to_the_server(self):
        self.assertNotIn("Rent a server", self.tells(ANN, "/start")[1])
        self.assertIn("Nothing can be bought", self.tells(ANN, "/paysupport")[0])
        self.sells()
        self.assertIn("Rent a server", self.tells(ANN, "/start")[1])
        self.assertIn("1 hour costs 15 Stars, 24 hours cost 153", self.presses(ANN, "rent")[0])
        self.assertIn("come back by themselves", self.tells(ANN, "/paysupport")[0])
        self.assertIn("Telegram Stars", self.tells(ANN, "/terms")[0])
        key, payload = self.rents()
        method, what = self.telegram.calls[-1]
        self.assertEqual((method, what["currency"], what["provider_token"], [p["amount"] for p in what["prices"]]), ("createInvoiceLink", "XTR", "", [15]))
        self.assertTrue(len(what["title"]) <= 32 and len(what["description"]) <= 255 and len(what["payload"].encode()) <= 128)
        self.assertFalse(self.asks_to_pay(ANN, payload, currency="EUR"))
        self.assertFalse(self.asks_to_pay(ANN, "another"))
        self.assertTrue(self.asks_to_pay(ANN, payload))
        text, buttons = self.shown(self.news(message=self.payment(ANN, payload))[-1])
        self.assertIn("Thank you! 15 Stars", text)
        self.until(lambda: self.state(key) == "playing")
        number = self.service._mine(key).id
        self.assertIn("Add hours", self.presses(ANN, f"s:{number}")[1])
        hours = self.presses(ANN, f"h:{number}")[1]
        self.assertNotIn("24 h: 153 Stars", hours, "that would be 25")
        text, buttons = self.presses(ANN, hours["2 h: 30 Stars"])
        payload = buttons["Pay 30 Stars"].partition("$")[2]
        self.assertTrue(self.asks_to_pay(ANN, payload, 30))
        self.assertIn("2 h more", self.shown(self.news(message=self.payment(ANN, payload, "c2", 30))[-1])[0])
        self.assertGreater(self.service.state(key)["left"], 2.9 * 3600)

    def test_titles_fit(self):
        self.sells()
        for language in WORDS:
            for adds in (False, True):
                self.bot.invoice("x", 24, 153, language, adds)
                what = self.telegram.calls[-1][1]
                self.assertLessEqual(len(what["title"]), 32)
                self.assertLessEqual(len(what["description"]), 255)
        for words in WORDS.values():
            self.assertLessEqual(max(len(words[w]) for w in ("full", "paused", "too_many_hours", "order_over")), 200)

    def test_a_payment_is_asked_for_again_until_it_is_written_down(self):
        self.sells()
        key, payload = self.rents()
        self.assertTrue(self.asks_to_pay(ANN, payload))
        with mock.patch.object(self.service.store, "update_order", side_effect=OSError("the disk is full")), self.assertRaises(OSError):
            self.news(message=self.payment(ANN, payload))
        self.assertEqual(self.service.store.running(), [])
        self.bot.look(0)
        self.assertEqual(len(self.service.store.running()), 1)
        self.bot.look(0)
        self.news(message=self.payment(ANN, payload))
        self.assertEqual((len(self.service.store.running()), self.service.refunds()), (1, []), "told again, it does nothing")

    def test_a_payment_nobody_can_write_down_does_not_stand_in_the_way(self):
        self.sells()
        with mock.patch.object(self.service, "paid", side_effect=OSError("?")), self.assertLogs("rental", "ERROR") as logs:
            self.telegram.news.append({"update_id": 1, "message": self.payment(ANN, "x", "the-charge")})
            for _ in range(19):
                with self.assertRaises(OSError):
                    self.bot.look(0)
            self.telegram.fails["refundStarPayment"] = Trouble("refundStarPayment: TimeoutError")
            with self.assertRaises(Trouble):
                self.bot.look(0)
            self.telegram.fails, self.telegram.calls = {}, []
            self.bot.look(0)
        self.assertEqual(self.telegram.calls, [("refundStarPayment", {"user_id": ANN, "telegram_payment_charge_id": "the-charge"})])
        self.assertIsNotNone(self.tells(ANN, "/start"))

    def test_a_payment_waits_for_nobody(self):
        self.sells()
        key, payload = self.rents()
        for n in range(1, 30):
            press = {"id": "q", "from": {"id": BEN}, "message": {"message_id": 5, "chat": {"id": BEN, "type": "private"}}, "data": "mine"}
            self.telegram.news.append({"update_id": n, "callback_query": press})
        ask = {"id": "p", "from": {"id": ANN}, "currency": "XTR", "total_amount": 15, "invoice_payload": payload}
        self.telegram.news.append({"update_id": 30, "pre_checkout_query": ask})
        self.telegram.calls = []
        self.bot.look(0)
        self.assertEqual([c[0] for c in self.telegram.calls], ["answerPreCheckoutQuery"])
        self.bot.work()
        self.assertEqual(len(self.telegram.calls), 1 + 2 * 29)

    def test_stars_that_go_back(self):
        self.sells()
        self.telegram.fails = {"refundStarPayment": Trouble("refundStarPayment: TimeoutError")}
        with self.assertLogs("rental", "WARNING"):
            calls = self.news(message=self.payment(ANN, "nothing we know"))
        self.assertEqual(calls[0][0], "refundStarPayment")
        self.assertIn("They come back", self.shown(calls[-1])[0])
        self.bot.pay_back()
        self.assertEqual(len(calls), 2, "not at once again")
        self.assertEqual(len(self.service.refunds()), 1)
        self.bot._paid_back.clear()
        self.telegram.calls, self.telegram.fails = [], {}
        self.bot.pay_back()
        self.assertEqual(self.telegram.calls[0], ("refundStarPayment", {"user_id": ANN, "telegram_payment_charge_id": "c1"}))
        self.assertIn("gone back to you", self.telegram.calls[1][1]["text"])
        self.assertEqual(self.service.refunds(), [])
        self.telegram.fails = {"refundStarPayment": Trouble("refundStarPayment: 400 Bad Request: CHARGE_ALREADY_REFUNDED")}
        self.news(message=self.payment(ANN, "again", "c9"))
        self.assertEqual(self.service.refunds(), [])

    def test_the_owner_and_the_money(self):
        self.sells()
        self.assertEqual(self.tells(OWNER, "/paid")[0], "No payments.")
        key, payload = self.rents()
        self.assertTrue(self.asks_to_pay(ANN, payload))
        self.news(message=self.payment(ANN, payload))
        told = self.tells(OWNER, "/paid")[0]
        self.assertIn("1: 15 Stars for 1 h, served, server 1", told)
        self.assertNotIn(str(ANN), told.replace("15", ""))
        self.assertIn("Co-op servers", self.tells(ANN, "/refund 1")[0])
        for wrong in ("/refund", "/refund x", "/refund 99"):
            self.assertIn("no such payment", self.tells(OWNER, wrong)[0])
        self.assertIn("go back", self.tells(OWNER, "/refund 1")[0])
        self.assertEqual(len(self.service.refunds()), 1)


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
                    "busy": (429, b'{"ok": false, "description": "Too Many Requests", "parameters": {"retry_after": 1}}') if len(heard) < 2 else (200, b'{"result": 7}'),
                    "very_busy": (429, b'{"ok": false, "description": "Too Many Requests", "parameters": {"retry_after": 40}}'),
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
        Api(TOKEN, f"http://127.0.0.1:{self.server.server_address[1]}", test=True).call("getMe", {})
        self.assertEqual(self.heard[1][0], f"/bot{TOKEN}/test/getMe")

    def test_waits_when_telegram_says_so(self):
        self.assertEqual(self.api.call("busy", {}), 7)
        with self.assertRaises(Trouble) as trouble:
            self.api.call("very_busy", {})
        self.assertEqual((trouble.exception.wait, len(self.heard)), (40, 3))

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
        read_settings(base + 'page="https://example.org/"\ntelegram_token_file="x"\ntelegram_owner=5\ntelegram_test=true\nrental=true\nprices=[[24,10]]')
        for wrong in ('telegram_token_file="x"', 'page="http://example.org/"\ntelegram_token_file="x"', 'telegram_owner="5"', "telegram_owner=true", "telegram_test=1", 'telegram_token="x"', "rental=true", 'page="https://example.org/"\ntelegram_token_file="x"\nrental=1', "prices=[[24,0]]", "prices=[[12,5]]", "prices=[[12,5],[3,5],[24,1]]", "prices=5", "prices=[]", 'prices=[[24,"5"]]'):
            with self.assertRaises(SystemExit):
                read_settings(base + wrong)
