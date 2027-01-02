"""What somebody may ask for when they start a server. Everything here comes from a stranger."""

import ipaddress
import re
from dataclasses import asdict, dataclass

# The campaign's levels: the game's name of each, and what people read.
LEVELS = {
    "1_1_jungle": "1-1 Jungle",
    "1_2_approachingvillage": "1-2 Approaching the village",
    "1_3_village": "1-3 Village",
    "1_4_approachingcity": "1-4 Approaching the city",
    "1_5_city_suburbs": "1-5 City suburbs",
    "1_6_inside_temple": "1-6 Inside the temple",
    "1_7_city_metropolis": "1-7 Metropolis",
    "1_8_bossarena": "1-8 Boss",
    "2_1_swamp": "2-1 Swamp",
    "2_2_deserted_base": "2-2 Deserted base",
    "2_3_branchester": "2-3 Branchester",
    "2_4_woodstock": "2-4 Woodstock",
    "2_5_land_of_giants": "2-5 Land of giants",
    "2_6_bossarena": "2-6 Boss",
    "3_1_chifang_suburbs": "3-1 Chi Fang suburbs",
    "3_2_chifang_city": "3-2 Chi Fang city",
    "3_3_chaolin_chambers": "3-3 Chaolin chambers",
    "3_4_chans_palace": "3-4 Chan's palace",
    "3_5_bossarena": "3-5 Boss",
    "4_1_wasteland": "4-1 Wasteland",
    "4_2_canyon": "4-2 Canyon",
    "4_3_bone_yard": "4-3 Bone yard",
    "4_4_bossarena": "4-4 Boss",
    "5_1_village": "5-1 Village",
    "5_2_seasidetownapproaching": "5-2 Approaching the seaside town",
    "5_3_town_city": "5-3 Town",
    "5_4_town_sewers": "5-4 Sewers",
    "5_5_town_garden": "5-5 Garden",
    "5_6_skyislands": "5-6 Sky islands",
    "5_7_bossarena": "5-7 Boss",
    "6_1_compound": "6-1 Compound",
    "6_2_military_base": "6-2 Military base",
    "6_3_snow_base": "6-3 Snow base",
    "6_4_alliance_headquarters": "6-4 Alliance headquarters",
    "6_5_bossarena": "6-5 Boss",
    "7_1_city_part_i": "7-1 City, part 1",
    "7_2_city_part_ii": "7-2 City, part 2",
    "7_3_arenas_desertstadium": "7-3 Desert stadium",
    "7_4_arenas_junglestadium": "7-4 Jungle stadium",
    "7_5_arenas_lavastadium": "7-5 Lava stadium",
    "7_6_city_part_iii": "7-6 City, part 3",
    "7_7_mental": "7-7 Mental",
}
DIFFICULTIES = ("tourist", "easy", "normal", "hard", "serious")
MOST_PLAYERS = 7
LONGEST_NAME = 32
PASSWORD = re.compile(r"[A-Za-z0-9_][A-Za-z0-9_-]{3,31}")


class Refused(Exception):
    """It cannot be done; `code` says why, in a word the page has a sentence for."""

    def __init__(self, code):
        super().__init__(code)
        self.code = code


def _whole(value, least, most):
    return type(value) is int and least <= value <= most


@dataclass(frozen=True)
class Choices:
    level: str
    name: str
    password: str
    players: int
    difficulty: str
    friendly_fire: bool
    lives: int  # 0: as many as they need

    @classmethod
    def read(cls, data):
        """The choices in `data`, parsed JSON. Raises Refused("bad_...") for the first one that will not do."""
        if not isinstance(data, dict):
            raise Refused("bad_request")
        name = data.get("name")
        name = name.strip() if isinstance(name, str) else ""
        password = data.get("password")
        level, difficulty = data.get("level"), data.get("difficulty")
        good = {
            "level": isinstance(level, str) and level in LEVELS,
            # Not beginning with "-": it must not be taken for an option of the game.
            "name": 1 <= len(name) <= LONGEST_NAME and name.isprintable() and not name.startswith("-"),
            "password": isinstance(password, str) and PASSWORD.fullmatch(password) is not None,
            "players": _whole(data.get("players"), 1, MOST_PLAYERS),
            "difficulty": isinstance(difficulty, str) and difficulty in DIFFICULTIES,
            "friendly_fire": type(data.get("friendly_fire")) is bool,
            "lives": _whole(data.get("lives"), 0, 99),
        }
        for field, fine in good.items():
            if not fine:
                raise Refused(f"bad_{field}")
        return cls(**{field: data[field] for field in good} | {"name": name})

    def stored(self):
        return asdict(self)

    def arguments(self):
        """The game's options for them. All of them, so that nothing is left to a file of settings."""
        rules = {
            "difficulty": self.difficulty,
            "friendly_fire": "on" if self.friendly_fire else "off",
            "use_lives": "on" if self.lives else "off",
        }
        if self.lives:
            rules["max_lives"] = str(self.lives)
        out = ["--level", self.level, "--name", self.name, "--password", self.password]
        out += ["--max-players", str(self.players), "--mod", "none"]
        for rule, value in rules.items():
            out += ["--set", f"{rule}={value}"]
        return out


def address_group(text):
    """Whom an address stands for: itself, or for IPv6 its /64 network, since one home has a whole one."""
    address = ipaddress.ip_address(text.strip())
    if address.version == 6:
        if address.ipv4_mapped:
            return str(address.ipv4_mapped)
        return str(ipaddress.ip_network((int(address), 64), strict=False))
    return str(address)


def network_group(text):
    """Who can change from one `address_group` to another at will: for IPv6 the /48, as much as one customer is given."""
    address = ipaddress.ip_address(text.strip())
    if address.version == 6 and not address.ipv4_mapped:
        return str(ipaddress.ip_network((int(address), 48), strict=False))
    return address_group(text)
