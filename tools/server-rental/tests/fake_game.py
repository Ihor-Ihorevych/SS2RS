"""Stands in for `ss2-app --dedicated`: the same orders and answers, no game. Extra orders move its players about."""

import json
import sys
import time

players, level, deaf = {}, "", False
for stream in (sys.stdin, sys.stdout):
    stream.reconfigure(encoding="utf-8")


def say(text):
    print(f"2027-01-02T00:00:00Z  INFO ss2_app::app::dedicated: {text}", flush=True)


arguments = sys.argv[1:]
level = arguments[arguments.index("--level") + 1]
if level == "1_8_bossarena":  # the one that does not start, here
    say("no such level")
    sys.exit(3)
say("dedicated server: type " + json.dumps(arguments))
for line in sys.stdin:
    word, _, rest = line.strip().partition(" ")
    if deaf:
        continue
    if word == "report":
        seated = [{"seat": seat, "name": name, "away": False} for seat, name in players.items()]
        say(f"report {rest} " + json.dumps({"level": level, "playing": bool(level), "players": seated}))
    elif word == "quit":
        break
    elif word == "map":
        level = rest
    elif word in ("kick", "ban"):
        players.pop(int(rest), None)
        say(f"{word} {rest} done")
    elif word == "join":  # join SEAT NAME
        seat, _, name = rest.partition(" ")
        players[int(seat)] = name
        say(f"{name} joined")
    elif word == "loads":
        level = ""
    elif word == "deaf":
        deaf = True
    elif word == "frozen":  # reads nothing any more
        time.sleep(60)
    elif word == "dies":
        sys.exit(1)
    else:
        say(f"heard {word} {rest}")
while deaf:
    time.sleep(1)
