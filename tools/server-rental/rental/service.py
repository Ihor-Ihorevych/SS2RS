"""The servers and their clock: who may start one, when it ends, and what the one who started it may do."""

import hashlib
import hmac
import logging
import os
import secrets
import shutil
import threading
import time
from dataclasses import dataclass, field
from pathlib import Path

from .choices import LEVELS, MOST_PLAYERS, DIFFICULTIES, Choices, Refused, address_group, network_group
from .game import Game
from .renting import HOUR, Renting, price
from .store import Store

log = logging.getLogger("rental")

MINUTE = 60
DAY = 24 * 60 * MINUTE


@dataclass(frozen=True)
class Owned:
    """A server by its number, for somebody who has no key but a Telegram account. `user` None: the machine's owner, who may all."""

    user: int | None
    server: int


@dataclass
class Config:
    program: list  # the game's program, and options every server gets
    work: Path  # the folder for the state and the servers' homes
    secret: bytes  # the key of the addresses' hashes; another one would forget who has had a demo
    host: str = "localhost"  # what players type, without the port
    ports: range = range(25610, 25620)
    most: int = 4
    most_demos: int = 2
    memory_to_spare: int = 600 * 1024 * 1024
    demo: int = 15 * MINUTE  # of play
    demo_at_most: int = 30 * MINUTE  # from when it can be joined
    nobody: int = 10 * MINUTE  # for the first player to come
    empty_starts: int = 3  # a day
    ticket: int = 30 * MINUTE  # how long the bot's link to the page is good
    starting: int = 2 * MINUTE
    jump: int = 30  # a clock that moves so far between two looks was set, or the whole machine stood still
    silent: int = MINUTE  # a game that says nothing for so long hangs
    warnings: tuple = (5 * MINUTE, MINUTE)
    rental: bool = False  # whether hours are sold; that needs the bot
    prices: tuple = ((3, 15), (12, 8), (24, 3))  # up to this hour, each hour costs so many Stars
    most_hours: int = 24
    hold: int = 10 * MINUTE  # a place, for somebody who is paying
    unpaid_orders: int = 5  # a day
    rental_warnings: tuple = (15 * MINUTE, 5 * MINUTE, MINUTE)
    crashes: int = 3  # so often a rented server is started again
    broken: int = 10 * MINUTE  # a rented server that was away for longer is over, and the Stars go back
    remembered: int = 30 * DAY
    stopping: float = 5.0
    page: str = ""  # its address, for the players of a server that ends
    help: str = ""  # where people can ask
    environment: dict = field(default_factory=dict)


def free_memory():
    """Bytes of memory that can still be used, or None where the system does not say."""
    try:
        with open("/proc/meminfo", encoding="ascii") as lines:
            for line in lines:
                if line.startswith("MemAvailable:"):
                    return int(line.split()[1]) * 1024
    except OSError:
        pass
    return None


