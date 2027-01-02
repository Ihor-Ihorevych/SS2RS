# The dedicated server

A server hosts a co-op game that nobody plays on its machine, without a window. It is in every package: `ss2-server`
(`ss2-server.exe` on Windows). The Linux package is the whole game, so a server without a desktop needs the two libraries that one has:
`sudo apt install libasound2 libudev1` on Debian and Ubuntu (`libasound2t64` on the newer ones), or the small build below, which needs neither.

```
ss2-server --data /srv/ss2                              # the first level, UDP 25600
ss2-server --host 27000 --level 2_1_swamp --name "Our server" --data /srv/ss2
ss2-server --config server.toml                         # the same from a file
```

**In 0.1.0 use `ss2-app --dedicated` with the same options.** The `ss2-server` of that release opens an empty world that nobody can
join; since T08-131 it starts the server below.

## What it is: `ss2-app --dedicated`

The server is the game's own program, started without a window (T08-004), so that it plays by the same rules. `ss2-server` starts the
`ss2-app` that lies beside it with `--dedicated` and what it was told itself; keep the two in one folder. On Linux and macOS it becomes
that program, so a service manager's signals reach it; on Windows it waits for it and ends with its exit code.

Use a level name of your own install. The players join with `--connect ADDRESS` or MULTIPLAYER > SPECIFY SERVER, as at any host (`docs/COOP.md`).

- It opens no window, GPU or sound device. It needs the game's files (`--data`), as every player does.
- `--log-level LEVEL` (`off`, `error`, `warn`, `info` by default, `debug`, `trace`) says how much it logs; `RUST_LOG` wins when it is set.
- `--max-players N` says how many can play at once, 1 to 7 (4 unless the options file `coop.toml` of the account it runs under says
  otherwise). The game has eight seats, and that of the server's own machine stays empty. (0.1.0 counted it: a server for four let three in.)
- It answers the **LAN search** of the Join form (T08-019b): its name (`--name`), the level it is in, how many players are connected (the
  host seat is empty, so 0 with nobody there) and whether it has a password. Friends on the same network see it in the list without typing
  an address. The query and the answer are the 256-byte packets of `docs/PROTOCOL.md`, on UDP 25599; if another game on the machine
  already holds that port, the server says so in its log and goes on (friends type the address).
- Nobody plays on it: seat 0 is empty and nothing in the world sees a player there. The world stands while nobody is connected;
  the server then looks for a newcomer 15 times a second instead of 60, and its line about the link goes quiet until somebody comes (T08-133).
- What a host decides with a key, it decides by a clock: the statistics after a level stay 15 seconds, a team out of lives goes on
  from its chapter after 8, and after the last level the first one of the command line starts again.
- **The players can start the chapter again** (T08-162), for a level that is stuck: each writes `!restart` in the chat, or takes *Restart
  Chapter* in the pause menu (newer than 0.1.5), and with more than half of them within a minute it starts again. A level without a chapter begins from its start.
- **The players can throw somebody out** (T08-177): `!kick NAME` in the chat (the beginning of the name is enough), or *Players* in the
  pause menu. More than half of the others have to agree within a minute, and always two, so it takes three in the game. Who was voted out is
  kept out for 10 minutes, by the address, or by the name where all come from one address of the machine itself (a tunnel). A restart of the server forgets it.
- **The players can choose the level** only with `--vote-level` (T08-177; `vote_level = true` in the settings file): *Change Level* in the pause menu (T10-151, guests newer than 0.1.6) or `!map 2_1` in the chat, with more than
  half of all. Whoever is alone decides alone. In every vote a player who is still loading the level counts (T08-192), one whose line is dead does not. They begin the level as `map` on the console does.
- **A player who does nothing for 20 minutes gives his seat up** (T08-163): no key, no look around, no word in the chat. He reads why and can join
  again. A game hosted from the menu sends nobody away.
- A level that cannot be loaded (T08-183; a broken mod, for example) does not end the server: the game goes on in the campaign's level after it, or
  stays where it was when somebody sent it there, and the chat says so; the log has the reason. It ends only when the first level fails too.
