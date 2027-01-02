"""python3 -m rental SETTINGS.toml"""

import logging
import os
import secrets
import signal
import sys
import threading
import tomllib
from pathlib import Path

from .service import Config, Service
from .telegram import Api, Bot
from .web import Server

EXAMPLE = """\
program = "/opt/ss2rs/ss2-app"
data = "/srv/ss2"             # the folder with your own Serious Sam 2
work = "/var/lib/ss2rs-rental"
host = "example.org"          # what the players type, without the port
listen = 25680                # for the web server on this machine
first_port = 25610
last_port = 25619
most = 4                      # servers at once
most_demos = 2
page = "https://example.org/server/"
help = "https://t.me/example"
# telegram_token_file = "/etc/ss2rs-rental.token"  # with a bot: what @BotFather gave for it, and nothing else
# telegram_owner = 123456789  # the account that may use /owner; the bot tells everybody their own number for /id
# www = "www"                 # serves the page too, for a try without a web server
"""


def the_secret(work):
    """The key of the addresses' hashes, made at the first start."""
    path = work / "secret"
    if not path.exists():
        work.mkdir(parents=True, exist_ok=True)
        with open(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as file:
            file.write(secrets.token_bytes(32))
    secret = path.read_bytes()
    if len(secret) != 32:
        raise SystemExit(f"{path} is damaged: who has had a demo cannot be told without it")
    return secret


def read_settings(text):
    settings = tomllib.loads(text)
    known = tomllib.loads(EXAMPLE).keys() | {"www", "options", "telegram_token_file", "telegram_owner"}
    if unknown := settings.keys() - known:
        raise SystemExit(f"unknown settings: {', '.join(sorted(unknown))}. They are:\n\n{EXAMPLE}")
    if missing := {"program", "data", "work", "host"} - settings.keys():
        raise SystemExit(f"missing settings: {', '.join(sorted(missing))}. For example:\n\n{EXAMPLE}")
    if "telegram_token_file" in settings and not settings.get("page", "").startswith("https://"):
        raise SystemExit("the bot sends people to the page: it needs `page`, with https")
    owner = settings.get("telegram_owner")
    if owner is not None and type(owner) is not int:
        raise SystemExit("telegram_owner is a number, without quotes")
    return settings


def the_bot(settings, service):
    if "telegram_token_file" not in settings:
        return None
    path = Path(settings["telegram_token_file"])
    try:
        return Bot(service, Api(path.read_text(encoding="utf-8").strip()), settings.get("telegram_owner"))
    except (OSError, ValueError):
        # Without the file's text: it may be the token after all, with a letter too many.
        raise SystemExit(f"{path} cannot be read, or holds something else than the token of a bot") from None


def main():
    if len(sys.argv) != 2:
        raise SystemExit(f"{__doc__}\n\nThe settings:\n\n{EXAMPLE}")
    os.umask(0o077)
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
    settings = read_settings(Path(sys.argv[1]).read_text(encoding="utf-8"))
    work = Path(settings["work"]).resolve()
    config = Config(
        program=[settings["program"], "--data", settings["data"], *settings.get("options", [])],
        work=work,
        secret=the_secret(work),
        host=settings["host"],
        ports=range(settings.get("first_port", 25610), settings.get("last_port", 25619) + 1),
        most=settings.get("most", 4),
        most_demos=settings.get("most_demos", 2),
        page=settings.get("page", ""),
        help=settings.get("help", ""),
    )
    ended = threading.Event()
    for name in (signal.SIGINT, signal.SIGTERM):
        signal.signal(name, lambda *_: ended.set())
    service = Service(config)
    bot = the_bot(settings, service)
    service.resume()
    www = settings.get("www")
    server = Server(("127.0.0.1", settings.get("listen", 25680)), service, www and Path(www).resolve())
    threading.Thread(target=server.serve_forever, daemon=True).start()
    if bot:
        bot.start()
    logging.info("ready on port %d%s", server.server_address[1], ", with the bot" if bot else "")
    while not ended.wait(1):
        try:
            service.tick()
        except Exception:
            logging.exception("the clock missed a beat")
    if bot:
        bot.close()
    server.shutdown()
    service.close()


if __name__ == "__main__":
    main()
