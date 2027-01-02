# Co-op servers to rent: a free demo, paid hours, a control panel

Status: approved by the owner. Date: 2027-01-02.
"Owner" marks what the owner decided; "call" marks what the writer chose and the owner may change.

## Intent

Some players cannot host a co-op game themselves (a phone, a router they cannot open, no PC that stays on). They should get a server of their own
in a minute, try it for nothing, and keep it for some hours for a small sum. The aim is to help these players; money is a welcome extra, not the
point (owner). What is sold is the running of a dedicated server. No game files are given to anybody; players bring their own copy (owner).

## Goals

1. A demo server for 15 minutes of play, free, with a password (owner).
2. A rented server for 1 to 24 hours with an address and a port (owner).
3. The player chooses the level, the password and the main rules before it starts (owner).
4. A control panel for the one who started it: change the level, kick a player, see the time left (owner).
5. One demo per IP address, for good (owner).
6. Two ways in, a web page and a Telegram bot, with the same servers behind both (owner).
7. Payment with Telegram Stars (owner).

## Non-goals

PayPal or cards (may follow on the web page), servers on a second machine, mods, accounts with passwords, a public list of rented servers,
keeping a game after the rental ends, a remote console in the game itself (T08-020b stays as it is).

## Anti-goals (a failure even if it works)

- The owner's VPN or the public co-op server on the same machine gets slow or stops.
- Somebody pays and gets no server, or a server that somebody else controls.
- Bot token, passwords or players' addresses show up in the repository, in a log or in a public place.

## Today

- `ss2-app --dedicated` takes the level, the password, the number of players and the rules on its command line, and the orders `status`, `kick`,
  `ban`, `map` and `quit` on its standard input. It prints to its log.
- The owner's machine: 6 virtual processors, 3 GB of memory, about 2.4 GB free. A server took 95 MB there with nobody on it (2027-01-02) and
  256 MB in an older measurement (T08-124). Seven test players cost about a sixth of one core of a laptop (T08-135). **People playing on several servers at once were never measured.**
- Caddy serves the download page with a certificate. Ports 80 and 443 TCP and 25600 UDP are open; the ports for rented servers are not.

## Approaches

| | For | Against |
|---|---|---|
| A. Web page, paid with Stars | every phone and PC; sees the IP address | paying needs Telegram |
| B. All in a Telegram bot | least work; the community is there | nothing for players without Telegram; a bot sees no IP address |
| C. Web page, paid with PayPal | more people can pay | Business account, fees, disputes |

**Chosen by the owner: A and B together.** One service does the work; the page and the bot only talk to it.

## How it looks

The web page, `/server/` on the existing site:

    Level [2_3 Branchester]  Password [jungle42]  Players [7]  Difficulty [Normal]
    More rules: friendly fire, lives
    [ Free demo, 15 minutes ]        [ Rent ]  3 hours: 45 Stars

    Your server   serioussam2rs.duckdns.org:25611   password jungle42   02:41:10 left
    Level 2_3 [change]   Players: Anna [kick] [10 min]  Boris [kick] [10 min]
    [Restart chapter]  [Add hours]  [Stop]

The bot offers the same with buttons: *New server*, *My servers*, and for each server *Level*, *Players*, *Add hours*, *Stop*.

Both speak English and Russian, by the language of the browser or of Telegram (call).

## Behaviour

**Demo.** The 15 minutes begin when the first player joins (owner: "15 minutes of play"); the server ends after 30 minutes in any case (call). If nobody
joins within 10 minutes it stops and the demo is not used up; an address gets three such empty starts a day (call). Players read in the chat when
5 minutes and 1 minute are left, with the address of the page.

**One demo per IP address.** IPv6 addresses count by their /64 network (call), because one home has a whole network. What counts only for a while (a demo that runs, empty starts) goes by
the /48, or somebody with many networks could keep the places taken. A demo that our machine broke off is given back, once for an address (call, after the review). The bot cannot see an address, so its *Demo*
button opens the web page with a link of its own that is good for half an hour, and the page checks the address; the Telegram account is counted too (call). Whoever passes such a link on controls the server that is started with it, so the page says so. Mobile operators put many
people behind one address, so some are refused who never had a demo: the page says so and names the Telegram group, and the owner can free an address.

**Rental.** Whole hours, 1 to 24. The clock begins when the server is ready to be joined. *Add hours* extends it, at most to 24 hours ahead of now (call). Warnings
in the chat at 15, 5 and 1 minutes. At the end the players are told, and the server stops.

**Price (confirmed by the owner).** A setting, not code: 15 Stars for each of the first 3 hours, 8 for each up to 12, 3 for each after that:
1 h 15, 3 h 45, 6 h 69, 12 h 117, 24 h 153 Stars. Telegram credits developers 0.013 USD a Star, so that is about 0.20 to 2.00 USD. Stars can be withdrawn
after up to 21 days through Fragment.

