# Servers for a while

Starts dedicated co-op servers of SS2RS for people who ask for one on a web page or in Telegram, and lets them control it (T08-200, T08-201). The design, with the reasons, is
[`docs/superpowers/specs/2027-01-02-server-rental-design.md`](../../docs/superpowers/specs/2027-01-02-server-rental-design.md). Today: the free demo,
the panel and the bot. Paid hours are not built yet.

Python 3.12 or newer and a game server newer than 0.1.9 (it has to know `report`, `say` and `restart`, T08-199); nothing else to install. The game files stay on the machine: nobody can download them here.

| | |
|---|---|
| `rental/choices.py` | what somebody may ask for |
| `rental/game.py` | one game server: its orders and answers |
| `rental/service.py` | who may start one, and its clock |
| `rental/store.py` | what outlives a restart (SQLite) |
| `rental/web.py` | the JSON the page asks for |
| `rental/telegram.py` | the bot: the same servers, with buttons |
| `www/` | the page |

## A try on your own PC

```
python -m rental my.toml
```

with a `my.toml` like this, then open `http://localhost:25680/server/`:

```
program = 'C:\SS2RS\ss2-app.exe'
data = 'C:\Games\Serious Sam 2'
work = 'rental-work'
host = "localhost"
www = "www"
options = ["--portable"]
```

`--portable` keeps the servers away from your own settings on Windows; they share one folder then, which is only good for a try. On Linux each has a home of its own.

## On a server (Linux)

1. An account: `useradd --system --home-dir /var/lib/ss2rs-rental --shell /usr/sbin/nologin ss2rent`. It has to be able to read the game files and no more.
2. This folder to `/opt/ss2rs-rental`, and the settings to `/etc/ss2rs-rental.toml` (`python3 -m rental` alone prints all of them).
3. [`ss2rs-rental.service`](ss2rs-rental.service) to `/etc/systemd/system/`, then `systemctl enable --now ss2rs-rental`.
4. The web server in front, which has the certificate. With Caddy, inside the site:

   ```
   handle /server/api/* {
       reverse_proxy 127.0.0.1:25680
   }
   handle_path /server/* {
       root * /opt/ss2rs-rental/www
       file_server
   }
   ```

   The page needs `connect-src 'self'` in a `Content-Security-Policy`. The service believes the last address in `X-Forwarded-For`, which Caddy writes itself, so
   **do not let its port be reached from outside** (it listens on 127.0.0.1 only).

   Caddy writes down who asked when the service does not answer (during an update, say). To keep visitors' addresses out of its log, put this into the
   options at the top of the `Caddyfile`. The key of a panel travels in the `Authorization` header, which Caddy leaves out of its logs unless it is told otherwise:

   ```
   log default {
       exclude http.log.error
   }
   ```
5. Open the UDP ports `first_port` to `last_port` in the firewall.

### The bot

It is part of the service and asks Telegram for news itself, so it needs no open port. A bot cannot see anybody's address: its *Demo* button makes a link to the page, good
once and for half an hour, and the server then belongs to that Telegram account too.

1. Make one with [@BotFather](https://t.me/BotFather) (`/newbot`).
2. Put its token, and nothing else, into `/etc/ss2rs-rental.token`, readable for root and the service only:
   `install -m 640 -o root -g ss2rent /dev/stdin /etc/ss2rs-rental.token`, then paste the token, Enter, Ctrl+D. **Whoever has the token has the bot:** it belongs in no chat, no
   repository and no screenshot. If it gets out, `/revoke` at @BotFather makes a new one.
3. In the settings: `telegram_token_file = "/etc/ss2rs-rental.token"`, and restart the service.
4. Write `/id` to the bot; the number it answers goes into the settings as `telegram_owner`. That account alone may use these:

| | |
|---|---|
| `/all` | all servers that run |
| `/end NUMBER` | stops one |
| `/free CODE` | somebody may have a demo again; the page and the bot show them their code when they are refused |
| `/pause`, `/go` | no new servers, for example before an update; and again |

`work/secret` is the key of the scrambled addresses. Without it nobody is known to have had a demo, so keep it with the database.

An update of the program: stop the service, change the files, start it. Running servers go on where they were with the lost time given back, but their players have to join again.

## Tests

```
python -m unittest discover -s tests -t .
```

They use stand-ins for the game (`tests/fake_game.py`) and for Telegram. What they do not cover: the real game, the real Telegram, a real web server in front, and many servers at once. The lines for Caddy and the systemd unit have not been run yet either.
