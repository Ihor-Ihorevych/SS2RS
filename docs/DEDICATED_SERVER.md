# The dedicated server

## A server for a co-op game: `ss2-app --dedicated`

The server that players can join is the game's own program, started without a window (T08-004):

```
ss2-app --dedicated --data /srv/ss2                              # the first level, UDP 25600
ss2-app --dedicated --host 27000 --level 2_1_swamp --name "Our server" --data /srv/ss2
```

Use a level name of your own install. The players join with `--connect ADDRESS` or MULTIPLAYER > SPECIFY SERVER, as at any host (`docs/COOP.md`).

- It opens no window, GPU or sound device. It needs the game's files (`--data`), as every player does.
- `--log-level LEVEL` (`off`, `error`, `warn`, `info` by default, `debug`, `trace`) says how much it logs; `RUST_LOG` wins when it is set.
- It answers the **LAN search** of the Join form (T08-019b): its name (`--name`), the level it is in, how many players are connected (the
  host seat is empty, so 0 with nobody there) and whether it has a password. Friends on the same network see it in the list without typing
  an address. The query and the answer are the 256-byte packets of `docs/PROTOCOL.md`, on UDP 25599; if another game on the machine
  already holds that port, the server says so in its log and goes on (friends type the address).
- Nobody plays on it: seat 0 is empty and nothing in the world sees a player there. The world stands while nobody is connected.
- What a host decides with a key, it decides by a clock: the statistics after a level stay 15 seconds, a team out of lives goes on
  from its chapter after 8, and after the last level the first one of the command line starts again.
- The rules (difficulty, lives, friendly fire, enemy multipliers) are those of the options files of the account it runs under.
- It writes no saves: a restart begins at `--level` again.
- On standard input: `status`, `kick NUMBER`, `quit`. `quit` tells the players, and so do Ctrl+C and `SIGTERM` (what `systemctl stop` and
  `docker stop` send). With standard input closed (a service) it keeps running; a process that is killed outright tells nobody, and
  the players wait for the time-out.
- `--password WORD` lets in only who knows it. **There is no encryption** (T08-027), so somebody who can read the traffic can read the
  password too; limit who reaches the port with a firewall where that matters.
- Tried by unit tests, among them a client joining over a local socket, and for real on Windows and on Linux (below). **Not run on macOS yet.**

### The small build for a Linux server (T08-020b)

```
cargo build --release -p ss2-app --no-default-features
```

`--no-default-features` leaves out the two features that link system libraries on Linux: `sound-device` (the sound device, ALSA) and
`gamepad` (pads, libudev). The result runs `--dedicated` on a plain Linux machine without `libasound2` and `libudev1`; CI builds it on
Linux without those libraries installed and fails if `ldd` lists either (the `headless` job). What is **still inside** the file: the
renderer and the window code (wgpu, winit) are compiled in, so the file is not small in bytes; they are never started by `--dedicated`, and
their system libraries (Vulkan, X11, Wayland) are loaded only when a window or a graphics device is opened, so they need not be installed.
This build has no sound and no pads, so use the default build to play.

### One real start (2026-12-23, Windows, a debug build)

`ss2-app --dedicated --host 47123 --level 1_1_jungle --portable --data <install>` with no window, for two minutes, `status` typed after
95 seconds, then `quit`: the level loaded (about 55 seconds in a debug build; a release build is much quicker), the server listened on UDP
47123, a search packet sent to port 25599 was answered with the server's name, `1_1_jungle`, 0 of 4 players, no password and protocol
0.28, `status` printed the level and the host line, and `quit` ended the process with status 0 in under 0.2 seconds. Memory: about 160
to 185 MB resident while loading and 163 MB (144 MB private) with the level standing. CPU of the debug build with nobody connected: about 4 to 5 % of
one core (the world stands, the loop sleeps to its 60 Hz clock); about 40 to 55 % of one core while loading. Not measured: a release
build, a connected player, a Linux machine.

### One real server on Linux (2026-12-26, T08-124)

Ubuntu 24.04 on a rented machine (6 virtual processors, 3 GB of memory), a release build, run as the service below:

| | |
|---|---|
| Start to "hosting" (`1_1_jungle`) | 8 seconds |
| Memory | 256 MB with the level standing, 285 MB at most while loading |
| Processor, nobody connected | about 1 % of one core |
| Two test clients over the internet, 14 ms away, 30 seconds | joined within 155 ms; 30 snapshots and 60 host ticks a second; the longest wait for a snapshot 156 ms |