- A port that is taken ends the program with the reason in the log (T08-162), so that a service manager sees it.
- The rules of the game (T08-132): `--set difficulty=hard --set friendly_fire=on --set max_lives=5` and the like, those of COOPERATIVE SETTINGS
  and COOPERATIVE ITEM SETTINGS in the menu; the settings file below lists them all with their normal values. What is not set is taken from the options files of the account it runs under. Players sprint unless `options.toml` there says `sprinting = "off"` (T10-202).
- It writes no saves, but it writes down its level and the chapter the players have got to, in `server-PORT.toml` beside its options files.
  Started with **`--level last`** it goes on there after a restart, a crash or an update (T08-140): the players begin at the chapter with the
  weapons it gives, not with what they had. With another `--level` a restart begins there again.
- On standard input: `status`, `kick NUMBER`, `ban NUMBER`, `map LEVEL`, `restart`, `say TEXT`, `report MARK`, `quit`. `restart` (T08-199, newer than 0.1.9, as the next two) starts the chapter again, or a level that has none from its start; `say` writes a line in the chat as the server's own word. `ban` (T08-183, newer than 0.1.6) is `kick`, and he is kept out for 10 minutes as after a vote. `map` takes everybody to another level, or starts the same one again,
  without the weapons they had (T08-138); alone it lists the levels. `quit` tells the players, and so do Ctrl+C and `SIGTERM` (what `systemctl stop` and
  `docker stop` send). With standard input closed (a service) it keeps running; a process that is killed outright tells nobody, and
  the players wait for the time-out.
- **For a program that runs servers** (T08-199): `report MARK` is answered in the log with one line that ends in `report MARK` and JSON:
  `{"level":"1_1_jungle","playing":true,"players":[{"seat":1,"name":"Ann","away":false}]}`. While a level loads `level` is empty and `playing` is false. The mark
  is 1 to 32 letters and digits of the program's choice, a new one each time, so that nothing a player writes can pass for the answer. `kick` and `ban` take the `seat`.
- `--password WORD` lets in only who knows it. **There is no encryption** (T08-027), so somebody who can read the traffic can read the
  password too; limit who reaches the port with a firewall where that matters. After ten wrong ones in a minute from one address nobody new
  from there is let in for the rest of that minute, and the log says how many were tried (T08-184).
- Tried by unit tests, among them a client joining over a local socket, and for real on Windows and on Linux (below). **No level was run on macOS yet.**

### Mods (T13-041)

A server plays mods like any host: the first of these that has an answer decides. **`--mod NAME[,NAME]...`** on the command line (`--mod none` is the plain
game); else the choice the account that runs the server saved with the MODS page of the game (`mods.toml`, beside its options files); else the install's
own `Content/CurrentMod.txt` (or `DefaultMod.txt`). A server that was never set up with `--mod` can therefore still play a mod, one that somebody chose on that
account or that the install's launcher selected, and every guest without the same mods is refused ("your mods do not match the server's"). So the server says
it at its start, in the log at the `info` level: `dedicated server: plays with the mods ... (chosen by ...)` or `plays the plain game, no mod (...)`. Give
`--mod none` or the mods you want to be sure; the settings file has no key for it. A mod that is gone from the disk is left out alone, and the log says which
(`warn`); the others start. A guest refused because its mods differ is logged without its name or address, for the first five, and then once more that the
rest are not logged. Guests need the same mods in the same order and the same files, which they get from you, the server does not send them.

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

The clients were the test below: they stand still and load no level. **Not measured:** people playing, a level change, days of running.

**A full server** (2026-12-27, T08-135): seven test players, the most it seats, who walk and shoot for 75 seconds in `1_1_jungle`, all on
one laptop. The server's frame took 2.4 to 2.7 ms on average and 7.8 ms at most, of the 16.7 it has: about a sixth of one core. It sent 70 to 95 KB a
second for all of them, 10 to 14 for each. Nobody waited longer than 54 ms for a snapshot.
The same in two heavy levels, 45 seconds each: 2.3 ms in `2_3_branchester` and 3.2 to 3.7 ms in `7_7_mental`, 95 to 300 KB a second for all, 50 ms at most.

**The level changes under a full server** (T08-138, 2026-12-27, twice with `map`): each player is back in the game 0.6 seconds after his own
machine has loaded the level; one whose line was dead for 15 seconds meanwhile is three seconds (his loading) after it came back, and one who
joined in the middle of the change got in at once.

