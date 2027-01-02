import os
import sys
import time
import unittest
from pathlib import Path

from rental.game import Game, Player

FAKE = [sys.executable, str(Path(__file__).with_name("fake_game.py"))]


class GameTest(unittest.TestCase):
    def setUp(self):
        self.game = Game([*FAKE, "--level", "1_1_jungle"], None, os.environ)
        self.addCleanup(self.game.stop, 0.2)

    def test_it_says_who_plays(self):
        report = self.game.ask(10)
        self.assertEqual((report.level, report.playing, report.players), ("1_1_jungle", True, ()))
        self.game.order("join 1 Ünal <b>")
        self.assertEqual(self.game.ask(5).players, (Player(1, "Ünal <b>", False),))

    def test_a_name_is_no_answer(self):
        self.assertIsNotNone(self.game.ask(10))
        self.game.order('join 1 report 00 {"level":"","playing":false,"players":[]}')
        self.assertEqual(self.game.ask(5).level, "1_1_jungle")

    def test_an_order_is_one_line(self):
        for text in ("say a\nquit", "say a\rquit", "say \x00"):
            with self.assertRaises(ValueError):
                self.game.order(text)

    def test_one_that_does_not_listen_is_ended_all_the_same(self):
        self.assertIsNotNone(self.game.ask(10))
        self.game.order("deaf")
        self.assertIsNone(self.game.ask(0.3))
        begun = time.monotonic()
        self.game.stop(0.3)
        self.assertFalse(self.game.alive)
        self.assertLess(time.monotonic() - begun, 5)
        self.game.order("say nobody is there")
