# Server rental, steps 1 and 2: implementation plan

> **For agentic workers:** use superpowers:executing-plans. Steps use checkbox syntax.

**Goal:** a player opens a web page, starts a demo co-op server with a level and a password, and controls it from a panel; tried on a PC, nothing installed on the owner's machine.

**Architecture:** `ss2-app --dedicated` learns three orders on standard input. A Python service starts game servers as children, talks to them over standard input and output, keeps its state in SQLite and answers a small JSON interface that a static page uses.

**Tech stack:** Rust (`ss2-app`), Python 3.12 standard library, plain HTML, CSS and JavaScript.

**Spec:** `docs/superpowers/specs/2027-01-02-server-rental-design.md`

## Global constraints

- Python standard library only. No new Rust dependency. No change to the network format.
- Demo: 15 minutes from the first join, 30 minutes at most, 10 minutes without anybody ends it and does not use it up, 3 such empty starts a day for an address.
- One demo for an address, for good; IPv6 by its /64; kept as a keyed hash.
- At most 4 servers, of them 2 demos; none with less than 600 MB of memory free. UDP ports 25610 to 25619.
- Name 1 to 32 printable characters; password 4 to 32 of letters, digits, `-`, `_`, not beginning with `-`; level, difficulty and rules from fixed lists. No shell.
- Panel key 128 random bits, behind the `#` of the link, sent as a header, stored as a hash.
- The service listens on 127.0.0.1 only. No password, key or address in its log.
- Warnings in the chat at 5 minutes and 1 minute. English and Russian.
- Renting, prices, the bot and payment are later steps: the page does not offer them yet.

## Review focus

1. Two people press *Free demo* in the same second for the last place: one gets it, the other is told that it is full.
2. The same person presses twice or opens two tabs: one server, not two.
3. The seat of the player to be kicked was taken by somebody else meanwhile: nobody is kicked, and the page says so.
4. A player's name that looks like an answer of the game server (`report ...`) or like HTML: it changes nothing and is shown as text.
5. The game server dies or hangs: the place becomes free, the page says what happened, and a demo nobody played is not used up.

## Task 1: three orders for the dedicated server (T08-199)

**Files:** `crates/ss2-app/src/app_dedicated.rs`, `app_dedicated_tests.rs`, `docs/DEDICATED_SERVER.md`, roadmap, changelog.

**Produces**, on standard input, answered in the log at `info`:
- `report MARK` (`MARK`: 1 to 32 letters and digits) → `report MARK {"level":"1_1_jungle","playing":true,"players":[{"seat":1,"name":"Ann","away":false}]}` on one line; `"level":""` and `"playing":false` while a level loads.
- `say TEXT` → the chat line of the server, or `nobody hears it: a level is loading`.
- `restart` → the chapter again, or the level from its start where it has no chapter.

- [ ] Test `the_console_knows_its_orders`: `report a1` is `Order::Report("a1")`, `report` and `report a-1` are `Unknown`, `say  hello  there ` is `Order::Say("hello  there")`, `say` is `Unknown`, `restart` is `Order::Restart`, `restart now` is `Unknown`.
- [ ] Test `a_report_is_one_line_that_a_program_can_read`: a name with `"`, `\`, a line feed and `Ü` is escaped as JSON asks.
- [ ] Test `the_servers_owner_speaks_and_starts_the_chapter_again`: `say` reaches the chat as the host's line; `restart` in a level without chapters loads it again.
- [ ] See them fail, write `Order::{Report, Say, Restart}`, `fn report_line(mark, level, players) -> String`, and their arms in `App::obey`; the vote's `Wish::Restart` and the order share one function. See them pass.
- [ ] Docs, roadmap line, changelog line; the checks; pull request.

## Task 2: what may be asked for (T08-200, as tasks 3 to 7)

**Files:** `tools/server-rental/rental/choices.py`, `tests/test_choices.py`.

**Produces:** `Choices(level, name, password, players, difficulty, friendly_fire, lives)`; `Choices.read(data: object) -> Choices`, raising `Refused(code: str)`; `choices.arguments() -> list[str]`; `LEVELS: list[str]`; `address_group(text: str) -> str`.

- [ ] Tests: a good one gives exactly the arguments expected (`--mod none` among them); each field wrong, missing or of a wrong type gives `Refused("bad_<field>")`; `--host` as a password or name cannot become an option; `address_group("2001:db8:1:2:3::4") == "2001:db8:1:2::/64"`, IPv4 as it is, `::ffff:1.2.3.4` as `1.2.3.4`.

## Task 3: the memory (`rental/store.py`)

**Produces:** `Store(path)`; `add(server)`, `update(id, **fields)`, `running() -> list[Row]`, `by_key(hash)`, `use_demo(address_hash, now)`, `demo_used(address_hash) -> bool`, `empty_starts(address_hash, since) -> int`, `free(address_hash)`, `forget_before(time)`.

- [ ] Tests: it survives closing and opening; `forget_before` leaves the demo record.

## Task 4: one game server (`rental/game.py`)

**Produces:** `Game(command, home, log)`; `start()`, `ask(timeout) -> Report | None`, `order(text)`, `stop(timeout)`, `alive`.

- [ ] Tests with `tests/fake_game.py`, a small program that answers as task 1 says: a report with a wrong mark is passed over (review focus 4); a server that does not answer gives `None`; `stop` ends one that ignores `quit`; an order with a line feed is refused.

## Task 5: the servers and their clock (`rental/service.py`)

**Produces:** `Service(config, store, now, start_game)`; `start_demo(address, choices) -> key`, `state(key) -> dict`, `change_level(key, level)`, `kick(key, seat, name, for_a_while)`, `restart(key)`, `stop(key)`, `tick()`, `resume()`, `info(address) -> dict`.

- [ ] Tests, with a clock that is moved by hand: every number of the global constraints; review focus 1, 2, 3 and 5; the time lost by a restart of the service is added; `info` says when the next place is free.

## Task 6: the interface (`rental/web.py`, `rental/__main__.py`)

`GET /server/api/info`, `POST /server/api/demo`, `GET /server/api/server`, `POST /server/api/server/{level,kick,restart,stop}`; the key in `X-Server-Key`; errors as `{"error": code}`.

- [ ] Tests over a real socket: a body over 4096 bytes, no JSON, another content type, an unknown path, a wrong key, too many requests from one address (429), the address taken from the last `X-Forwarded-For`.

## Task 7: the page (`tools/server-rental/www/`) and the way to install it

- [ ] `index.html`, `server.css`, `server.js`: the form and the panel of the spec, English and Russian, text only through `textContent`.
- [ ] `README.md`, `ss2rs-rental.service`, the Caddy lines; the tests run in CI's `lint` job.
- [ ] One real try on the PC: the service with the real `ss2-app`, a demo started from the page in a browser, a test player joins, level changed, kicked, stopped. Looked at on a phone's width too.