- **Game files:** the `All_PC_*` and `Patch_*` archives are enough (1.8 GB); the `Movies_PC_*` ones (1.2 GB) are not needed. They are your own copy: keep the
  folder readable for the server's account only.
- **Firewall:** open UDP 25600. 25599 is only the search on a local network and can stay closed; friends type the address.
- **Versions:** a server and players work together as long as both speak the same network format, whatever the version says; else the
  players are refused and told which side is older. 0.1.0 and the state of 2026-12-27 do (both ways tried with `live_server`).
- **Is it up?** `SS2_LIVE=ADDRESS:PORT cargo test -p ss2-app --lib -- --ignored --nocapture live_server` lets two clients without a window join it for
  30 seconds (`SS2_LIVE_SECS`) and prints how that went; it leaves at once when somebody else is there.
  `SS2_LIVE_CLIENTS=7` brings a full team, `SS2_LIVE_PLAY=1` lets them walk and shoot.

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
ExecStart=/opt/ss2rs/ss2-app --dedicated --host 25600 --level last --name "Our server" --data /srv/ss2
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

## The settings file

```
ss2-server --print-config > server.toml        # an example that names every key
ss2-server --config server.toml
ss2-server --config server.toml --host 27000   # an option wins over the file
```

TOML; **every key is optional** and leaves the choice to the game when it is missing, and **an unknown key is an error** (a typo such as
`max_player = 4` must not silently leave the limit where it was). All problems with the values are reported at once, and the program
ends with status 2.

| Key | Option | Meaning |
|---|---|---|
| `data_dir` | `--data` | the folder with your own Serious Sam 2 install; not needed where the game was played or is installed by Steam |
| `name` | `--name` | the name players see, 1 to 64 characters (the list of games on the local network shows the first 24) |
| `port` | `--host` | the UDP port, 25600 |
| `max_players` | `--max-players` | 1 to 7, 4 |
| `password` | `--password` | 1 to 128 bytes; it is handed on as an option, so other accounts of the machine may see it in the list of processes |
| `level` | `--level` | the level to start in, `1_1_jungle`; `last` goes on where the game was |
| `vote_level` | `--vote-level` | `true`: the players may choose the level |
| `log_level` | `--log-level` | `off`, `error`, `warn`, `info`, `debug` or `trace` |
| `difficulty` | `--set difficulty=` | `tourist`, `easy`, `normal`, `hard` or `serious` |
| `[rules]` | `--set RULE=` each | the rules of the game: `true` or `false`, or a number. The game checks names and values at its start |

## Docker

```
docker build -t ss2-server .
docker run --rm -p 25600:25600/udp -v "$HOME/ss2:/data:ro" ss2-server
docker run --rm -p 25600:25600/udp -v "$HOME/ss2:/data:ro" -v "$PWD/server.toml:/config/server.toml:ro" ss2-server --config /config/server.toml
```

The image has the two programs and nothing else (a `debian:bookworm-slim` base, a non-root user); **no game data is ever copied into it**
(`.dockerignore` excludes it too). What the server remembers (`--level last`, its options) is in `/home/ss2`, gone with a `--rm` container: add
`-v ss2-home:/home/ss2` to keep it. In a settings file use `data_dir = "/data"`. **This `Dockerfile` has never been built:** Docker does not run on
the author's machine.

## How `ss2-server` was tested (T08-131)

Unit tests: the file (every key becomes its option, unknown keys and wrong types named, all problems at once, the password hidden, each line of
the example valid), the command line, and the real program without the game beside it. A fuzz target (`server_config`) reads any file. By hand
on Windows: started with a settings file against `1_1_jungle`, two clients of 0.1.0 joined over a local socket for 20 seconds, `status` and `quit` typed,
exit code 0; without game files, with a level that does not exist and with nine players it says so and ends with an error.
The release workflow starts the packed program on Windows, Linux and macOS.

## Not covered

- **Remote administration (an RCON) and authentication for it** are not built: that needs the owner's decision and a security review first (T08-020b).
- **Metrics.** The first `ss2-server` (T08-020) served some about its empty world; they went with it.
- **macOS:** started by the release workflow without game files, never played on.