The clients were the test below: they stand still and load no level. **Not measured:** the processor with players connected, people playing, a fight, a level change, days of running.

- **Game files:** the `All_PC_*` and `Patch_*` archives are enough (1.8 GB); the `Movies_PC_*` ones (1.2 GB) are not needed. They are your own copy: keep the
  folder readable for the server's account only.
- **Firewall:** open UDP 25600. 25599 is only the search on a local network and can stay closed; friends type the address.
- **The same build on both sides:** update the server together with the players' game, or they are refused.
- **Is it up?** `SS2_LIVE=ADDRESS:PORT cargo test -p ss2-app --lib -- --ignored --nocapture live_server` lets two clients without a window join it for
  30 seconds (`SS2_LIVE_SECS`) and prints how that went; it leaves at once when somebody else is there.

**A file that runs on any Linux, made on Windows.** The `musl` target gives one static file that needs no library of the machine and no C compiler:

```
rustup target add x86_64-unknown-linux-musl
set PKG_CONFIG_ALLOW_CROSS=1
set CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
set CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS=-C linker-flavor=ld.lld -C link-self-contained=yes
cargo rustc --release -p ss2-app --bin ss2-app --no-default-features --target x86_64-unknown-linux-musl -- -C link-arg=-LSTUB
```

`STUB` is a folder with an empty archive `libdl.a` (a file with the seven characters `!<arch>` and a line feed): a dependency asks for `-ldl`, which is part of `musl`'s own C library.

As a service, `/etc/systemd/system/ss2rs.service` (this one runs on that machine; the account is made with
`useradd --system --home-dir /var/lib/ss2rs --shell /usr/sbin/nologin ss2`):

```
[Unit]
Description=Serious Sam 2 co-op server (SS2RS)
After=network-online.target
Wants=network-online.target

[Service]
User=ss2
Group=ss2
StateDirectory=ss2rs
Environment=HOME=/var/lib/ss2rs
WorkingDirectory=/var/lib/ss2rs
ExecStart=/opt/ss2rs/ss2-app --dedicated --host 25600 --level 1_1_jungle --name "Our server" --data /srv/ss2
StandardInput=null
Restart=on-failure
RestartSec=10
# Leaves room for what else runs on the machine.
MemoryMax=1100M
CPUWeight=50
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
ReadOnlyPaths=/srv/ss2 /opt/ss2rs

[Install]
WantedBy=multi-user.target
```

The rest of this page is about `ss2-server`, an older program of its own that does not serve a game.

# The `ss2-server` program

`ss2-server` (T08-020) is the headless server: no window, GPU or audio. This page says what it does **today** and what it does not.

> **There is no network in it.** Nobody can join it; use `ss2-app --dedicated` (above). It runs the simulation
> loop over an **empty world**, reads its configuration, logs, answers console commands and serves metrics. That is what the task
> delivers; whether it takes over the server above is T08-020b.

## Running it

```
ss2-server --print-config > server.toml        # an annotated example with every key at its default
ss2-server --config server.toml                # run
ss2-server --config server.toml --bind 0.0.0.0:27961 --level Levels/Egypt/Sirius     # the command line wins over the file
```

## The configuration file

TOML; **every key is optional**, and **an unknown key is an error** (a typo such as `max_player = 4` must not silently leave the limit at 8).
All problems with the values are reported at once and the server exits with status 2.

| Key | Default | Meaning |
|---|---|---|
| `name` | `"SS2RS Server"` | 1 to 64 characters |
| `bind` | `"0.0.0.0:27960"` | an **IP address and port**, not a host name |
| `max_players` | `8` | 1 to 64 |
| `password` | none | the session password (1 to 128 bytes); never printed (`Debug` shows `<set>`) |
| `tick_hz` | `60` | 1 to 1000. 60 is the engine's rate (T01-089); the original has no fixed tick |
| `level`, `data_dir` | none | the level and the player's own install |
| `log_level` | `"info"` | `off`, `error`, `warn`, `info`, `debug` or `trace` (any case); the `RUST_LOG` variable wins when it is set |
| `log_dir` | none | write a rotating log file here (`ss2.log`, 5 MiB, 5 old files) as well as to the terminal |
| `metrics_bind` | none | serve metrics here (`127.0.0.1:9100`); **off unless set** |
| `console` | `true` | read commands from standard input |
| `motd` | `""` | a message for joining players, up to 200 characters |

