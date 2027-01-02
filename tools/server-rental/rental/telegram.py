"""The servers in Telegram: a bot that hands out the way to a demo, and controls the servers of whoever writes to it."""

import hashlib
import http.client
import json
import logging
import re
import threading
import urllib.error
import urllib.request

from .choices import LEVELS, Refused
from .service import Owned
from .web import Limit

log = logging.getLogger("rental")

WORDS = {
    "en": {
        "hello": "Co-op servers for SS2RS. They run on our machine, so nobody has to host.\n\nYou and your friends need your own copies of Serious Sam 2.",
        "demo": "Free demo, {minutes} minutes",
        "mine": "My servers",
        "open": "Choose the level and the password",
        "demo_how": "The demo is started on our page. This link is for you alone and works for half an hour; the server then appears here under \u201cMy servers\u201d.",
        "none": "You have no server running.",
        "choose": "Your servers:",
        "starting": "is starting",
        "waiting": "{left} left for the first player to join",
        "playing": "{left} left",
        "ended": "This server has ended.",
        "address": "Address",
        "password": "Password",
        "level": "Level",
        "loading": "a level is loading",
        "players": "Players",
        "nobody": "Nobody has joined yet.",
        "refresh": "Refresh",
        "change": "Change level",
        "restart": "Restart chapter",
        "stop": "Stop",
        "stop_ask": "Stop the server for everybody?",
        "yes": "Yes, stop it",
        "back": "Back",
        "world": "Which world?",
        "which": "Which level?",
        "kick": "Kick {name}",
        "ban": "Kick {name} for 10 minutes",
        "ban_note": "For those 10 minutes nobody new from the same home or phone network gets in either.",
        "done": "Done",
        "terms": "The servers are for playing Serious Sam 2 with SS2RS. You need your own copy of the game; we give out no game files. "
        "A demo is free, one for each person. We may stop a server that is misused or that endangers the machine. There is no warranty.\n\n"
        "We keep scrambled codes of your account number and your IP address, so that a demo stays one demo. Everything else about a server is deleted 30 days after it ends. "
        "The game's traffic is not encrypted: do not use a password you need elsewhere.",
        "support": "Questions or trouble: {help}\n\nTelegram's own support cannot help with this bot.",
        "paysupport": "Nothing can be bought here yet. Questions: {help}",
        "demo_used": "You have had your demo. If that is not so, tell us this code: {code}\n{help}",
        "demo_running": "Your demo is running: see \u201cMy servers\u201d.",
        "paused": "No new servers at the moment. Try again later.",
        "player_gone": "This player is not there any more.",
        "no_such_server": "This server is gone.",
        "too_fast": "Not so fast. Wait a minute.",
        "other": "That did not work. Try again.",
    },
    "ru": {
        "hello": "Серверы для кооператива в SS2RS. Они работают на нашей машине, поэтому никому не нужно быть хостом.\n\nВам и вашим друзьям нужны свои копии Serious Sam 2.",
        "demo": "Бесплатно на {minutes} минут",
        "mine": "Мои серверы",
        "open": "Выбрать уровень и пароль",
        "demo_how": "Пробная игра запускается на нашей странице. Эта ссылка только для вас и работает полчаса; потом сервер появится здесь, в «Мои серверы».",
        "none": "У вас нет работающего сервера.",
        "choose": "Ваши серверы:",
        "starting": "запускается",
        "waiting": "{left} осталось, чтобы подключился первый игрок",
        "playing": "осталось {left}",
        "ended": "Этот сервер закончил работу.",
        "address": "Адрес",
        "password": "Пароль",
        "level": "Уровень",
        "loading": "уровень загружается",
        "players": "Игроки",
        "nobody": "Пока никто не подключился.",
        "refresh": "Обновить",
        "change": "Сменить уровень",
        "restart": "Начать главу заново",
        "stop": "Остановить",
        "stop_ask": "Остановить сервер для всех?",
        "yes": "Да, остановить",
        "back": "Назад",
        "world": "Какой мир?",
        "which": "Какой уровень?",
        "kick": "Выгнать {name}",
        "ban": "Выгнать {name} на 10 минут",
        "ban_note": "Эти 10 минут не войдет и никто новый из той же домашней или мобильной сети.",
        "done": "Готово",
        "terms": "Серверы нужны, чтобы играть в Serious Sam 2 на движке SS2RS. Нужна своя копия игры: файлов игры мы не раздаем. "
        "Пробная игра бесплатна, одна на человека. Мы можем остановить сервер, если им злоупотребляют или он мешает работе машины. Гарантий нет.\n\n"
        "Мы храним зашифрованные отпечатки номера вашего аккаунта и IP-адреса, чтобы пробная игра была одна. Остальное о сервере удаляется через 30 дней после его конца. "
        "Данные игры передаются без шифрования: не берите пароль, который нужен вам где-то еще.",
        "support": "Вопросы и неполадки: {help}\n\nСлужба поддержки самого Telegram с этим ботом не поможет.",
        "paysupport": "Здесь пока ничего нельзя купить. Вопросы: {help}",
        "demo_used": "Пробная игра у вас уже была. Если это не так, назовите нам этот код: {code}\n{help}",
        "demo_running": "Ваша пробная игра уже идет: смотрите «Мои серверы».",
        "paused": "Сейчас новые серверы не запускаются. Попробуйте позже.",
        "player_gone": "Этого игрока там уже нет.",
        "no_such_server": "Этого сервера больше нет.",
        "too_fast": "Не так быстро. Подождите минуту.",
        "other": "Не получилось. Попробуйте еще раз.",
    },
}
OWNER_HELP = (
    "For you alone:\n/all \u2013 all servers\n/end NUMBER \u2013 stop one\n/free CODE \u2013 somebody may have a demo again\n/pause \u2013 no new servers\n/go \u2013 new servers again"
)


