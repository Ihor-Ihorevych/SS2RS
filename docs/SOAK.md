# Soak test with headless bots

`net-tool netsim soak` (T08-029; `tools/net-tool`, `net_tool::soak`) runs N scripted clients and one server for M minutes of **virtual time** over a conditioned link (`ss2_net::netsim`, presets in
`docs/NET_TOOL.md`), using the **real session layer** (`ss2_net::session`) and the **real input stream** (`ss2_net::inputstream`), and **checks invariants** instead of printing impressions. It exits 0 when they hold, **1** when
one does not (the failures are listed as `problem:` lines), 2 for a configuration that makes no sense.

```
net-tool netsim soak --preset bad_wifi --bots 16 --minutes 600 --churn-seconds 30
```

## What is simulated, and what is not

Every bot joins the server (staggered), then sends one input per tick stamped a few ticks ahead of its estimate of the server's tick, in the redundant packets of `InputSender`; the server validates, buffers and takes one input per bot
per tick (`InputBuffer`) and sends back acknowledgements; keepalives and timeouts run as they would. Optionally one bot at a time **leaves and rejoins** (`--churn-seconds`). Time is virtual (30 Hz by default), so thirty minutes of
eight bots take about a second and ten hours of sixteen bots with churn about five minutes (debug build); the same seed gives the same report.

It is **not a game soak**. There is no simulation, no snapshot stream, no prediction, no real transport and no sockets in the repository yet: the "game" is a number per tick and the server's state is what it applied. It soaks **the
protocol modules**. Bandwidth is computed from a **size model** (a session message 24 bytes, an input packet 4 + 12 bytes per frame, an acknowledgement 12 bytes), because the input and acknowledgement messages have no wire encoding yet.

## What a run checks

`SoakReport::problems()` is empty only if: every bot is in the session at the end and **the server agrees on the count**; no bot failed to get in; **no connection was lost to a timeout or a refusal** (a bot that leaves on purpose is not one);
**every input the server applied as received is exactly the input the bot sent for that tick** (no wrong, duplicate or reordered application; a deliberate-fault test proves the check notices); a well-behaved client earns no
`conflicting`, `too far ahead` or `rate-limited` frames; and the share of ticks with **no input at all** stays under `--max-missing` (default 20 %). It also reports (without failing): the ticks applied as received, **repeated**
(the last input held for a missing tick, up to five ticks) and missing, the stale and duplicate frame counts, and the bandwidth.

## What it found

1. **A bot's idea of the server's tick is a round trip behind, so `--lead-ticks` must cover the round trip, the jitter and one more tick.** A bot learns the server's tick from the welcome; without clock synchronisation (`ss2_net::timesync`)
   its estimate is behind by the one-way delay, and its input then needs another one-way delay to arrive. With the default lead of 6 ticks (200 ms at 30 Hz) a link of 60 ms each way with 20 ms of jitter lost 4.7 % of ticks and had
   29 % repeated; 300 ms each way (satellite) lost **all** of them, and `--lead-ticks 24` (25 for the satellite preset) fixes it. The real client must use the clock synchronisation and a lead derived from the measured round trip, not a
   constant: the soak is the test that will show whether it does.
2. **The session layer dropped players whose game traffic was flowing.** Liveness was refreshed only by session messages (keepalives every 2 s against a 10 s timeout, so five in a row must be lost): at **30 % loss each way, all eight bots were dropped within thirty minutes**
   although input packets were arriving all the time. Fixed by two small methods, `SessionServer::heard_from(peer, now)` and `SessionClient::heard_from_server(now)`, that the integration calls for every datagram of any kind; with them the same run
   keeps every bot (`--session-liveness-only` reproduces the old behaviour). Until the transport (T08-004) calls them, the problem is still there.
3. **Redundancy works:** with three frames per packet, 10 % loss each way cost essentially no ticks (below 1 % missing) once the lead was right, and a wrong input was **never** applied in any run above (about 20 million bot-ticks in all, mismatched 0).

## Results

Thirty minutes, eight bots, lead 6 (debug build, about 1.5 s each):

| link | applied as received | repeated | missing | result |
|---|---|---|---|---|
| perfect, lan, broadband | 100 % | 0 | 0 | passed |
| mobile (50 ms, 1 % loss) | 95.5 % | 4.5 % | 0.0005 % | passed |
| bad_wifi (30 ms, 40 ms jitter, 5 % loss, reordering) | 97.8 % | 2.2 % | 0 | passed |
| satellite (300 ms) | 0 | 0 | 100 % | **failed** (lead too short); with `--lead-ticks 25`: passed |
| 40 ms, 30 / 50 / 70 % loss, session liveness only | | | 23 to 46 % | **failed**: every bot dropped, or never got in |

Ten hours, sixteen bots, bad_wifi with one bot leaving and rejoining every 30 seconds: 1,199 leaves and 1,215 joins, the server and the bots agreed at the end, no false disconnects, 9.7 % of ticks without input (lead 6 is tight for that link), mismatched 0.
The bandwidth by the size model is about 4 to 10 kbit/s up and 3 kbit/s down per bot; it is **not a measurement**.