**Payment.** The service reserves a place for 10 minutes and makes an invoice link; the page opens it in Telegram, the bot shows it directly. When Telegram asks
before the payment, the service says no if the place is gone. One unpaid order at a time and five a day for each network (call). Only Telegram's message that the payment succeeded starts the server; the same payment
never starts two. If the server is not ready within 2 minutes, or the machine fails for more than 10 minutes, all Stars go back by themselves (call). Who
stops early gets nothing back by itself; the owner can refund by hand. A rented server that breaks down goes on by itself up to three times, with the lost time given
back; after that it ends and the Stars go back (call). A payment that comes after its place was given up goes back too, as does a second payment for one link (call).

**Panel.** Who starts a server gets a secret link, and the bot also lists the servers of its own user. The link is the key: whoever has it controls the
server. There are two ways to throw somebody out (call): *Kick* (they may come back at once) and *Kick for 10 minutes* (the server's `ban`). The second goes by the
address, so nobody new from the same home or phone network gets in meanwhile; the page says so. A password change is not possible while the server runs (call).

**No room.** At most 4 servers besides the public one, of them at most 2 demos (call; the real number comes from the measurement). None starts when less
than 600 MB of memory are free. The page then says when the next place becomes free.

**Owner's orders in the bot**, for the owner's Telegram account only: list, stop, refund, free an address for a demo, and pause (no new servers).

## Parts

1. **The game server** (`ss2-app`) learns three orders on standard input: `report` (one line of JSON: level, loading or not, the players with number and name),
   `say TEXT` (a line in the chat) and `restart` (the chapter again). Nothing else in the game changes, and nothing in the network format.
2. **The service**, `tools/server-rental/`: Python 3.12 with its standard library only (call: it is on the machine already, and brings no new dependency;
   the Rust workspace has no HTTPS client or database). It holds the state in SQLite, starts each game server as a child, sends it orders, reads its answers, and keeps the clock.
   It listens on the machine itself only; Caddy passes `/server/api/` on to it.
3. **The web page**: static files beside the download page, in its look, talking to the service.
4. **The bot**: part of the service, asking Telegram for news (no open port needed).

If the service restarts, every server with time left starts again on the same port with the same password, at the level and chapter it had (`--level last`);
time that was lost is added (call).

Each server gets a folder of its own as its home (call), empty at the start of every rental: the game keeps its place and its options files there, by port, and the next
renter of a port must not begin in the last one's level. The service passes every choice itself (level, rules, sprinting, `--mod none`), so nothing comes from a file left behind.

## Constraints

- **Safety of the machine.** The service and its servers run under an account of their own, closed in like `ss2rs.service`, with one memory and processor limit for all of them
  together, below the VPN and the public server. UDP ports 25610 to 25619.
- **Input is hostile.** Level and rules come from fixed lists; the name has 1 to 32 printable characters; the password 4 to 32 letters, digits, `-`, `_`, not beginning
  with `-`. Commands are started without a shell. Limits on requests per address and on their size. A kick names number and player, so that a seat taken by somebody else is not hit.
- **Secrets.** The bot token is in a file on the machine that only the service can read; the owner puts it there and never into a chat. Panel keys are random, 128 bits, and
  stand behind the `#` of the link, which browsers do not send and servers do not log.
- **Privacy.** The demo rule is for good, so its record stays for good too (call): a keyed hash of the address and the Telegram account's number, nothing else. The key never changes,
  or the rule would be forgotten. Everything else about a rental goes 30 days after its end, except the payment numbers for refunds. The page says so.
- **No encryption in the game** (T08-027): the page asks for a password that is used nowhere else.
- **Telegram's rules:** the bot answers `/terms`, `/support` and `/paysupport`; digital services inside a bot are sold for Stars only; taxes are the owner's matter.
- No IP address of the machine and no game content in the repository.

## Order of work

1. The three orders in the game server.
2. The service and the web page with the demo and the panel, tried on the writer's PC.
3. A measurement on the owner's machine while nobody plays: several servers with test players, and the VPN beside them. It sets the number of places.
4. The bot.
5. Payment with Stars, tried with a price of 1 Star and a refund.
6. A security review of the whole, then it opens.

Each step is useful alone, and steps 1 and 2 do not wait for the owner.

**Needed from the owner:** a bot made with @BotFather and its token put on the machine; a yes to opening UDP 25610 to 25619; the prices; a yes before step 3 runs and before it opens to everybody.

## Tests

Unit tests with a fake game server and a fake Telegram: the clock, one demo per address, no double start for one payment, refund when a server does not start,
a restart in the middle, full house, hostile input. They run in CI. Then one real pass of each way in.

## Left to the builder

Tables, file layout, wording, how the level list is made, how often the page asks for news, the look within the existing page's style.
