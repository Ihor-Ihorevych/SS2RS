"""The servers in Telegram: a bot that hands out the way to a demo, takes Stars for hours, and controls the servers of whoever writes to it."""

import hashlib
import http.client
import json
import logging
import queue
import re
import threading
import time
import urllib.error
import urllib.request

from .choices import LEVELS, Refused
from .renting import price
from .service import Owned
from .web import Limit

log = logging.getLogger("rental")

WORDS = {
    "en": {
        "hello": "Co-op servers for SS2RS. They run on our machine, so nobody has to host.\n\nSS2RS itself is free forever, and so is hosting a game yourself: you do not have to pay for anything here. Renting is for those who cannot host or do not want to.\n\nYou and your friends need your own copies of Serious Sam 2.",
        "demo": "Free demo, {minutes} minutes",
        "mine": "My servers",
        "open": "Choose the level and the password",
        "demo_how": "The demo is started on our page. This link is for you alone and works for half an hour; do not pass it on. The server then appears here under \u201cMy servers\u201d.",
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
        "paysupport_on": "If a server did not start or broke down, its Stars come back by themselves within a few minutes. If Telegram cannot open the payment, buy the Stars first in its Settings, under My Stars. For anything else about a payment: {help}",
        "terms_paid": "Hours are paid with Telegram Stars. The time begins when the server can be joined and runs whether somebody plays or not. If the server does not start, keeps "
        "breaking down, or our machine is away for more than 10 minutes, all its Stars come back by themselves. Who stops a server early gets nothing back by themselves; ask us. "
        "Of a payment we keep your account number, the payment's number, the amount, the hours and the time.",
        "rent": "Rent a server",
        "rent_how": "1 hour costs {first} Stars, {most} hours cost {last}. Choose the level, the password and the hours on our page; you pay here in Telegram. If Telegram cannot sell you Stars there, buy them first in its Settings, under My Stars.",
        "add": "Add hours",
        "add_which": "How many hours more?",
        "hours": "{hours} h: {stars} Stars",
        "pay": "Pay {stars} Stars",
        "pay_how": "{hours} h more for this server. The link works for 10 minutes.",
        "invoice": "A co-op server, {hours} h",
        "invoice_more": "{hours} h more for your server",
        "invoice_about": "A dedicated server for SS2RS on our machine. The time begins when it can be joined. You need your own copy of Serious Sam 2. Pay only for an order of your own: who made it controls the server.",
        "thanks": "Thank you! {stars} Stars have arrived.",
        "more": "Your server has {hours} h more.",
        "sorry": "{stars} Stars have arrived, but there is no server for them any more. They come back to you within a few minutes.",
        "back_again": "{stars} Stars have gone back to you.",
        "full": "All places are taken. Nothing was paid.",
        "order_over": "This order is over. Start again on the page. Nothing was paid.",
        "too_many_hours": "A server can be paid for 24 hours ahead, not more.",
        "hours_open": "Somebody is paying for more hours of this server right now. Try again in ten minutes.",
        "no_telegram": "Telegram did not make the link. Try again.",
        "demo_used": "You have had your demo. If that is not so, tell us this code: {code}\n{help}",
        "demo_running": "Your demo is running: see \u201cMy servers\u201d.",
        "paused": "No new servers at the moment. Try again later.",
        "player_gone": "This player is not there any more.",
        "no_such_server": "This server is gone.",
        "other": "That did not work. Try again.",
    },
    "ru": {
        "hello": "Серверы для кооператива в SS2RS. Они работают на нашей машине, поэтому никому не нужно быть хостом.\n\nСам SS2RS бесплатен, и так будет всегда. Создать игру самому тоже можно бесплатно: платить здесь не обязательно. Аренда нужна тем, кто не может или не хочет быть хостом.\n\nВам и вашим друзьям нужны свои копии Serious Sam 2.",
        "demo": "Бесплатно на {minutes} минут",
        "mine": "Мои серверы",
        "open": "Выбрать уровень и пароль",
        "demo_how": "Пробная игра запускается на нашей странице. Эта ссылка только для вас и работает полчаса; никому ее не передавайте. Потом сервер появится здесь, в «Мои серверы».",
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
        "paysupport_on": "Если сервер не запустился или сломался, звезды за него вернутся сами за несколько минут. Если Telegram не может открыть оплату, сначала купите звезды в его настройках, в разделе «Мои звезды». Все остальное об оплате: {help}",
        "terms_paid": "Часы оплачиваются звездами Telegram. Время начинается, когда к серверу можно подключиться, и идет, даже если никто не играет. Если сервер не запустился, раз за "
        "разом ломается или наша машина пропала больше чем на 10 минут, все звезды за него вернутся сами. Если остановить сервер раньше, сами они не вернутся; напишите нам. "
        "О платеже мы храним номер вашего аккаунта, номер платежа, сумму, число часов и время.",
        "rent": "Арендовать сервер",
        "rent_how": "Цена в звездах: 1 час – {first}, {most} часа – {last}. Уровень, пароль и часы выбираются на нашей странице, оплата здесь, в Telegram. Если там Telegram не может продать вам звезды, сначала купите их в его настройках, в разделе «Мои звезды».",
        "add": "Добавить часы",
        "add_which": "Сколько часов добавить?",
        "hours": "{hours} ч, звезд: {stars}",
        "pay": "Оплатить, звезд: {stars}",
        "pay_how": "Еще {hours} ч для этого сервера. Ссылка работает 10 минут.",
        "invoice": "Сервер на {hours} ч",
        "invoice_more": "Еще {hours} ч для сервера",
        "invoice_about": "Выделенный сервер SS2RS на нашей машине. Время начинается, когда к нему можно подключиться. Нужна своя копия Serious Sam 2. Оплачивайте только свой заказ: сервером управляет тот, кто его сделал.",
        "thanks": "Спасибо! Получено звезд: {stars}.",
        "more": "Вашему серверу добавлено {hours} ч.",
        "sorry": "Получено звезд: {stars}, но сервера для них уже нет. Они вернутся к вам за несколько минут.",
        "back_again": "Вам возвращено звезд: {stars}.",
        "full": "Все места заняты. Оплаты не было.",
        "order_over": "Этот заказ закончился. Начните заново на странице. Оплаты не было.",
        "too_many_hours": "Сервер можно оплатить не больше чем на 24 часа вперед.",
        "hours_open": "Кто-то прямо сейчас оплачивает часы для этого сервера. Попробуйте через десять минут.",
        "no_telegram": "Telegram не сделал ссылку. Попробуйте еще раз.",
        "demo_used": "Пробная игра у вас уже была. Если это не так, назовите нам этот код: {code}\n{help}",
        "demo_running": "Ваша пробная игра уже идет: смотрите «Мои серверы».",
        "paused": "Сейчас новые серверы не запускаются. Попробуйте позже.",
        "player_gone": "Этого игрока там уже нет.",
        "no_such_server": "Этого сервера больше нет.",
        "other": "Не получилось. Попробуйте еще раз.",
    },
}
OWNER_HELP = (
    "For you alone:\n/all \u2013 all servers\n/end NUMBER \u2013 stop one\n/free CODE \u2013 somebody may have a demo again\n/paid \u2013 the last payments\n/refund NUMBER \u2013 give one back; its server goes on\n/pause \u2013 no new servers\n/go \u2013 new servers again"
)


