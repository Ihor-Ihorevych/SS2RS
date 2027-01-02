import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

from rental.choices import Choices, Refused
from rental.service import DAY, MINUTE, Config, Service
from tests.test_choices import GOOD

FAKE = [sys.executable, str(Path(__file__).with_name("fake_game.py"))]
CHOICES = Choices.read(GOOD)


class ServiceTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(folder.cleanup)
        self.config = Config(program=FAKE, work=Path(folder.name), secret=b"s", host="example.org", stopping=0.5, jump=10**9)  # these clocks jump
        self.time = 1000.0
        self.memory = None
        self.begin()
        self.addCleanup(lambda: self.service.close())

    def begin(self):
        self.service = Service(self.config, now=lambda: self.time, memory=lambda: self.memory)

    def refused(self, code, call, *args):
        with self.assertRaises(Refused) as refused:
            call(*args)
        self.assertEqual(refused.exception.code, code)

    def game(self, key):
        return self.service._games[self.service._mine(key).id]

    def until(self, true):
        """Ticks, with the clock standing still, until `true`."""
        end = time.monotonic() + 15
        while not true():
            self.assertLess(time.monotonic(), end, "it takes too long")
            self.service.tick()
            time.sleep(0.02)

    def state(self, key):
        return self.service.state(key)["state"]

    def demo(self, address="1.2.3.4", choices=CHOICES):
        key = self.service.start_demo(address, choices)
        self.until(lambda: self.state(key) == "waiting")
        return key

    def join(self, key, seat=1, name="Ann"):
        self.game(key).order(f"join {seat} {name}")
        self.until(lambda: any(p["name"] == name for p in self.service.state(key)["players"]))

    def played(self, address="1.2.3.4"):
        key = self.demo(address)
        self.join(key)
        self.until(lambda: self.state(key) == "playing")
        return key

    def passes(self, seconds):
        """The clock moves on, and the service looks at it with fresh reports."""
        self.time += seconds
        for game in list(self.service._games.values()):
            game.ask(2)
        self.service.tick()

    def heard(self, key):
        self.game(key).ask(5)
        return " ".join(self.game(key).last_lines)

    def test_a_demo_from_start_to_end(self):
        key = self.service.start_demo("1.2.3.4", CHOICES)
        self.assertEqual(self.state(key), "starting")
        self.refused("starting", self.service.restart, key)
        self.until(lambda: self.state(key) == "waiting")
        state = self.service.state(key)
        self.assertEqual((state["address"], state["password"]), ("example.org:25610", "jungle_42"))
        self.assertEqual((state["level"], state["left"]), ("2_3_branchester", 10 * MINUTE))
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_running")
        self.passes(9 * MINUTE)
        self.join(key)
        self.until(lambda: self.state(key) == "playing")
        self.assertEqual(self.service.state(key)["left"], 15 * MINUTE, "from the first player on")
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_running")
        self.passes(9 * MINUTE)
        self.assertNotIn("heard say", self.heard(key))
        self.passes(MINUTE)
        self.assertIn("heard say This server ends in 5 minutes.", self.heard(key))
        self.passes(4 * MINUTE)
        self.assertIn("heard say This server ends in 1 minute.", self.heard(key))
        self.passes(59)
        self.assertEqual(self.heard(key).count("heard say"), 1, "each once")
        self.assertEqual(self.state(key), "playing")
        self.passes(1)
        state = self.service.state(key)
        self.assertEqual((state["state"], state["why"]), ("ended", "time_over"))
        self.assertNotIn("password", state)
        self.assertEqual(self.service._mine(key).choices["password"], "")
        self.refused("ended", self.service.restart, key)
        self.until(lambda: not self.service._games)
        self.assertEqual(list((self.config.work / "homes").iterdir()), [], "nothing is left behind")
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_used")
        self.passes(400 * DAY)
        self.refused("demo_used", self.service.start_demo, "1.2.3.4", CHOICES)
        self.refused("no_such_server", self.service.state, key)
        self.assertEqual(self.service.info("1.2.3.5")["demo"], "free")

    def test_one_home_of_ipv6_addresses_is_one_address(self):
        key = self.played("2001:db8:1:2::1")
        for same in ("2001:db8:1:2:ffff::9", "2001:db8:1:3::1"):
            self.refused("demo_running", self.service.start_demo, same, CHOICES)
        self.demo("2001:db8:2:3::1")
        self.service.stop(key)
        self.refused("demo_used", self.service.start_demo, "2001:db8:1:2:ffff::9", CHOICES)
        self.assertEqual(self.service.info("2001:db8:1:3::1")["demo"], "free", "a neighbour, perhaps")

    def test_who_has_many_networks_does_not_keep_the_places(self):
        for start in range(3):
            self.service.stop(self.demo(f"2001:db8:1:{start}::1"))
            self.until(lambda: not self.service._games)
        self.refused("too_many_starts", self.service.start_demo, "2001:db8:1:77::1", CHOICES)

    def test_a_game_whose_end_was_cut_short_does_not_go_on(self):
        key = self.demo()
        with mock.patch.object(self.service.store, "add_empty_start", side_effect=OSError("the disk is full")):
            with self.assertRaises(OSError):
                self.service.stop(key)
        self.assertEqual(len(self.service._games), 1)
        self.until(lambda: not self.service._games)
        key = self.demo("5.5.5.5")
        with mock.patch("threading.Thread.start", side_effect=RuntimeError("no more threads")):
            with self.assertRaises(RuntimeError):
                self.service.stop(key)
        self.until(lambda: not self.service._games)

    def test_a_machine_that_stood_still(self):
        key = self.played()
        self.config.jump = 30
        self.passes(20)
        left = self.service.state(key)["left"]
        for jump in (5 * MINUTE, 3600, -3600):
            with self.assertLogs("rental", "WARNING"):
                self.passes(jump)
            self.assertEqual((self.state(key), self.service.state(key)["left"]), ("playing", left))
        self.passes(20)
        self.assertEqual(self.service.state(key)["left"], left - 20)

    def test_one_server_in_trouble_stops_no_other_clock(self):
        first, second = self.demo("1.1.1.1"), self.demo("2.2.2.2")
        broken = self.game(first)
        with mock.patch.object(broken, "poke", side_effect=ValueError("?")), self.assertLogs("rental", "ERROR"):
            self.time += 10 * MINUTE + 1
            self.service.tick()
        self.assertEqual((self.state(first), self.state(second)), ("waiting", "ended"))

    def test_a_demo_nobody_came_to_is_not_used_up_three_times_a_day(self):
        for start in range(3):
            key = self.demo()
            if start == 1:
                self.service.stop(key)
                self.assertEqual(self.service.state(key)["why"], "stopped")
            else:
                self.passes(10 * MINUTE)
                self.assertEqual(self.state(key), "waiting")
                self.passes(1)
                self.assertEqual(self.service.state(key)["why"], "nobody_came")
            self.until(lambda: not self.service._games)
        self.refused("too_many_starts", self.service.start_demo, "1.2.3.4", CHOICES)
        self.time += DAY
        self.demo()

    def test_two_demos_and_who_presses_first_gets_the_last_place(self):
        self.demo("1.1.1.1")
        got, gate = [], threading.Barrier(6)

        def press(number):
            gate.wait()
            try:
                self.service.start_demo(f"2.2.2.{number}", CHOICES)
                got.append("started")
            except Refused as refused:
                got.append(refused.code)

        threads = [threading.Thread(target=press, args=(n,)) for n in range(6)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(sorted(got), ["full"] * 5 + ["started"])
        self.assertEqual(len({s.port for s in self.service.store.running()}), 2)
        info = self.service.info("3.3.3.3")
        self.assertEqual(info["demo"], "full")
        self.assertEqual(info["next_place"], 25 * MINUTE, "when nobody stays longer than they may")

    def test_the_same_person_twice_at_once(self):
        got, gate = [], threading.Barrier(4)

        def press():
            gate.wait()
            try:
                got.append(self.service.start_demo("1.2.3.4", CHOICES))
            except Refused as refused:
                got.append(refused.code)

        threads = [threading.Thread(target=press) for _ in range(4)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        self.assertEqual(got.count("demo_running"), 3)
        self.assertEqual(len(self.service.store.running()), 1)

    def test_no_server_when_the_memory_is_short(self):
        self.memory = self.config.memory_to_spare - 1
        self.refused("full", self.service.start_demo, "1.2.3.4", CHOICES)
        self.assertIsNone(self.service.info("1.2.3.4")["next_place"])
        self.memory += 1
        self.demo()

    def test_the_panel(self):
        key = self.demo()
        self.join(key)
        self.join(key, 2, "Boris <b>")
        self.service.change_level(key, "4_1_wasteland")
        self.until(lambda: self.service.state(key)["level"] == "4_1_wasteland")
        self.refused("bad_level", self.service.change_level, key, "4_1_wasteland\nquit")
        self.service.restart(key)
        self.assertIn("heard restart", self.heard(key))
        for seat, name in ((1, "Boris <b>"), (3, "Ann"), ("1", "Ann"), (None, "Ann"), (1, None)):
            self.refused("player_gone", self.service.kick, key, seat, name, False)
        self.service.kick(key, 1, "Ann", False)
        self.assertIn("kick 1 done", self.heard(key))
        self.service.kick(key, 2, "Boris <b>", True)
        self.assertIn("ban 2 done", self.heard(key))
        for wrong in ("", "x", key + "x", None):
            for call in (self.service.state, self.service.restart, self.service.stop):
                self.refused("no_such_server", call, wrong)
        self.service.stop(key)
        self.service.stop(key)
        self.assertEqual(self.service.state(key)["why"], "stopped")

    def test_the_key_is_written_down_nowhere(self):
        key = self.demo()
        for file in self.config.work.rglob("*"):
            if file.is_file():
                data = file.read_bytes()
                self.assertNotIn(key.encode(), data, file)
                self.assertNotIn(b"1.2.3.4", data, file)

    def test_a_game_that_breaks(self):
        key = self.service.start_demo("1.2.3.4", Choices.read(GOOD | {"level": "1_8_bossarena"}))
        with self.assertLogs("rental", "WARNING"):
            self.until(lambda: self.state(key) == "ended")
        self.assertEqual(self.service.state(key)["why"], "did_not_start")
        self.until(lambda: not self.service._games)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "free")
        key = self.played()
        self.game(key).order("dies")
        self.until(lambda: self.state(key) == "ended")
        self.assertEqual(self.service.state(key)["why"], "broke")
        self.until(lambda: not self.service._games)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "free", "they get another one")
        key = self.played()
        self.game(key).order("dies")
        self.until(lambda: self.state(key) == "ended" and not self.service._games)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "demo_used", "once")

    def test_a_game_that_hangs(self):
        self.config.silent = 1
        key = self.demo()
        self.game(key).order("deaf")
        self.refused("player_gone", self.service.kick, key, 1, "Ann", False)
        self.until(lambda: self.state(key) == "ended")
        self.assertEqual(self.service.state(key)["why"], "broke")
        self.until(lambda: not self.service._games)
        self.demo()

    def test_a_program_that_is_not_there(self):
        self.config.program = [str(self.config.work / "nothing")]
        with self.assertLogs("rental", "ERROR"):
            self.refused("did_not_start", self.service.start_demo, "1.2.3.4", CHOICES)
        self.assertEqual(self.service.info("1.2.3.4")["demo"], "free")

    def test_a_warning_waits_for_a_level_to_load(self):
        key = self.played()
        self.game(key).order("loads")
        self.passes(11 * MINUTE)
        self.assertEqual(self.service.state(key)["level"], "")
        self.assertNotIn("heard say", self.heard(key))
        self.game(key).order("map 1_1_jungle")
        self.passes(0)
        self.assertIn("heard say This server ends in 4 minutes.", self.heard(key))

    def test_the_service_starts_again_in_the_middle(self):
        key = self.played()
        waiting = self.demo("5.5.5.5")
        self.passes(5 * MINUTE)
        self.service.close()
        self.time += 3 * MINUTE
        self.begin()
        self.service.resume()
        self.assertEqual(self.state(key), "starting")
        self.time += 20  # the level loads
        self.until(lambda: self.state(key) == "playing" and self.state(waiting) == "waiting")
        state = self.service.state(key)
        self.assertEqual(state["left"], 10 * MINUTE, "the lost time is given back")
        self.assertEqual((state["address"], state["password"]), ("example.org:25610", "jungle_42"))
        self.assertEqual(state["level"], "last", "where the game was")
        self.assertEqual(self.service.state(waiting)["left"], 5 * MINUTE)
