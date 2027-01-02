"""What the page asks for, as JSON over HTTP. It stands behind a web server (Caddy), which has the certificate and says who asks."""

import json
import logging
import socket
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from .choices import Choices, Refused, address_group

log = logging.getLogger("rental")

PATH = "/server/api/"
LARGEST_BODY = 4096
LARGEST_READ = 65536
STATUS = {"no_such_server": 404, "full": 503, "did_not_start": 503, "paused": 503, "old_ticket": 410, "no_telegram": 503, "order_open": 409, "hours_open": 409, "paid_already": 409, "starting": 409, "ended": 410, "player_gone": 409}
FILES = {
    "": ("index.html", "text/html; charset=utf-8"),
    "server.css": ("server.css", "text/css; charset=utf-8"),
    "server.js": ("server.js", "text/javascript; charset=utf-8"),
}


class Limit:
    """So many requests in a minute from one address."""

    def __init__(self, most, now=time.monotonic):
        self._most, self._now, self._lock = most, now, threading.Lock()
        self._begun, self._counts = now(), {}

    def allows(self, who):
        with self._lock:
            if self._now() - self._begun >= 60:
                self._begun, self._counts = self._now(), {}
            self._counts[who] = self._counts.get(who, 0) + 1
            return self._counts[who] <= self._most


class Server(ThreadingHTTPServer):
    daemon_threads = True
    # One that stands at the door does not keep the others out.
    most_at_once = 64
    longest = 8.0  # seconds for a whole request, however slowly it comes

    def __init__(self, address, service, www=None):
        self.service, self.www = service, www
        self.reads, self.writes = Limit(150), Limit(20)
        self._room = threading.BoundedSemaphore(self.most_at_once)
        self._open = {}  # the connections, and when each began
        super().__init__(address, Handler)

    def process_request(self, request, client_address):
        if not self._room.acquire(blocking=False):
            self.shutdown_request(request)
            return
        self._open[request] = time.monotonic()
        try:
            super().process_request(request, client_address)
        except BaseException:
            self._done(request)
            raise

    def waits(self, request, seconds):
        """This one has been read, and its answer takes a while that is not its own fault."""
        if request in self._open:
            self._open[request] = time.monotonic() + seconds

    def _done(self, request):
        if self._open.pop(request, None) is not None:
            self._room.release()

    def service_actions(self):
        """Twice a second: cuts the lines of those who take too long, so that they keep nobody else out."""
        for request, begun in list(self._open.items()):
            if time.monotonic() - begun > self.longest:
                try:
                    request.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self._done(request)

    def handle_error(self, request, client_address):
        # Without the address; a line that was cut is no news.
        log.debug("a request broke", exc_info=True)


class Handler(BaseHTTPRequestHandler):
    timeout = 10
    server_version, sys_version = "rental", ""

    def log_message(self, *_):
        """Who asks is not written down."""

    def _address(self):
        """Who asks: the last one the web server in front of us added, which nobody can make up."""
        forwarded = self.headers.get_all("X-Forwarded-For")
        return address_group(forwarded[-1].split(",")[-1] if forwarded else self.client_address[0])

    def _answer(self, status, data, kind="application/json"):
        body = data if isinstance(data, bytes) else json.dumps(data).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(body)

    def _read(self):
        """Takes in what was sent, before any answer: a line that is closed with something unread in it loses the answer too."""
        length = self.headers.get("Content-Length", "0")
        self._sent = None  # too much of it, or nobody knows how much
        if length.isascii() and length.isdigit() and len(length) < 9:
            sent = self.rfile.read(min(int(length), LARGEST_READ))
            if int(length) <= LARGEST_BODY:
                self._sent = sent

    def _body(self):
        # A page of somebody else's can send a form, not this type: it cannot use up a visitor's demo.
        if self.headers.get_content_type() != "application/json":
            raise Refused("bad_request")
        if self._sent is None:
            raise Refused("bad_request")
        try:
            data = json.loads(self._sent)
        except (ValueError, RecursionError):
            raise Refused("bad_request") from None
        if not isinstance(data, dict):
            raise Refused("bad_request")
        return data

    def _serve(self, limit, routes):
        try:
            self._read()
            address = self._address()
            if not limit.allows(address):
                return self._answer(429, {"error": "too_fast"})
            path = self.path.partition("?")[0]
            do = routes.get(path.removeprefix(PATH)) if path.startswith(PATH) else None
            if not do:
                return self._file(path)
            # In this header, since web servers leave it out of their logs.
            key = self.headers.get("Authorization", "").removeprefix("Bearer ")
            self._answer(200, do(address, key) or {})
        except Refused as refused:
            self._answer(STATUS.get(refused.code, 403 if refused.code.startswith("demo") else 400), {"error": refused.code})
        except OSError:
            raise
        except Exception:
            log.exception("a request failed")
            self._answer(500, {"error": "broken"})

    def _file(self, path):
        """The page itself, only for a try without a web server in front."""
        name = FILES.get(path.removeprefix("/server/")) if path.startswith("/server/") else None
        if self.command != "GET" or not self.server.www or not name:
            return self._answer(404, {"error": "no_such_page"})
        self._answer(200, (self.server.www / name[0]).read_bytes(), name[1])

    def do_GET(self):
        service = self.server.service
        self._serve(
            self.server.reads,
            {"info": lambda address, _: service.info(address), "server": lambda _, key: service.state(key)},
        )

    def do_POST(self):
        service = self.server.service

        def demo(address, _):
            body = self._body()
            return {"key": service.start_demo(address, Choices.read(body), body.get("ticket"))}

        def rent(address, _):
            body = self._body()
            self.server.waits(self.connection, 15)
            return {"key": service.order_server(address, Choices.read(body), body.get("hours"), "ru" if body.get("language") == "ru" else "en")}

        def hours(_, key):
            body = self._body()
            self.server.waits(self.connection, 15)
            return service.order_hours(key, body.get("hours"), "ru" if body.get("language") == "ru" else "en")

        def level(_, key):
            service.change_level(key, self._body().get("level"))

        def kick(_, key):
            body = self._body()
            service.kick(key, body.get("seat"), body.get("name"), body.get("for_a_while") is True)

        def restart(_, key):
            self._body()
            service.restart(key)

        def cancel(_, key):
            self._body()
            service.cancel(key)

        def stop(_, key):
            self._body()
            service.stop(key)

        orders = {"hours": hours, "level": level, "kick": kick, "restart": restart, "cancel": cancel, "stop": stop}
        self._serve(self.server.writes, {"demo": demo, "rent": rent} | {f"server/{name}": do for name, do in orders.items()})