class Trouble(Exception):
    """Telegram did not do it."""


class Api:
    """Telegram's side. The token is in the address of each request, so no address is ever written down."""

    def __init__(self, token, telegram="https://api.telegram.org"):
        if not re.fullmatch(r"[0-9]{3,20}:[A-Za-z0-9_-]{20,100}", token):
            raise ValueError("this is not the token of a bot")
        self._address = f"{telegram}/bot{token}/"

    def call(self, method, what, patience=15):
        """What Telegram answers to `method`, waiting `patience` seconds for it."""
        request = urllib.request.Request(self._address + method, json.dumps(what).encode(), {"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=patience) as answer:
                return json.load(answer)["result"]
        except urllib.error.HTTPError as error:
            try:
                why = str(json.load(error).get("description"))
            except (ValueError, OSError, AttributeError):
                why = ""
            raise Trouble(f"{method}: {error.code} {why}") from None
        except (OSError, ValueError, LookupError, TypeError, http.client.HTTPException) as error:
            raise Trouble(f"{method}: {type(error).__name__}") from None


def clock(seconds):
    hours, rest = divmod(seconds, 3600)
    return f"{hours}:{rest // 60:02}:{rest % 60:02}" if hours else f"{rest // 60}:{rest % 60:02}"


def tag(name):
    """A player's name in a button, which has room for 64 bytes."""
    return hashlib.sha256(name.encode()).hexdigest()[:8]


def button(text, what):
    return {"text": text, "callback_data": what}


class Bot:
    def __init__(self, service, api, owner=None):
        self.service, self.api, self.owner = service, api, owner
        self._limit = Limit(40)
        self._ended = threading.Event()
        self._next = 0

    def start(self):
        threading.Thread(target=self._run, daemon=True).start()

    def close(self):
        self._ended.set()

    def _run(self):
        trouble = None
        while not self._ended.is_set():
            try:
                self.look(50)
                if trouble:
                    log.info("Telegram answers again")
                trouble = None
            except Trouble as error:
                if str(error) != trouble:
                    log.warning("no news from Telegram: %s", error)
                trouble = str(error)
                self._ended.wait(5)
            except Exception:
                log.exception("the bot stumbled")
                self._ended.wait(5)

    def look(self, wait):
        """Asks for news, waiting up to `wait` seconds for some, and answers them."""
        wanted = {"timeout": wait, "offset": self._next, "allowed_updates": ["message", "callback_query"]}
        news = self.api.call("getUpdates", wanted, wait + 15)
        for one in news:
            self._next = one["update_id"] + 1
            try:
                self._answer(one)
            except Trouble as error:
                # Somebody who blocked the bot, or an answer that is the same as before.
                log.debug("%s", error)
            except Exception:
                log.exception("a message could not be answered")

    def _answer(self, news):
        press = news.get("callback_query")
        message = press.get("message") if press else news.get("message")
        if not message or message["chat"]["type"] != "private":
            return None
        user, chat = (press or message)["from"], message["chat"]["id"]
        words = WORDS["ru" if (user.get("language_code") or "").startswith("ru") else "en"]
        note = ""
        try:
            if not self._limit.allows(user["id"]):
                if not press:
                    return None
                raise Refused("too_fast")
            if press:
                text, buttons, note = self._pressed(user["id"], press.get("data") or "", words)
            else:
                text, buttons = self._told(user["id"], (message.get("text") or "").strip(), words)
        except Refused as refused:
            text, buttons = self._why(refused.code, user["id"], words), None
        if not press:
            return self._send("sendMessage", text, buttons or [], chat_id=chat)
        if buttons is None:
            return self.api.call("answerCallbackQuery", {"callback_query_id": press["id"], "text": text[:200], "show_alert": True})
        self.api.call("answerCallbackQuery", {"callback_query_id": press["id"], "text": note})
        return self._send("editMessageText", text, buttons, chat_id=chat, message_id=message["message_id"])

    def _send(self, method, text, buttons, **where):
        # Without a parse mode: a name is shown as it is, whatever is in it.
        return self.api.call(method, where | {"text": text, "reply_markup": {"inline_keyboard": buttons}, "link_preview_options": {"is_disabled": True}})

    def _why(self, code, user, words):
        text = words.get(code) if code in ("demo_used", "demo_running", "paused", "player_gone", "no_such_server", "too_fast", "ended") else None
        if code == "starting":
            text = words["loading"]
        return (text or words["other"]).format(code=self.service.code(user=user), help=self.service.config.help)

    def _home(self, words):
        demo = words["demo"].format(minutes=self.service.config.demo // 60)
        return words["hello"], [[button(demo, "demo")], [button(words["mine"], "mine")]]

    def _told(self, user, text, words):
        order, _, rest = text.partition(" ")
        order = order.partition("@")[0].lower()
        if order in ("/terms", "/support", "/paysupport"):
            return words[order[1:]].format(help=self.service.config.help), []
        if order == "/id":
            return str(user), []  # for the setting `telegram_owner`
        if self.owner is not None and user == self.owner and (said := self._owner_told(order, rest.strip())):
            return said, []
        return self._home(words)

    def _owner_told(self, order, rest):
        if order == "/all":
            lines = [
                f"{s['id']}: {s['name']}, port {s['port']}, {s['level'] or s['state']}, {len(s['players'])} players"
                + (f", {clock(s['left'])} left" if s["left"] is not None else "")
                for s in self.service.servers_of(None)
            ]
            return "\n".join(lines) or "No servers."
        if order == "/end":
            if not (rest.isascii() and rest.isdigit() and len(rest) < 10):
                return "/end NUMBER: the number is in /all"
            try:
                self.service.stop(Owned(None, int(rest)))
            except Refused:
                return "There is no such server."
            return "Stopped."
        if order == "/free":
            return "They may have a demo again." if self.service.free_code(rest) else "Nobody with this code has had a demo."
        if order in ("/pause", "/go"):
            self.service.pause(order == "/pause")
            return "No new servers now. Those that run go on." if order == "/pause" else "New servers can be started again."
        return OWNER_HELP if order == "/owner" else None

    def _pressed(self, user, data, words):
        """What a button does: the message's new text, its buttons, and a word that flashes up."""
        what, *rest = data.split(":")
        if what == "demo":
            link = f"{self.service.config.page}#t={self.service.ticket(user)}"
            return words["demo_how"], [[{"text": words["open"], "url": link}], [button(words["back"], "home")]], ""
        if what == "mine":
            return *self._mine(user, words), ""
        if what == "home" or not rest or not (rest[0].isascii() and rest[0].isdigit() and len(rest[0]) < 10):
            return *self._home(words), ""
        number, rest = int(rest[0]), rest[1:]
        server = Owned(user, number)
        back = [button(words["back"], f"s:{number}")]
        if what == "w" and not rest:
            self.service.state(server)
            worlds = sorted({level[0] for level in LEVELS})
            return words["world"], [[button(w, f"w:{number}:{w}") for w in worlds], back], ""
        if what == "w":
            return words["which"], [[button(title, f"l:{number}:{level}")] for level, title in LEVELS.items() if level[0] == rest[0]] + [back], ""
        if what == "x":
            return words["stop_ask"], [[button(words["yes"], f"y:{number}")], back], ""
        if what == "l" and rest:
            self.service.change_level(server, rest[0])
        elif what == "r":
            self.service.restart(server)
        elif what == "y":
            self.service.stop(server)
            return *self._mine(user, words), words["done"]
        elif what in ("k", "b") and len(rest) == 2:
            for player in self.service.state(server)["players"]:
                if [str(player["seat"]), tag(player["name"])] == rest:
                    self.service.kick(server, player["seat"], player["name"], what == "b")
                    break
            else:
                raise Refused("player_gone")
        elif what == "p":
            return *self._players(server, words), ""
        else:
            return *self._server(server, words), ""
        return *self._server(server, words), words["done"]

    def _mine(self, user, words):
        servers = self.service.servers_of(user)
        rows = [[button(s["name"], f"s:{s['id']}")] for s in servers]
        return words["choose" if servers else "none"], [*rows, [button(words["back"], "home")]]

    def _server(self, server, words):
        state, number = self.service.state(server), server.server
        if state["state"] == "ended":
            return words["ended"], [[button(words["back"], "mine")]]
        left = words[state["state"]].format(left=clock(state["left"] or 0))
        text = f"{state['name']}: {left}\n\n{words['address']}: {state['address']}\n{words['password']}: {state['password']}"
        rows = [[button(words["refresh"], f"s:{number}")]]
        if state["state"] != "starting":
            level = LEVELS.get(state["level"], state["level"]) or words["loading"]
            text += f"\n{words['level']}: {level}\n{words['players']}: {', '.join(p['name'] for p in state['players']) or words['nobody']}"
            rows += [
                [button(words["change"], f"w:{number}"), button(words["players"], f"p:{number}")],
                [button(words["restart"], f"r:{number}"), button(words["stop"], f"x:{number}")],
            ]
        return text, [*rows, [button(words["back"], "mine")]]

    def _players(self, server, words):
        players, number = self.service.state(server)["players"], server.server
        rows = []
        for p in players:
            who = f"{number}:{p['seat']}:{tag(p['name'])}"
            rows += [[button(words["kick"].format(name=p["name"]), f"k:{who}")], [button(words["ban"].format(name=p["name"]), f"b:{who}")]]
        return words["ban_note"] if players else words["nobody"], [*rows, [button(words["back"], f"s:{number}")]]