## A host that runs for days: the churn tests (T08-029b)

The bots above test the session layer in virtual time. The question of a server that stays up for days with people coming and going is another one: does
anything it keeps grow with the number of guests that came, or get slower? It was answered by **reading what is kept per client and per connection**, and by two tests
that count the server's own state after thousands of joins. No game data and no window; both run in `cargo test`.

**What is kept, and what bounds it** (`HostEndpoint::sizes()`, which now also counts the session's and the seat keeper's tables and the addresses of the transport):
seated clients and held seats (the seats of the game, at most 7), strangers told "unknown peer" (64, forgotten after 2 s), thrown-out clients (a minute), refused addresses (256, the
oldest forgotten with its transport entry), password failures (1024, evicted when the table is full), the log of events (2048), the snapshots kept per client (64), the transport's
address table (4096 at most, and every `forget` takes one out), the TCP tunnel's connections (16, closed after 30 s of silence), the loop's seats, inputs and deferred events, and the game's own lists
(`PlaySession::sizes`, measured by T03-108). Everything is bounded by a constant or by the seats; **nothing grew with the number of guests.**

- `crates/ss2-transport/tests/churn.rs`: a host and a model of UDP that keeps an address table as `UdpTransport` does, 50 ms steps of virtual time. Guests arrive by a seeded roll, from a pool of
  seven names so that names meet: they leave with a goodbye, vanish without one (the seat is held, then freed), go quiet and **come back with the same game** (same token), **start the game
  again under the same name** (another token and port), are refused (wrong password, another build, a full game, a name that is taken), or are thrown out by the host; strangers send
  nonsense and the things a client says, from addresses that are used once. Every ten seconds of virtual time each table is checked against its bound; at the end, after everybody's machine goes off
  and five minutes pass, everything but the bounded lists (the log, the refused addresses and the failures) must be empty. The test in `cargo test` is twenty virtual minutes (about 4 s in a debug build; it requires more than 50 joins and some returns to a held seat); the same test with `--ignored` is twelve hours
  (`SS2_CHURN_HOURS`, `SS2_CHURN_SEEDS`): in one run 2,978 joins, 148 returns to a held seat, 628 games started again, 831 refused guests, 320 thrown out and 86,000 strangers in 35 s of a release build on a busy PC; peaks were
  3 clients, 3 held seats, 2 strangers, 4 thrown out, 256 refused, 49 snapshots, 194 addresses and 379 password failures, whatever the length of the run (they rise to their bound and stay there). **It fails** when a table is not emptied (checked by taking out the line that frees the held client's table entry).
- `crates/ss2-app/src/coop_churn_tests.rs`: the host's loop and a **real game** (`PlaySession` in the test room) over a scripted link, 1,000 guests: they come in a rotating seat under a rotating name, load, play
  eight ticks of input, say things, and leave or come back and leave. The lengths of every list of the loop and of the game (about 130, `PlaySession::sizes`) after round 8 are compared with those
  after round 1000: none is longer, and only the host's own seat is left.

**Found by it, and fixed:** while the host was busy with something that is not play (a level that loads, the statistics, which a hosted game may show for minutes), `HostRuntime::idle` kept every
event of the clients for the next frame, **the things a player said included, without a number**: a client that sends its "say" message without end (the wire takes a new number each time)
made the host's memory grow by the second, and the frame that follows lets five through and drops the rest. Now at most five of a seat wait. (The same test failed before the fix with 1,000 of
1,000 waiting.)

**Not a leak but worth knowing:** the 256 refused addresses and the password failures that belong to them stay until newer ones push them out, however old (a few kilobytes); and a refused address
that is forgotten gets a new peer number when it comes back, which also clears its lockout (the transport numbers peers up for ever); both are bounded and were left as they are.

**Not covered:** bots as separate processes against `ss2-server` over a real socket (`live_server` in `ss2-app` is the tool for that against a running server: `docs/DEDICATED_SERVER.md`); the wall-clock speed of
a host after days (the tables that make a host slower are the ones counted here, and they are flat); the memory of the process itself (the evening tool of T03-108 measures that); a client's tables
(a player does not stay for days).

The nightly workflow runs both churn tests (four seeds of a virtual day each) and the bot soak for ten virtual hours with one bot leaving and rejoining every 30 s (T12-016, a few minutes in a release build).

## Not covered (follow-up T08-029b)

- **A game**: state hashes compared between a server simulation and bot copies (the desync detector the roadmap line names), prediction and reconciliation, snapshots. They need the simulation (T08-002, T08-003 integration, T08-007, T08-009).
- **A real transport and real sockets**, and bots as separate processes against a dedicated server (`ss2-server`, T08-020); the real encoded sizes.
- **Memory and leak detection**: the run does not measure the memory of the server or the bots (the bounded tables are tested in their own modules).
- **Nightly scheduling**: nothing runs it in CI (Actions jobs do not start at the moment; T12-016 is the soak farm that would).
- **Hostile bots** (floods, malformed packets): those are the fuzz targets and the unit tests of each module; the bots here are well behaved.
- **Time synchronisation** (`ss2_net::timesync`) in the bot, which would replace the fixed lead.
