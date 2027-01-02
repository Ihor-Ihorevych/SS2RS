# Servers for a while

Starts dedicated co-op servers of SS2RS for people who ask for one on a web page or in Telegram, and lets them control it (T08-200, T08-201, T08-203). The design, with the reasons, is
[`docs/superpowers/specs/2027-01-02-server-rental-design.md`](../../docs/superpowers/specs/2027-01-02-server-rental-design.md). The free demo,
the panel, the bot, and hours for Telegram Stars, which are off until `rental = true` stands in the settings.

Python 3.12 or newer and a game server newer than 0.1.9 (it has to know `report`, `say` and `restart`, T08-199); nothing else to install. The game files stay on the machine: nobody can download them here.

| | |
|---|---|
| `rental/choices.py` | what somebody may ask for |
| `rental/game.py` | one game server: its orders and answers |
| `rental/service.py` | who may start one, and its clock |
| `rental/store.py` | what outlives a restart (SQLite) |
| `rental/web.py` | the JSON the page asks for |
| `rental/renting.py` | paid hours: orders, payments, and Stars that go back |
| `rental/telegram.py` | the bot: the same servers, with buttons, and the payments |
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

1. An account: `useradd --system --home-dir /var/lib/ss2rs-rental --shell /usr/sbin/nologin ss2rent`. It has to be able to read the game files and no more, for example with `--groups` and the group that owns them.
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
   options at the top of the `Caddyfile`; it holds for every site of that Caddy. The key of a panel travels in the `Authorization` header, which Caddy leaves out of its logs unless it is told otherwise:

   ```
   log default {
       format filter {
           wrap json
           fields {
               request>remote_ip delete
               request>client_ip delete
               request>headers>X-Forwarded-For delete
           }
       }
   }
   ```
5. Open the UDP ports `first_port` to `last_port` in the firewall.

### The bot

It is part of the service and asks Telegram for news itself, so it needs no open port. A bot cannot see anybody's address: its *Demo* button makes a link to the page, good
for half an hour, and the server then belongs to that Telegram account too.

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
| `/paid` | the last ten payments |
| `/refund NUMBER` | gives one back; its server goes on, `/end` stops that |
| `/free CODE` | somebody may have a demo again; the page and the bot show them their code when they are refused |
| `/pause`, `/go` | no new servers, for example before an update; and again |

### Paid hours

`rental = true` in the settings, with the bot; `prices` says what an hour costs. Before it is opened: set a price of 1 Star for the first hours, rent one, add an hour, and give both back with `/refund`.

- **Without real Stars:** Telegram has [test servers](https://core.telegram.org/bots/features#testing-your-bot) with accounts, bots and Stars of their own. A bot made there works with `telegram_test = true`.
  Use a second copy of the service for it, with its own settings, `work`, `listen`, ports and page (the page works under any path, if `PATH/api/` leads to the service's `/server/api/`).
- The Stars arrive at the bot; @BotFather shows them and how to take them out.
- The database holds which payment was for what, and is needed to give Stars back. If it is lost, a payment that arrives for an order nobody knows goes back by itself.
- A payment that cannot be written down (a full disk) goes back by itself after about two minutes.
- A rented server that breaks down a fourth time is paid back in full, also at the end of its time. Whoever found a way to crash the game could play for nothing again and again: look at `/paid` now and then.
- **An update:** `/pause`, wait ten minutes so that nobody is just paying, stop the service, change the files, start it, `/go`. A rented server that was away for more than ten minutes ends and is
  paid back, so be quicker than that.

`work/secret` is the key of the scrambled addresses. Without it nobody is known to have had a demo, so keep it with the database.

An update of the program: stop the service, change the files, start it. Running servers go on where they were with the lost time given back, but their players have to join again.

## How much it takes

Measured on 2027-01-02 on a rented machine with 6 virtual cores and 3 GB of memory (Ubuntu 24.04, systemd 255), with the limits of `ss2rs-rental.service` and all test players on the same machine:

| | |
|---|---|
| An empty server | 85 to 150 MB, up to 177 MB while it starts; under 1 % of a core; ready after 6 to 9 s |
| A server with 7 test players who walk and shoot | 11 to 17 % of a core, hardly more memory |
| Four of them, 28 players | 12 % of the whole machine with the test players' own share, every simulation step on time (60 a second), no gap over 64 ms |
| All four change the level at once | one second at 62 % of the machine |
| The service stopped and started | stopped in 0.7 s, all four servers back after 8 s, with the lost time given back |

The levels were 1-1, 1-3, 2-4 and 7-4, then 1-2 on all. Not measured: the traffic on a real line, real players deep in a big fight, and the other levels.

## Tests

```
python -m unittest discover -s tests -t .
```

They use stand-ins for the game (`tests/fake_game.py`) and for Telegram. What they do not cover: the real game, the real Telegram, a real web server in front, and many servers at once. The unit and the lines for Caddy (2.6, Ubuntu 24.04) were run on 2027-01-02, with one test player from outside and a restart in the middle.
