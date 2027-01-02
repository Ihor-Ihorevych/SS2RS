"""One game server: `ss2-app --dedicated` as a child, its orders on standard input, its answers in its log on standard output."""

import collections
import io
import json
import os
import secrets
import subprocess
import threading
import time
from dataclasses import dataclass


@dataclass(frozen=True)
class Player:
    seat: int
    name: str
    away: bool


@dataclass(frozen=True)
class Report:
    level: str
    playing: bool  # False while a level loads
    players: tuple


def _report(text):
    """The report in `text`, or None for what is none."""
    try:
        data = json.loads(text)
        players = tuple(Player(int(p["seat"]), str(p["name"]), bool(p["away"])) for p in data["players"])
        return Report(str(data["level"]), bool(data["playing"]), players)
    except (ValueError, KeyError, TypeError):
        return None


class Game:
    def __init__(self, command, home, environment):
        self._heard = threading.Condition()
        self._marks = collections.deque(maxlen=8)  # of the questions that were asked last
        self._answered = None
        self.report = None
        self.report_at = None  # by time.monotonic
        self.last_lines = collections.deque(maxlen=6)
        self._process = subprocess.Popen(
            command,
            cwd=home,
            env=environment,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            bufsize=0,
        )
        try:
            # A game that hangs and reads nothing must not stop whoever gives it an order.
            os.set_blocking(self._process.stdin.fileno(), False)
            threading.Thread(target=self._read, daemon=True).start()
        except BaseException:
            self._process.kill()
            self._process.wait()
            raise

    def _read(self):
        with io.BufferedReader(self._process.stdout) as log:
            # Lines are cut, so that one without an end fills no memory.
            while line := log.readline(65536):
                line = line.decode("utf-8", "replace").rstrip()
                with self._heard:
                    self.last_lines.append(line[:300])
                    for mark in self._marks:
                        # Nobody but the game knows the mark: a name or a chat line cannot pass for the answer.
                        _, found, rest = line.partition(f"report {mark} ")
                        if found and (report := _report(rest)):
                            self.report, self.report_at, self._answered = report, time.monotonic(), mark
                            self._heard.notify_all()
                            break

    @property
    def alive(self):
        return self._process.poll() is None

    @property
    def exit_code(self):
        return self._process.poll()

    def order(self, text):
        """Types `text` on its console. A server that has ended hears nothing, nor one that has not read for long."""
        if any(not c.isprintable() for c in text):
            raise ValueError("an order is one line")
        try:
            self._process.stdin.write(text.encode() + b"\n")
        except (OSError, ValueError):
            pass

    def poke(self):
        """Asks for a report, which comes into `report` a moment later. Returns the question's mark."""
        mark = secrets.token_hex(12)
        with self._heard:
            self._marks.append(mark)
        self.order(f"report {mark}")
        return mark

    def ask(self, timeout):
        """A report from now, or None when none comes in `timeout` seconds."""
        mark = self.poke()
        with self._heard:
            return self.report if self._heard.wait_for(lambda: self._answered == mark, timeout) else None

    def stop(self, timeout):
        """Ends it: `quit`, which tells the players, then harder."""
        self.order("quit")
        for harder in (self._process.terminate, self._process.kill):
            try:
                self._process.wait(timeout)
                break
            except subprocess.TimeoutExpired:
                harder()
        self._process.wait()
        try:
            self._process.stdin.close()
        except OSError:
            pass