class Service(Renting):
    def __init__(self, config, store=None, now=time.time, start_game=Game, memory=free_memory):
        self.config, self._now, self._start_game, self._memory = config, now, start_game, memory
        config.work.mkdir(parents=True, exist_ok=True)
        self.store = store or Store(config.work / "servers.sqlite")
        self._lock = threading.RLock()
        self._games = {}  # by the server's id; one that is being stopped is in here until it has ended
        self._since = {}  # when the game of a server was started, by the clock
        self._returning = set()  # servers that were running when the service ended, until they can be joined again
        self._stopping = {}
        self._crashes = {}  # how often the game of a rented server broke down
        self._tickets = {}  # the bot's links: whose they are, and until when

    # Who asks

    def _hash(self, text):
        return hmac.new(self.config.secret, text.encode(), hashlib.sha256).hexdigest()

    def _address(self, address):
        """The hashes of an address: for the demo once and for all, and for what counts only for a while."""
        return self._hash("address " + address_group(address)), self._hash("network " + network_group(address))

    def _user(self, user):
        return self._hash(f"telegram {user}")

    def _mine(self, key):
        """The server of `key`: that of a panel's link, or an `Owned`."""
        if isinstance(key, Owned):
            server = self.store.by_id(key.server)
            if server and key.user is not None and server.user_hash != self._user(key.user):
                server = None
        else:
            server = self.store.by_key(self._hash("key " + key)) if key else None
        if not server:
            raise Refused("no_such_server")
        return server

    def _my_game(self, key):
        """The server of `key` and its game, which can be told something."""
        server = self._mine(key)
        game = self._games.get(server.id)
        if server.ended or not game:
            raise Refused("ended")
        if not server.ready or server.id in self._returning:
            raise Refused("starting")
        return server, game

    # Starting

    def _demo_refusal(self, address_hash, network_hash, running, user_hash=None):
        """Why there is no demo for this address (and this Telegram account), or None."""
        if self.store.is_on("paused"):
            return "paused"
        if user_hash and self.store.demo_used(user_hash):
            return "demo_used"
        if user_hash and any(s.kind == "demo" and s.user_hash == user_hash for s in running):
            return "demo_running"
        if any(s.kind == "demo" and s.network_hash == network_hash for s in running):
            return "demo_running"
        if self.store.demo_used(address_hash):
            return "demo_used"
        if self.store.empty_starts(network_hash, self._now() - DAY) >= self.config.empty_starts:
            return "too_many_starts"
        return None

    def _no_room(self, running, order=None):
        """Whether there is no place for one more; `order` is the one that it is for, and holds one itself."""
        # A game that is just being stopped still has its memory and its port.
        busy = len(self._games.keys() | {s.id for s in running}) + len(self.store.holding(self._now(), but=order))
        free = self._memory()
        return (
            busy >= self.config.most
            or (free is not None and free < self.config.memory_to_spare)
            or self._free_port(running) is None
        )

    def _no_room_for_a_demo(self, running):
        return sum(s.kind == "demo" for s in running) >= self.config.most_demos or self._no_room(running)

    def _free_port(self, running):
        """The port after the one used last, so that somebody's old link leads to nobody else's game."""
        ports = list(self.config.ports)
        used = {s.port for s in running} | set(self._stopping.values())
        last = self.store.last_port()
        start = ports.index(last) + 1 if last in ports else 0
        return next((p for p in ports[start:] + ports[:start] if p not in used), None)

    def ticket(self, user):
        """For the bot, which cannot see an address: what the page has to bring along, so that the server belongs to `user` too.

        It stays good for its time: a start that came to nothing can be tried again, and no second demo comes of it."""
        with self._lock:
            user_hash, now = self._user(user), self._now()
            if why := self._demo_refusal("", "", self.store.running(), user_hash):
                raise Refused(why)
            self._tickets = {t: (who, until) for t, (who, until) in self._tickets.items() if until > now and who != user_hash}
            made = secrets.token_urlsafe(16)
            self._tickets[made] = (user_hash, now + self.config.ticket)
            return made

    def start_demo(self, address, choices: Choices, ticket=None):
        """Starts a demo for somebody at `address`. Returns the key of its panel, which is kept nowhere else."""
        address_hash, network_hash = self._address(address)
        with self._lock:
            user_hash = None
            if ticket is not None:
                user_hash, until = self._tickets.get(ticket, (None, 0)) if isinstance(ticket, str) else (None, 0)
                if until <= self._now():
                    raise Refused("old_ticket")
            running = self.store.running()
            if why := self._demo_refusal(address_hash, network_hash, running, user_hash):
                raise Refused(why)
            if self._no_room_for_a_demo(running):
                raise Refused("full")
            key = secrets.token_urlsafe(16)
            server_id = self.store.add(
                key_hash=self._hash("key " + key),
                kind="demo",
                address_hash=address_hash,
                network_hash=network_hash,
                user_hash=user_hash,
                port=self._free_port(running),
                choices=choices.stored(),
                now=self._now(),
            )
            server = self.store.by_id(server_id)
            shutil.rmtree(self._home(server), ignore_errors=True)
            log.info("server %d: a demo on port %d, %s", server_id, server.port, choices.level)
            if not self._launch(server):
                raise Refused("did_not_start")
            return key

    def _home(self, server):
        return self.config.work / "homes" / str(server.id)

    def _launch(self, server, again=False):
        home = self._home(server)
        home.mkdir(parents=True, exist_ok=True)
        choices = Choices(**server.choices)
        arguments = choices.arguments()
        if again:
            arguments[arguments.index("--level") + 1] = "last"
        command = [*self.config.program, "--dedicated", "--host", str(server.port), "--log-level", "info", *arguments]
        environment = os.environ | self.config.environment | {"HOME": str(home)}
        for name in ("XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_CACHE_HOME"):
            environment.pop(name, None)
        try:
            self._games[server.id] = self._start_game(command, home, environment)
        except (OSError, RuntimeError) as error:
            log.error("server %d: the game cannot be started: %s", server.id, error)
            self._end(server, "did_not_start")
            return False
        self._since[server.id] = self._now()
        return True

    def resume(self):
        """After a start of the service: the servers that had time left go on, and get the time back that was lost."""
        with self._lock:
            for server in self.store.running():
                if server.id not in self._games and server.kind == "rental" and self._now() - server.seen > self.config.broken:
                    self._end(server, "broke")
                elif server.id not in self._games:
                    log.info("server %d: goes on", server.id)
                    self._returning.add(server.id)
                    self._launch(server, again=server.ready is not None)
            kept = {str(s.id) for s in self.store.running()}
            homes = self.config.work / "homes"
            for home in homes.iterdir() if homes.is_dir() else ():
                if home.name not in kept:
                    shutil.rmtree(home, ignore_errors=True)

    # Ending

    def _end(self, server, why):
        now = self._now()
        choices = dict(server.choices) | {"password": ""}
        with self.store.together():
            self.store.update(server.id, ended=now, why=why, choices=choices)
            if why in ("did_not_start", "broke"):
                self.store.refund_orders_of(server.id)
        if server.kind == "demo" and not server.joined and why in ("nobody_came", "stopped"):
            self.store.add_empty_start(server.network_hash, now)
        if server.kind == "demo" and server.joined and why == "broke":
            # It was our fault: they get another one.
            for whose in filter(None, (server.address_hash, server.user_hash)):
                self.store.give_back_demo(whose)
        self._returning.discard(server.id)
        self._since.pop(server.id, None)
        self._crashes.pop(server.id, None)
        log.info("server %d: ended, %s", server.id, why)
        game = self._games.get(server.id)
        if not game:
            shutil.rmtree(self._home(server), ignore_errors=True)
            return
        if why == "did_not_start":
            # Nobody was on it, so these lines are about nobody.
            log.warning("server %d: exit code %s, last lines:\n%s", server.id, game.exit_code, "\n".join(game.last_lines))
        self._begin_to_stop(server, game)

    def _begin_to_stop(self, server, game):
        self._stopping[server.id] = server.port
        try:
            threading.Thread(target=self._stop_game, args=(server, game), daemon=True).start()
        except RuntimeError:
            del self._stopping[server.id]  # the next tick tries again
            raise

    def _stop_game(self, server, game):
        game.stop(self.config.stopping)
        with self._lock:
            self._games.pop(server.id, None)
            self._stopping.pop(server.id, None)
            shutil.rmtree(self._home(server), ignore_errors=True)

    def close(self):
        """The service ends: the games too, but their servers are not over; `resume` goes on with them."""
        with self._lock:
            games = list(self._games.values())
            threads = [threading.Thread(target=game.stop, args=(self.config.stopping,)) for game in games]
            for thread in threads:
                thread.start()
            for thread in threads:
                thread.join()
            self._games.clear()
            self.store.close()

    # The clock

    def tick(self):
        """Once a second or so."""
        with self._lock:
            try:
                self._tick_orders()
            except Exception:
                log.exception("the orders missed a beat")
            running = self.store.running()
            for server in running:
                try:
                    self._tick(server)
                except Exception:
                    log.exception("server %d: its clock missed a beat", server.id)
            # A server whose end was cut short (a full disk, no more threads): its game does not go on for ever.
            for server_id in self._games.keys() - {s.id for s in running} - self._stopping.keys():
                self._begin_to_stop(self.store.by_id(server_id), self._games[server_id])
            self.store.forget_before(self._now() - self.config.remembered)

    def _give_back(self, server, lost):
        """Time in which nobody could play does not count."""
        times = {name: getattr(server, name) for name in ("created", "ready", "joined", "ends")}
        self.store.update(server.id, seen=self._now(), **{name: at + lost for name, at in times.items() if at})

    def _broke(self, server, game):
        """A game that has ended or hangs. For a rental, which somebody paid for, it is started once more, where it was."""
        crashes = self._crashes.get(server.id, 0)
        if server.kind != "rental" or not server.ready or crashes >= self.config.crashes:
            self._end(server, "broke" if server.ready else "did_not_start")
            return
        self._crashes[server.id] = crashes + 1
        if game:
            game.stop(0)
        log.warning("server %d: broke down, exit code %s; it goes on", server.id, game and game.exit_code)
        self._returning.add(server.id)
        self._launch(server, again=True)

    def _tick(self, server):
        now, game = self._now(), self._games.get(server.id)
        if not game or not game.alive:
            self._broke(server, game)
            return
        game.poke()
        report = game.report
        if server.id in self._returning:
            if report and report.playing:
                self._returning.discard(server.id)
                self._give_back(server, now - server.seen)
            elif now - self._since[server.id] > self.config.starting:
                self._end(server, "broke" if server.ready else "did_not_start")
            return
        gap = now - server.seen
        if abs(gap) > self.config.jump:
            log.warning("server %d: the clock went %d seconds further at once", server.id, gap)
            if server.kind == "rental" and gap > self.config.broken:
                self._end(server, "broke")
                return
            self._give_back(server, gap)
            return
        self.store.update(server.id, seen=now)
        if not server.ready:
            if report and report.playing:
                if server.kind == "rental":
                    # The time that was paid for begins, whether somebody is there or not.
                    self.store.update(server.id, ready=now, joined=now, ends=now + server.hours * HOUR)
                else:
                    self.store.update(server.id, ready=now)
            elif now - server.created > self.config.starting:
                self._end(server, "did_not_start")
            return
        if time.monotonic() - game.report_at > self.config.silent:
            self._broke(server, game)
            return
        if not server.joined:
            if report.players:
                ends = min(now + self.config.demo, server.ready + self.config.demo_at_most)
                self.store.update(server.id, joined=now, ends=ends)
                for whose in filter(None, (server.address_hash, server.user_hash)):
                    self.store.use_demo(whose)
            elif now - server.ready > self.config.nobody:
                self._end(server, "nobody_came")
            return
        left = server.ends - now
        if left <= 0:
            game.order("say The time of this server is over. Thank you for playing!")
            self._end(server, "time_over")
            return
        # While a level loads nobody hears anything: the warning waits.
        due = [w for w in (self.config.rental_warnings if server.kind == "rental" else self.config.warnings) if left <= w]
        if due and report.playing and (not server.warned or min(due) < server.warned):
            minutes = max(1, round(left / MINUTE))
            unit = "minute" if minutes == 1 else "minutes"
            game.order(f"say This server ends in {minutes} {unit}. {self.config.page}".strip())
            self.store.update(server.id, warned=min(due))

    # The panel

    def state(self, key):
        with self._lock:
            try:
                server = self._mine(key)
            except Refused:
                if order := self._order_state(key):
                    return order
                raise
            game = self._games.get(server.id)
            report = game.report if game and not server.ended else None
            out = {"kind": server.kind, "name": server.choices["name"], "level": "", "players": [], "left": None}
            if server.ended:
                return out | {"state": "ended", "why": server.why}
            out |= {"address": f"{self.config.host}:{server.port}", "password": server.choices["password"]}
            if not server.ready or server.id in self._returning:
                return out | {"state": "starting"}
            out["level"] = report.level if report.playing else ""
            out["players"] = [{"seat": p.seat, "name": p.name, "away": p.away} for p in report.players]
            if not server.joined:
                return out | {"state": "waiting", "left": max(0, int(server.ready + self.config.nobody - self._now()))}
            out["hours_more"] = self._hours_more(server)
            return out | {"state": "playing", "left": max(0, int(server.ends - self._now()))}

    def change_level(self, key, level):
        if not isinstance(level, str) or level not in LEVELS:
            raise Refused("bad_level")
        with self._lock:
            self._my_game(key)[1].order(f"map {level}")

    def restart(self, key):
        with self._lock:
            self._my_game(key)[1].order("restart")

    def kick(self, key, seat, name, for_a_while, patience=2.0):
        """Throws out the player called `name` in seat number `seat`: nobody, when somebody else sits there now."""
        with self._lock:
            _, game = self._my_game(key)
        # Not with the lock: a game that hangs holds up nobody else.
        report = game.ask(patience)
        if not report or not any(p.seat == seat and p.name == name for p in report.players):
            raise Refused("player_gone")
        game.order(f"{'ban' if for_a_while else 'kick'} {int(seat)}")

    def stop(self, key):
        with self._lock:
            server = self._mine(key)
            if not server.ended:
                self._end(server, "stopped_by_owner" if isinstance(key, Owned) and key.user is None else "stopped")

    def servers_of(self, user):
        """The running servers of a Telegram account, or all of them for `None`, the machine's owner: number, name, level, players."""
        with self._lock:
            user_hash = user is not None and self._user(user)
            found = []
            for s in self.store.running():
                if user is None or s.user_hash == user_hash:
                    state = self.state(Owned(None, s.id))
                    found.append({"id": s.id, "port": s.port, "level": state["level"]} | {k: state[k] for k in ("name", "state", "left", "players")})
            return found

    def code(self, address=None, user=None):
        """What somebody tells the machine's owner who should have had a demo and has not: it says nothing about them."""
        return (self._address(address)[0] if address else self._user(user))[:8]

    def free_code(self, code):
        with self._lock:
            return self.store.free_code(code.strip().lower())

    def pause(self, on):
        """No new servers; those that run go on."""
        with self._lock:
            self.store.switch("paused", on)

    def info(self, address):
        """What the page has to know before anybody has started anything."""
        with self._lock:
            running = self.store.running()
            full = self._no_room_for_a_demo(running)
            _, network_hash = self._address(address)
            out = {
                "levels": list(LEVELS.items()),
                "difficulties": DIFFICULTIES,
                "most_players": MOST_PLAYERS,
                "demo": self._demo_refusal(*self._address(address), running) or ("full" if full else "free"),
                "minutes": self.config.demo // MINUTE,
                "help": self.config.help,
                "next_place": None,
                "rent": None,
            }
            if self.can_rent():
                prices = [price(self.config.prices, hours) for hours in range(1, self.config.most_hours + 1)]
                out["rent"] = {"prices": prices, "state": self._rent_refusal(network_hash, running) or "free"}
            if out["demo"] == "demo_used":
                out["code"] = self.code(address)
            if full or (out["rent"] and out["rent"]["state"] == "full"):
                now = self._now()
                ends = [s.ends or (s.ready or now) + (s.hours * HOUR if s.hours else self.config.nobody + self.config.demo) for s in running]
                ends += [order.until for order in self.store.holding(now)]
                out["next_place"] = max(0, int(min(ends) - now)) if ends else None
            return out