## The console

Type on standard input: `status` (tick, players and uptime), `quit`, `help`, and the console's own commands. An unknown command prints an error
and does not stop the server. In a container without a terminal, standard input is closed and the server simply keeps running.
**Remote administration (an "RCON") is not implemented**: a network console needs authentication and a security review first.

## Metrics

With `metrics_bind` set, a tiny HTTP endpoint serves `GET /metrics` (the Prometheus text format) and `GET /healthz` (`ok`), nothing else
(`404`, `405` for other methods, `400` for garbage, `431` for a request over 8 KiB; a slow client is cut off after 0.5 s). Metrics:
`ss2_server_uptime_seconds`, `ss2_server_tick`, `ss2_server_tick_rate_hz`, `ss2_server_players`, `ss2_server_max_players`,
`ss2_server_tick_duration_microseconds`, `ss2_server_tick_duration_max_microseconds` and `ss2_server_ticks_dropped_total` (ticks the server
gave up when it fell behind, see `docs/SIMLOOP.md`). The endpoint is **plain HTTP without authentication**: keep it on `127.0.0.1` or put
something in front of it.

## Docker

```
docker build -t ss2-server .
docker run --rm -p 27960:27960/udp -p 127.0.0.1:9100:9100 \
  -v "$PWD/server.toml:/config/server.toml:ro" -v "$HOME/ss2:/data:ro" ss2-server --config /config/server.toml
```

**This `Dockerfile` has not been built yet** (see "Not covered"). The image has the server binary and nothing else (a `debian:bookworm-slim` base, a non-root user, volumes `/data` and `/logs`);
**no game data is ever copied into it** (`.dockerignore` excludes it too). In the configuration use `bind = "0.0.0.0:27960"`,
`metrics_bind = "0.0.0.0:9100"` (the port is published only on the host's loopback above), `log_dir = "/logs"`, `data_dir = "/data"`.

## How it was tested

Thirty unit tests: the configuration (defaults, a full file, unknown keys and wrong types named, all problems at once, addresses that must
be IPs, the command line overriding the file, the password hidden in `Debug`, the example file parsing back to the defaults), the metrics (the
text format, the endpoint on a real local socket for every path and method, garbage, an oversize request, a client that never finishes, the
port released on stop), the loop on a **fake clock** (1 second is exactly the tick rate in ticks at 20, 30 and 60 Hz; it sleeps instead of
spinning; `quit` stops it and later lines are not run; `status`; unknown commands; the console switched off; a one-minute stall counted as dropped ticks and
then normal pace; tick times and uptime published), and the command line (`--print-config`, `--config`, missing and broken files). The real
binary was also run once by hand on Windows with a config file, a metrics port, a log directory and a piped `status` and `quit`: it ticked at 29.7 Hz, served
metrics, wrote `ss2.log` and exited 0 on `quit`.

Twelve mutation checks each fail a test (unknown keys accepted, the password shown, the player and address checks removed, the command line
ignored, any method served, no request size limit, the console switch ignored, dropped ticks not counted, a loop that never sleeps, lines run
after `quit`, a wrong health path). **One survived at first** (the size limit: my test accepted any 4xx, and a served 404 is one) and the test
now requires the 431.

## Not covered

- **The network** (T08-020b), so nobody can join; the `bind` address is read and validated but nothing listens on it.
- **Remote administration (an RCON) and authentication for it** are not built: that needs the owner's decision and a security review first (T08-020b). The metrics endpoint has no authentication either.
- **Graceful stop on a signal** (SIGTERM from `docker stop`): the process is terminated; `quit` on the console stops it cleanly. A signal handler needs a dependency or `unsafe` and is a follow-up.
- **Log shipping.** (The level is the `log_level` key, T08-020b; a systemd unit to copy is above.)
- **Linux and macOS**: the code is portable (`std::net`, `std::thread`) but only Windows ran it.
- **The `Dockerfile` has never been built.** Docker Desktop's engine would not start on the author's machine (its API answered 500 for several minutes), so the image is **unverified**: the base image tags were checked to exist, nothing more. The first person with a working Docker should run `docker build -t ss2-server .` and `docker run --rm ss2-server --print-config`.