ADD = (1, 2, 3, 6, 12, 24)
# What the bot cannot show somebody, and does not have to.
EXPECTED = ("blocked by the user", "user is deactivated", "message is not modified", "message to edit not found", "query is too old")
WHY = ("demo_used", "demo_running", "paused", "player_gone", "no_such_server", "ended", "full", "too_many_hours", "hours_open", "no_telegram")


class Trouble(Exception):
    """Telegram did not do it. `wait` is how many seconds it wants to be left alone."""

    def __init__(self, text, wait=0):
        super().__init__(text)
        self.wait = wait


class Api:
    """Telegram's side. The token is in the address of each request, so no address is ever written down."""

    def __init__(self, token, telegram="https://api.telegram.org", test=False):
        if not re.fullmatch(r"[0-9]{3,20}:[A-Za-z0-9_-]{20,100}", token):
            raise ValueError("this is not the token of a bot")
        # Telegram's test servers have accounts, bots and Stars of their own.
        self._address = f"{telegram}/bot{token}/" + ("test/" if test else "")

    def call(self, method, what, patience=15):
        """What Telegram answers to `method`, waiting `patience` seconds for it. When it is busy for a moment, once more."""
        try:
            return self._call(method, what, patience)
        except Trouble as trouble:
            if not 0 < trouble.wait <= 3:
                raise
            time.sleep(trouble.wait)
            return self._call(method, what, patience)

    def _call(self, method, what, patience):
        request = urllib.request.Request(self._address + method, json.dumps(what).encode(), {"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(request, timeout=patience) as answer:
                return json.load(answer)["result"]
        except urllib.error.HTTPError as error:
            why, wait = "", 0
            try:
                said = json.load(error)
                why = str(said.get("description"))
                wait = int((said.get("parameters") or {}).get("retry_after", 0))
            except (ValueError, OSError, AttributeError, TypeError, http.client.HTTPException):
                pass
            raise Trouble(f"{method}: {error.code} {why}", wait) from None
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
        self._tries = 0  # for a payment that could not be written down
        self._work = queue.Queue(1000)  # what may take a while: nobody's payment waits for it
        self._paid_back = {}  # when it was last tried for an order
        service.invoice = self.invoice

    def start(self):
        threading.Thread(target=self._run, daemon=True).start()
        threading.Thread(target=self._run_work, daemon=True).start()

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
                self._ended.wait(max(5, min(error.wait, 300)))
            except Exception:
                log.exception("the bot stumbled")
                self._ended.wait(5)

    def _run_work(self):
        while not self._ended.is_set():
            try:
                self.work(20)
            except Exception:
                log.exception("the bot stumbled over its work")
                self._ended.wait(5)

    def work(self, wait=0):
        """Answers messages and presses until there are none, waiting up to `wait` seconds for the first, and gives Stars back."""
        self.pay_back()
        try:
            while True:
                do, what = self._work.get(timeout=wait) if wait else self._work.get_nowait()
                wait = 0
                self._quietly(do, *what)
        except queue.Empty:
            pass

    def _later(self, do, *what):
        try:
            self._work.put_nowait((do, what))
        except queue.Full:
            log.warning("too much to answer: one message is left out")

    def look(self, wait):
        """Asks for news, waiting up to `wait` seconds for some. Payments are seen to at once, the rest by `work`."""
        wanted = {"timeout": wait, "offset": self._next, "allowed_updates": ["message", "callback_query", "pre_checkout_query"]}
        news = self.api.call("getUpdates", wanted, wait + 15)
        for one in news:
            # Telegram waits 10 seconds for these, and the others may take a while.
            if ask := one.get("pre_checkout_query"):
                self._quietly(self._may_pay, ask)
        for one in news:
            if payment := (one.get("message") or {}).get("successful_payment"):
                self._payment(one["message"], payment)
            self._next = one["update_id"] + 1
            if "pre_checkout_query" not in one:
                self._later(self._answer, one)

    @staticmethod
    def _quietly(do, *what):
        try:
            do(*what)
        except Trouble as error:
            log.log(logging.DEBUG if any(e in str(error) for e in EXPECTED) else logging.WARNING, "%s", error)
        except Exception:
            log.exception("a message could not be answered")

    # Stars

    def invoice(self, payload, hours, stars, language, adds):
        """Makes the link to pay by; for the service, which does not know Telegram."""
        words = WORDS[language]
        title = words["invoice_more" if adds else "invoice"].format(hours=hours)
        what = {"title": title, "description": words["invoice_about"], "payload": payload, "provider_token": "", "currency": "XTR", "prices": [{"label": title, "amount": stars}]}
        link = self.api.call("createInvoiceLink", what, 6)
        if not isinstance(link, str) or not link.startswith("https://"):
            raise Trouble("createInvoiceLink: no link")
        return link

    def _may_pay(self, ask):
        words = self._words(ask["from"])
        why = "order_over" if ask["currency"] != "XTR" else self.service.may_pay(ask["invoice_payload"], ask["from"]["id"], ask["total_amount"])
        answer = {"pre_checkout_query_id": ask["id"], "ok": not why}
        if why:
            answer["error_message"] = words.get(why if why in ("full", "paused", "too_many_hours", "hours_open") else "order_over")
        self.api.call("answerPreCheckoutQuery", answer, 6)

    def _payment(self, message, payment):
        """Somebody has paid. Until that is written down Telegram has to say it again, so an error goes up from here."""
        user, stars = message["from"]["id"], payment.get("total_amount")
        try:
            order = self.service.paid(payment["invoice_payload"], user, payment["telegram_payment_charge_id"], stars)
            self._tries = 0
        except Exception:
            self._tries += 1
            if self._tries < 20:
                raise
            # It must not stand in everybody's way for ever. The Stars go back; only when they have is it seen to.
            log.exception("a payment of %s Stars cannot be written down: they go back", stars)
            self._refund(user, payment["telegram_payment_charge_id"])
            self._tries = 0
            return
        words = self._words(message["from"])
        if order.state in ("refund", "refunded"):
            text, buttons = words["sorry"].format(stars=stars), []
        else:
            text, buttons = words["thanks"].format(stars=stars), []
            if not order.key_hash:
                text += " " + words["more"].format(hours=order.hours)
            if any(s["id"] == order.server_id for s in self.service.servers_of(user)):
                shown, buttons = self._server(Owned(user, order.server_id), words)
                text += "\n\n" + shown
        self._later(lambda: self._send("sendMessage", text, buttons, chat_id=user))

    def _refund(self, user, charge):
        try:
            self.api.call("refundStarPayment", {"user_id": user, "telegram_payment_charge_id": charge})
        except Trouble as error:
            if "ALREADY_REFUNDED" not in str(error):
                raise

    def pay_back(self):
        """Gives back what has to go back; what does not work is tried again later."""
        for order in self.service.refunds():
            if time.monotonic() - self._paid_back.get(order.id, -1000) < 60:
                continue
            self._paid_back[order.id] = time.monotonic()
            try:
                self._refund(order.user, order.charge)
            except Trouble as error:
                log.warning("order %d: its Stars are still here: %s", order.id, error)
                continue
            self.service.refunded(order.id)
            del self._paid_back[order.id]
            # In both languages: nobody has just written to us.
            text = "\n".join(WORDS[language]["back_again"].format(stars=order.stars) for language in WORDS)
            self._quietly(lambda: self._send("sendMessage", text, [], chat_id=order.user))

    # Messages and buttons

    @staticmethod
    def _words(user):
        return WORDS["ru" if (user.get("language_code") or "").startswith("ru") else "en"]

    def _answer(self, news):
        press = news.get("callback_query")
        message = press.get("message") if press else news.get("message")
        if not message or message["chat"]["type"] != "private" or "successful_payment" in message:
            return None
        user, chat = (press or message)["from"], message["chat"]["id"]
        if not self._limit.allows(user["id"]):
            return None  # an answer takes as long as what it refuses
        words = self._words(user)
        if press:
            try:
                self.api.call("answerCallbackQuery", {"callback_query_id": press["id"]})
            except Trouble as error:
                # Pressed while the bot was away: nobody waits for that any more, and it may be the third time.
                if "query is too old" in str(error):
                    return None
        try:
            if press:
                text, buttons, note = self._pressed(user["id"], press.get("data") or "", words)
                text = f"{note}\n\n{text}" if note else text
            else:
                text, buttons = self._told(user["id"], (message.get("text") or "").strip(), words)
        except Refused as refused:
            text, buttons = self._why(refused.code, user["id"], words), [[button(words["back"], "mine")]]
        if press:
            return self._send("editMessageText", text, buttons, chat_id=chat, message_id=message["message_id"])
        return self._send("sendMessage", text, buttons, chat_id=chat)

    def _send(self, method, text, buttons, **where):
        # Without a parse mode: a name is shown as it is, whatever is in it.
        return self.api.call(method, where | {"text": text, "reply_markup": {"inline_keyboard": buttons}, "link_preview_options": {"is_disabled": True}})

    def _why(self, code, user, words):
        text = words.get(code) if code in WHY else None
        if code == "starting":
            text = words["loading"]
        return (text or words["other"]).format(code=self.service.code(user=user), help=self.service.config.help)

    def _home(self, words):
        demo = words["demo"].format(minutes=self.service.config.demo // 60)
        rent = [[button(words["rent"], "rent")]] if self.service.can_rent() else []
        return words["hello"], [[button(demo, "demo")], *rent, [button(words["mine"], "mine")]]

    def _told(self, user, text, words):
        order, _, rest = text.partition(" ")
        order = order.partition("@")[0].lower()
        if order in ("/terms", "/support", "/paysupport"):
            text = words[order[1:]]
            if self.service.can_rent():
                text = {"/terms": text + "\n\n" + words["terms_paid"], "/paysupport": words["paysupport_on"]}.get(order, text)
            return text.format(help=self.service.config.help), []
        if order == "/id":
            return str(user), []  # for the setting `telegram_owner`
        if self.owner is not None and user == self.owner and (said := self._owner_told(order, rest.strip())):
            return said, []
        return self._home(words)

    def _owner_told(self, order, rest):
        if order == "/all":
            # With their strokes bent: "/pause" as a name would be an order that a touch gives.
            lines = [
                f"{s['id']}: {s['name'].replace('/', chr(0x2215))}, port {s['port']}, {s['level'] or s['state']}, {len(s['players'])} players"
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
        if order == "/paid":
            return "\n".join(f"{o.id}: {o.stars} Stars for {o.hours} h, {o.state}" + (f", server {o.server_id}" if o.server_id else "") for o in self.service.last_orders()) or "No payments."
        if order == "/refund":
            if not (rest.isascii() and rest.isdigit() and len(rest) < 10 and self.service.refund(int(rest))):
                return "There is no such payment to give back: the numbers are in /paid"
            return "The Stars go back within a minute."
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
        if what == "rent" and self.service.can_rent():
            prices, most = self.service.config.prices, self.service.config.most_hours
            text = words["rent_how"].format(first=price(prices, 1), most=most, last=price(prices, most))
            return text, [[{"text": words["open"], "url": self.service.config.page}], [button(words["back"], "home")]], ""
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
        if what == "h":
            most, prices = self.service.state(server).get("hours_more", 0), self.service.config.prices
            rows = [[button(words["hours"].format(hours=h, stars=price(prices, h)), f"o:{number}:{h}")] for h in ADD if h <= most]
            return words["add_which" if rows else "too_many_hours"], [*rows, back], ""
        if what == "o" and rest and rest[0].isascii() and rest[0].isdigit() and len(rest[0]) < 3:
            made = self.service.order_hours(server, int(rest[0]), "ru" if words is WORDS["ru"] else "en")
            pay = {"text": words["pay"].format(stars=made["stars"]), "url": made["link"]}
            return words["pay_how"].format(hours=rest[0]), [[pay], back], ""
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
                    self.service.kick(server, player["seat"], player["name"], what == "b", 0.5)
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
            if state.get("hours_more"):
                rows.append([button(words["add"], f"h:{number}")])
        return text, [*rows, [button(words["back"], "mine")]]

    def _players(self, server, words):
        players, number = self.service.state(server)["players"], server.server
        rows = []
        for p in players:
            who = f"{number}:{p['seat']}:{tag(p['name'])}"
            rows += [[button(words["kick"].format(name=p["name"]), f"k:{who}")], [button(words["ban"].format(name=p["name"]), f"b:{who}")]]
        return words["ban_note"] if players else words["nobody"], [*rows, [button(words["back"], f"s:{number}")]]
