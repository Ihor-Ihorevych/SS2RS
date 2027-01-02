import unittest

from rental.choices import LEVELS, Choices, Refused, address_group, network_group

GOOD = {
    "level": "2_3_branchester",
    "name": " Anna's game ",
    "password": "jungle_42",
    "players": 7,
    "difficulty": "hard",
    "friendly_fire": True,
    "lives": 5,
}


class ChoicesTest(unittest.TestCase):
    def test_the_games_options(self):
        self.assertEqual(
            Choices.read(GOOD).arguments(),
            ["--level", "2_3_branchester", "--name", "Anna's game", "--password", "jungle_42", "--max-players", "7"]
            + ["--mod", "none", "--set", "difficulty=hard", "--set", "friendly_fire=on", "--set", "use_lives=on"]
            + ["--set", "max_lives=5"],
        )
        endless = Choices.read(GOOD | {"lives": 0, "friendly_fire": False}).arguments()
        self.assertIn("use_lives=off", endless)
        self.assertIn("friendly_fire=off", endless)
        self.assertFalse(any("max_lives" in a for a in endless))

    def test_what_will_not_do(self):
        bad = {
            "level": ["", "last", "1_1_JUNGLE", "--host", None, 1, ["1_1_jungle"], {}],
            "name": ["", "  ", "x" * 33, "a\nb", "a\x00", "--host", "\u202ename", None, 5],
            "password": ["", "abc", "x" * 33, "-abcd", "--host", "with space", "пароль", "abcd\n", None, 12345],
            "players": [0, 8, -1, "4", 2.0, True, None],
            "difficulty": ["", "Hard", "hard ", None, 3, ["hard"]],
            "friendly_fire": ["on", 1, 0, None],
            "lives": [-1, 100, "3", False, None, 1.5],
        }
        self.assertEqual(bad.keys(), GOOD.keys())
        for field, values in bad.items():
            for value in values:
                with self.subTest(field=field, value=value), self.assertRaises(Refused) as refused:
                    Choices.read(GOOD | {field: value})
                self.assertEqual(refused.exception.code, f"bad_{field}")
            missing = {k: v for k, v in GOOD.items() if k != field}
            with self.assertRaises(Refused):
                Choices.read(missing)
        for data in (None, [], "x", 3):
            with self.assertRaises(Refused) as refused:
                Choices.read(data)
            self.assertEqual(refused.exception.code, "bad_request")

    def test_what_is_not_asked_for_is_left_out(self):
        self.assertEqual(Choices.read(GOOD | {"port": 1}), Choices.read(GOOD))

    def test_the_whole_campaign(self):
        self.assertEqual(len(LEVELS), 42)
        self.assertEqual([n[:3].replace("_", "-") for n in LEVELS], [t[:3] for t in LEVELS.values()])

    def test_whom_an_address_stands_for(self):
        self.assertEqual(address_group(" 1.2.3.4 "), "1.2.3.4")
        self.assertEqual(address_group("::ffff:1.2.3.4"), "1.2.3.4")
        self.assertEqual(address_group("2001:db8:1:2:3::4"), "2001:db8:1:2::/64")
        self.assertEqual(network_group("2001:db8:1:2:3::4"), "2001:db8:1::/48")
        self.assertEqual(network_group("::ffff:1.2.3.4"), "1.2.3.4")
        self.assertEqual(network_group("1.2.3.4"), "1.2.3.4")
        with self.assertRaises(ValueError):
            address_group("nobody")
