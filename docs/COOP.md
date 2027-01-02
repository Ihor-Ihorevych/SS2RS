# Co-op player guide

How to play SS2RS together over a network. Written from the code of 2026-12-20, known gaps checked 2026-12-22; where a point could not be checked in
code it says so ("not verified"). Architecture is in [`NETCODE.md`](NETCODE.md), the wire format in [`PROTOCOL.md`](PROTOCOL.md).

## 1. What co-op is here

- **The host decides everything.** One player runs the real game (enemies, scripts, damage, pickups, level changes). The
  others are clients: they send their keys and mouse, and the host sends back the state of the world.
- **Your own movement feels immediate.** A client predicts its own player and is corrected when the host disagrees.
  Other players and enemies are drawn a little in the past, blended between snapshots.
- **Same build on every machine.** The handshake compares one number for everything on the wire (`docs/PROTOCOL.md`). A build
  that differs in it is refused (section 6).
- **Everyone needs the game.** The game data is each player's own copy; nothing of it travels over the network.
- Over the network the host runs at 60 ticks per second and sends 30 snapshots per second.

## 2. Start a game

**From the menu.** Main menu, MULTIPLAYER. The screens are the original's (T10-150): Enter or a click chooses, Esc goes back one screen.

- *CREATE NEW MATCH* opens SESSION SETTINGS: difficulty, most players (2 to 8), port (default 25600) and your name, then
  SELECT LEVEL; choosing a level opens the port first and then loads the level. If the port cannot be opened (another program has
  it, or the system does not allow it) you stay on SESSION SETTINGS with "Cannot host on port N: it is in use or not allowed.
  Choose another port." (T08-145). With `--host` the program still ends with its message. Under the settings the screen lists the addresses the others
  type, one `ADDRESS:PORT` per network interface of this PC (found without sending anything and without asking an outside
  service; an interface that has no route to a private network may be missing), and a note that play over the internet
  needs the router to forward the UDP port. When the game starts a banner repeats the address for the first 12 seconds and
  the log has the same line (`co-op: Friends on your network join with ...`), so you can copy it from there.
- COOPERATIVE SETTINGS and COOPERATIVE ITEM SETTINGS (T10-151), from SESSION SETTINGS, have the rules of the game: lives,
  friendly fire, respawn in place, rocket jumping, infinite ammo, more and tougher enemies per player; and whether weapons,
  ammunition, health and armor stay for the others after one took them, and whether there are Serious Bombs. They are the Game options page's own rules, so they
  are kept, and the host can change them there while the game runs.
- *FIND MATCH* opens GAME HOSTS (T08-019b): it asks the network every 2 seconds and lists the hosted games: host name, level,
  players and slots, and `OLDER VERSION`, `NEWER VERSION` or `DIFFERENT VERSION` for a build you cannot join. Choose one to join.
  A game that stops answering leaves the list after about 7 s. F2 specifies an address, Insert creates a match.
- *SPECIFY SERVER* asks for the address (`HOST` or `HOST:PORT`; Ctrl+V pastes); Enter joins. A bad address is explained and asked
  again. On Android *PASTE SERVER ADDRESS* takes it from the clipboard. The last address and name are
  remembered in `coop.toml` beside the settings file. A joining player does not pick a level: the host announces its level
  and the client loads it, and when the host changes level (exit, chapter change, restart) the clients follow with their
  seats (T08-049). If you join before the host has chosen, you see "Waiting for the host to choose the level...".
- A host's name (not a number) is looked up on a thread (T08-145): the screen says "Connecting to NAME..." and the window stays alive,
  also on a slow connection. A name that has an IPv4 address is joined by it (a host listens on IPv4 only). CANCEL on that screen
  (a tap; Escape, Back or B also work), at any time until the host's level is chosen, goes back to SPECIFY SERVER with the address you
  typed. A name nobody knows gives "Cannot find NAME. Check the address.".
- If the connection fails or ends, you return to MULTIPLAYER with the reason in words: "Cannot find NAME. Check the address." or
  the sentence of the table "When something goes wrong" (section 6). SPECIFY SERVER still has the address you used.

**From the command line.**

```
ss2-app --level 1_1_jungle --host              # listens on UDP 25600, you are player 0
ss2-app --level 1_1_jungle --host 27000        # another port
ss2-app --connect 192.168.1.20 --name Ann      # joins port 25600
ss2-app --connect 192.168.1.20:27000 --name Bo
```

`ss2-server --level 1_1_jungle` (the same as `ss2-app --dedicated --level 1_1_jungle`) hosts without playing and without a window
(docs/DEDICATED_SERVER.md); `--set friendly_fire=on` and the like choose the rules there and with `--host`. `--max-players N` sets how many can play in a hosted game, the host included unless it is such a server.

`--password WORD` sets the password of a hosted game, or gives it when joining. In the menu it is PASSWORD on SESSION SETTINGS;
who joins a game that has one is asked for it. It travels unencrypted (section 7): do not use one that matters elsewhere.

`--name` defaults to `Sam` and three digits (T08-139). `--host` and `--connect` cannot be combined. The host needs `--level`; whether a client may omit
`--level` on the command line is covered by T08-058 (a test task); not verified here, use the menu if it does not work.

## 3. Network setup

Co-op uses **plain UDP**, one port, default **25600** (and TCP through a tunnel, below). Only the host needs to be reachable; clients just send to it.

- **Same room (LAN).** Give the others the host's local address (for example `192.168.1.20`). Windows asks once whether
  `ss2-app` may use the network: allow it on private networks, or the clients see "Connecting..." forever.
- **Finding the game.** A hosting game answers searches on **UDP port 25599**; the players search by broadcast, so it
  works within one network. Over a VPN it may well list nothing (not tried): type the address. It only replies,
  only while hosting and after the level has loaded. **Firewall:** the host's PC must let `ss2-app` receive UDP 25599
  as well as the game port (the Windows question for `ss2-app` on private networks covers both), and the searching PC must
  let the replies in. An empty list with a reachable host usually means a firewall, a guest Wi-Fi that isolates devices or
  a broadcast that does not cross your network: type the address. Only one hosted game per PC can be listed (the first
  one holds the port).
- **Over the internet.** The host forwards **UDP** port 25600 (or the chosen one) on the router to its PC, allows the port in
  the firewall, and gives the others its public IP address. Some providers share one address between many customers
  (carrier-grade NAT); forwarding does not work there.
- **Nobody can host?** [serioussam2rs.duckdns.org/server](https://serioussam2rs.duckdns.org/server/) starts a server on the project's machine: 15 minutes of play are free, more hours are paid
  with Telegram Stars. It is never needed: hosting yourself is free, and so is [a dedicated server of your own](DEDICATED_SERVER.md).
- **Let the game forward the port (UPnP, T08-087).** Options, Network page, **Open port on router**: *off* by default, because
  it opens a port to the whole internet for as long as you host. Switched on, a game you host asks the router (UPnP IGD, the
  `WANIPConnection` 1 and 2 and `WANPPPConnection` 1 services) to forward the host's UDP port to your PC, on a thread of its
  own, so the game never waits for the router. The banner of the first seconds then adds a second line: the public address
  and port to give the others (`Over the internet: ADDRESS:PORT`; it is shown on screen only and never written to the log),
  or a plain sentence on why it did not work. The mapping has a lease of an hour that is renewed while you host (a router that
  takes permanent mappings only gets one) and is deleted when hosting ends, also on a normal exit; after a crash the lease
  ends it. Only a router at a private or link-local address is asked, and a port that **another computer** already has
  forwarded is never taken over ("already forwarded to another computer": choose another host port). If the router's own
  outside address is private or in `100.64.0.0/10`, your provider shares one address between customers and no forwarding
  can work: the banner says so; use `ngrok tcp PORT` (below). The setting is read when a game starts. Hosts only; a joining
  player never opens anything. Many routers have UPnP switched off, or answer it wrongly: then forward the port by hand.
  Not tried against a real router yet; the tests use a fake one.
- **Through a TCP tunnel (`ngrok`, T08-086).** No router change, works behind carrier-grade NAT. Start hosting, then run
  `ngrok tcp 25600` on the host's PC (an ngrok account is needed) and give the others the address it prints, whole:
  `tcp://0.tcp.eu.ngrok.io:12345`. They enter it under SPECIFY SERVER (on a phone: copy it, then PASTE SERVER ADDRESS) or after
  `--connect`. The host listens for the tunnel on TCP `127.0.0.1` only, on the same port number as UDP, so nothing new is open on your
  network; but **anyone who has the address can join** while the tunnel runs, so stop ngrok when you are done. TCP resends what a
  bad line loses and everything behind it waits: expect more stutter than over UDP, and use UDP when you can.
- **VPN tools** (Hamachi, ZeroTier, Tailscale and the like) work because they carry plain UDP: everyone joins the same
  virtual network, and the clients use the host's virtual address. Often the easiest way.
- **Not available yet:** NAT traversal (hole punching), a relay, invite codes, an internet server list. Over the internet
  the host's address must be given to the others by hand (the banner shows it when the router forwards the port).
- **Traffic:** every guest is sent his own snapshots, so what the host uploads is the figure of one guest times the number of
  guests. Measured in the campaign over a clean link (T08-119): a guest is sent 10 to 20 kB per second on average and up to 75 to
  130 kB per second (about 1 Mbit/s) in the thick of a fight; a wave of 140 enemies makes 135 kB per second on average and 420 kB
  per second (3.4 Mbit/s) at most for each guest. For the host of a game of four (three guests) the upload is 0.3 to 0.5 Mbit/s on
  average in the campaign with peaks of 2 to 3 Mbit/s, and about 3 Mbit/s on average and 10 Mbit/s at most in the biggest waves;
  a home line of 5 Mbit/s upload carries the campaign, 10 Mbit/s the waves. A guest far away (180 ms there and back) is
  sent up to twice as much, for he is always several snapshots behind (T08-141); the other guests are not.
  When a guest's line or the host's upload carries less than the fight takes, he gets fewer snapshots a second and not late ones
  (T08-142): on 40 kB per second about 17 a second instead of 30, a quarter of a second old. A snapshot is capped at about 6 kB per client apart from what every attacker needs; far enemies are sent less often.
  Read `net_graph 1` (section 5) for the real figures.
- **Player limit:** 4 players with the host unless the host sets another number on SESSION SETTINGS (2 to 8). Who comes after
  that is refused with "The host is full".

## 4. In the game

- **F2** (the right stick's click on a gamepad; held; on a touch screen a tap on the SCORE button, and another to take it away) shows the scoreboard: name, kills, deaths, ping, loss. Your own row says "(you)". A value that this machine
  does not know shows "-". The host sees ping and packet loss of every client; a client sees only its own. The host's loss
  figure is an estimate over the last few hundred snapshots (T08-069): the client confirms its newest snapshot together
  with a bitmap of the 64 before it, and a snapshot counts as lost only when its bit stays clear, so a client that
  confirms less often than the host sends loses nothing on the board (a link with no impairment shows 0.0 %); a client
  that does not answer at all shows "-" and not a loss. The client's own figure is the measured one of `net_graph`. The key can be rebound in the controls menu (it is the scoreboard action).
- **G** (down on a gamepad's cross, the MARK button of a touch screen; it can be rebound) marks the place you look at for the
  team (T09-012; the original has no such thing). Every screen shows it for 6 s with your name and the distance; a place out
  of sight sits at the edge of the screen with an arrow. A mark on an enemy is red and stays where the enemy stood. A player
  has one mark at a time, and three a second at most. The host finds the place from the view your input carries.
- The chat also tells who joined and who left the game (T10-041), in the original's words.
- **T** (right on a gamepad's cross, which types on the keyboard of the screen) opens the chat (T10-014b, it can be rebound): type, Enter says it to everybody, Esc drops it. A line shows for ten
  seconds. While you type the keyboard does not move you; the mouse still looks. At most 200 characters; the host passes on
  five lines at once and one a second after that from each player, and drops the rest.
- **`players`** in the console (host and client) lists the seats: slot, name, ping, kills, alive.
- **PLAYERS** in the host's pause menu shows the address others join at, and lists who else is in the game, with the ping; Enter or a click on a player asks,
  and YES throws him out, as the console's `kick` does.
- **`kick 2`** in the host's console throws the player in slot 2 out; he reads that the host did it. He can join again: there
  is no ban list. His game does not come back by itself: for a minute the host answers what still arrives from that
  connection with the goodbye again, in case the first one was lost.
- **Characters** (T09-009): *CHARACTER* on the multiplayer screen is who the others see you as (and you, in the third-person view). The
  list is the `.nfo` files of `Models/Player`; the choice is kept in `coop.toml`. A machine that does not have the character shows Sam.
  A stand-in: everybody still has Sam's voice.
- **Names** (T08-069): the host's own seat uses the host's name (`--name`, the menu field or the saved one; `Sam` and
  three digits, each machine its own, for who never chose one: a host lets nobody in under a name that is taken, T08-139), a client's seat the name in its join. The host sends the names of all seats as a roster event when seats change
  and every couple of seconds, so a late joiner and a client that loaded another level learn them too (24 characters at
  most). Your own row says "<name> (you)". The names of the other players float above their heads with a bar of their health (T10-014b), through walls too.
- **Screens over the game** (Netricsa, the pause menu, the console, the scoreboard): in a co-op game the world and the
  connection go on behind them (T08-069). Your own player stands still; the others are not stopped and nobody is dropped
  for being silent (before, a client that opened Netricsa for more than the host's 10 s idle timeout had to rejoin). A
  single-player game stops at Netricsa, the pause menu and the console.
- **A dead player's body** lies on the floor where he fell (a stand-in: the original has no death clip for the player model, so the body just falls over backwards in about half a second) until his respawn; a dual-wielding player shows both weapons; wading and diving of other players splash and sound as your own.
- **The rules of the original and what we do about them** are in [`COOP_RULES.md`](COOP_RULES.md): a dead player comes back where he fell (not after an abyss), enemies get half as tough again per extra player.
- **Friendly fire is off** unless the host switches it on in COOPERATIVE SETTINGS: players do not hurt each other.
- **Enemies** pick the nearest living player; their toughness scales with the number of players.
- **Dying.** Lives are per seat and a team rule applies: a seat should not stay dead for good while a teammate lives
  (T08-055). A player who is booted (joins, comes back, is put to the chapter with the team) is protected for 3 s from his next action, as in the original, and not while he rides. A dead player watches a living teammate from behind (T08-061): **secondary fire** (right mouse button) shows the next living teammate and **jump** the previous one (both can be rebound in the controls menu); the watched player's name and the two keys show low on the screen. The camera is pulled in where a wall is in the way, the view moves on by itself when the watched player dies, and it returns to your own body at the respawn (fire, after the first second). With nobody alive the usual death view stays. Each player respawns alone, while the team has lives left (T08-023b); a team with no lives left sees "Game over", and the host's Continue refills the lives and restarts the chapter for everyone.
- **Cutscenes (T08-075).** A script's camera sequence runs on the host; each client plays the same clip from its own data (letterbox, fade, no HUD, the listener at the camera) while its world keeps following the snapshots behind it, and it ends when the host's camera ends. Fire or secondary fire is a **vote to skip** (T08-171): the host breaks the camera for the script when more than half of the players want it, and every screen shows how many do; who loads or has not been heard of for three seconds does not count (T08-180). (In the original any one player skips for all.) A guest of 0.1.x votes with the same press; he does not see the count. A client that joins during a sequence is shown it within a second or two (T08-114); one that leaves ends nothing. Stand-ins: the clip starts on the client when the message arrives (a little after the host's), and a camera or clip the client's data lacks shows nothing.
- **Story movies (T08-171).** The movies before and after a level are played by each machine from its own data, and are watched together: the key that skips one is a vote, more than half of the players end it for everybody, and until then the world (and a server's statistics) stands. Who is through with it reads "Waiting for the other players..."; he waits at most 30 s for somebody whose window has no focus or whose game still loads. Who has no such movie, or comes in the middle, waits for those who watch (T08-172). Who comes when it is over does not see it. A guest of 0.1.x takes no part: he skips for himself, and waits in a level that has not begun. The movie after the campaign's last level is everybody's own.
- **Weapons and ammo belong to the host's copy of your seat.** What you pick up and which weapon you hold is decided by the
  host and shown to you; your weapon keys are requests.
- **Host changes level:** the clients load the new level and keep their seats. The end of a level puts its
  statistics on every screen: a client learns of it from the host's `LevelExit` message, not from a snapshot, since the host's world
  stands from that moment (T08-154). A client that has read them waits there for the host and follows it at once; a dedicated server
  goes on after 15 seconds.
- **A player freezes or drops.** The host forgets a silent client after 10 s but **holds the seat for 60 s**. The client reconnects
  by itself with its seat token and gets the same seat back; it tries for as long as the seat is held and shows the seconds that are left.
  After those 10 s the player lets go of what he carries or drives (an aircraft in the air he keeps), so that nobody waits for it (T08-114).
  Somebody whose game crashed and who starts it again under the same name gets the held seat too, also in a full game, once
  nothing has been heard of him for 4 s (T08-115; until then his name is still taken). If he comes back later than that, or had left, he joins as a new
  player, with the weapons he had and at least what a new player gets there (T09-933) and, in the same level, his kills, score and deaths and at least a full set of lives (stand-in: the
  original remembers nobody).
- **A guest on a poor link (T08-147).** No byte on the wire changed, so builds of 0.1.0, 0.1.1 and this one play together, and what is new
  works as far as the host or the guest is new:
  - *A press that came late is not lost.* An input that reaches the host after its tick (a jittering line, a phone on a cell) is
    kept for 30 ticks and done once on the host's next tick: what it pressed (use, reload, grenade, mark ...) and a shot or jump that was
    down in it and in neither input on either side. The shot is taken from the view the input named. A new guest also labels his inputs
    3 to 8 ticks ahead of the host (by the jitter of his line, up at once and down a tick a second), and the taps of a tick he folds
    into the next one are carried on. Cost: on a rough line his shots and presses reach the host up to 83 ms later than before (the
    host judges them up to 750 ms back, so this only matters on a very long link).
  - *A hitch of the guest's machine.* The host goes on with the held keys for 12 ticks (0.2 s, it was 30) and then stops the body and lets
    go of fire, jump and sprint (crouch, the view and the scope stay); the guest's machine runs up to 16 ticks of a long frame (it dropped
    all beyond 5), and the snapshots that waited in his socket during the hitch are not read as arrived just now (that made his idea of the host's tick run behind and his next inputs late), so after a hitch the body is where the guest predicted it. Measured with the real host and guest over the in-memory
    link: a hitch of 0.2 s left the bodies 0.7 m apart before and 0.1 m after, one of 2 s 0.1 m after (not measured before). A link that is
    gone for more than 0.2 s while the guest walks on leaves his body on the host standing where it was (it used to walk 0.5 s).
  - *A guest who says nothing* for a second is protected like a joiner (not hurt; enemies still aim at him) until his next word, at most
    20 s, then 40 s have to pass before he is shielded again. His body no longer dies in a fight he cannot see.
  - *Events.* A guest that has more than 256 events to read in a frame keeps the rest and reads them in order the next frame (it threw
    them away, though the transport had confirmed them: a sound, a death or even the end of the level could be lost). Beyond 4,096 waiting
    the sounds and sparks go first, the key events stay.
  - *The host's rules* (T08-176): infinite ammunition, lives off and how many times over the enemies come reach the guest with the
    snapshots, so his gun does not count down, no lives figure shows, and the totals of the end-of-level page are right.
- **Everybody out of lives, and somebody joins:** he has a full set, so the team plays on; "Game over" goes from every screen, and the
  others watch him until the next chapter restart or extra life (T08-114).
- **Joining a running game** works at any time while there is a free seat: the new player loads the host's level, says
  it is ready, and then gets the whole world in one go (about half a second on a good link; a big world is sent at a pace
  that leaves the other players' stream alone). He appears at the current chapter's start place, a step to the side of
  the others there, with the chapter's weapons and protection for 3 s from his first action; while his game is still loading his body is
  protected and he gets no snapshots (T08-013b, `docs/JOIN.md`). Secrets found so far, the scripted music, the mission, the camera that plays and what scripts
  have moved are told to him too. Where a door has shut behind the others, the level's own co-op portal takes him to them (T08-084).
- **What a level gave once, to the players who were there (T08-126).** Read in the scripts of the 42 campaign levels, what happens
  once, for the players of that moment, and so is not there for who comes later:
  - *Vehicles made for the number of players* (a script asks for the players of a chapter, counts them and starts the group for that
    number): `6_5` (helicopters at the start of the boss chapter: 1, 2, 3 or 4 of them), `7_1` (aircraft, and a turret for the third and
    fourth player) and `7_4` (the balls of the arena) **count again when a player comes in** while that chapter is played, so that he
    has a vehicle too (a stand-in: the original counts once, a player who comes in later is on foot there); a player who comes back
    into a seat that was held, or who dies and is born again, is not counted again. `1_4`, `3_4`, `5_1` and `5_2` count everybody
    in the level when a chapter starts the function that does it, and **count again for each player who comes in later** once it has run (T08-165).
    `7_7` makes a fighter for each player born during the boss chapter (T08-121).
  - *One vehicle for all* (T08-165): the rolling ball of `1_4` and the hovercraft of `1_4`, `1_7`, `5_1`, `5_2` and `7_7` are there once in the original,
    whoever plays. **Ours:** a copy for each further player stands beside it, also for who comes in later, as long as the level's own one is
    there; where there is no room beside it the next one waits until the first has driven off. The script takes a copy that is boarded for
    its own craft, and ends the ride of all of them together. A wreck is not replaced.
  - *Teleports and the like* work for the player who steps into the area or the one nearest (`1_1`, `1_6`, `1_7`, `2_4`, `4_1`, `5_3`, `5_6`) or for all
    (`2_4`: `TeleportPlayersToCurentChapter`); a timer that kills the players (`7_3`, `7_4`, `7_5`) kills who is there when it ends, a late
    player too. Nothing more.
  - *Messages of Netricsa* (41 levels): the lines said before he came are not in his log; his mission, its icon and beacons are told to him
    (below). *Doors that shut behind the team*: the level's portal (T08-084).
  - `7_7` asks `macIsSinglePlayer` once, at the start: a game that the host starts alone has the rule "when the boss reaches the
    detector, everybody dies and the chapter starts again" switched off for good, also when friends come in later (the other way round it
    stays); not changed, it only spares players.
  - *How soon his mission line, objectives and music come.* They are part of the block that the host repeats once a second for ever and
    sends again at once on a change, so nothing is missing for good. Measured over the in-memory link with the real host and guest
    (`1_1`, a guest 13 s in): a clean link, joined after 0.07 s and the mission and music in the first half second; a bad one (100 ms,
    20 ms jitter, 2 % lost), joined after 1.05 s, mission and music within half a second of that; no lasting difference in either.
    The first whole snapshot (300 kB) over a phone's link took 1.0 to 1.6 s in a throwaway transport test (8 seeds, not kept). Lines that Netricsa said before he
    came are not repeated.

## 5. Diagnostics

**`players`** (console) lists the seats with name, ping, kills and whether the player is alive.

**`net_graph 1`** in the console (back quote key, then `net_graph 1`; `0` switches it off). A client shows:

- `ping` and `loss`: round trip to the host and the share of lost packets, measured over a short window.
- `in` and `out` bytes per second.
- `snapshot full N B, delta N B (x full, y delta)`: size of the last whole and the last delta snapshot, and how many of each
  arrived. A healthy game shows mostly deltas.
- `prediction: corrections/s, snaps, max error, unacked`: how often your predicted movement had to be corrected, how many
  times it jumped (a snap), the biggest error in metres and how many of your inputs the host has not yet confirmed.
  Corrections now and then are normal; many per second on a quiet link is a bug (report the level).
- `jitter`: spread of the snapshot arrival times in ms.

The host shows its port, the number of clients, bytes in and out per second and the count of full and delta snapshots sent.

**`--bad-network <preset>`** puts a simulated bad link in front of the socket, on either side; each direction gets the
preset, so the round trip is twice the delay. Presets (delay, jitter, loss): `lan` (0.5 ms, 0.2 ms, none), `broadband`
(15 ms, 5 ms, 0.1 %), `lte` or `mobile` (50 ms, 20 ms, 1 %), `wifi` (30 ms, 40 ms, 5 %, some reordering), `satellite` (300 ms,
30 ms, 0.5 %), `bad` (100 ms, no jitter, 2 %; the acceptance profile of the roadmap).

**Test on one PC** with two instances:

```
ss2-app --level 1_1_jungle --host 25600 --bad-network bad
ss2-app --level 1_1_jungle --connect 127.0.0.1:25600 --name Ann --bad-network bad
```

**Log lines** (the log or the console you started the app from): `co-op: player joined`, `co-op: player left`,
`co-op: connected to the host`, `co-op: the host refused us` (with the reason), `co-op: connection lost`,
`co-op: level announced`, `co-op: the host announced a level`, `co-op: no room for the joining player`,
`co-op: a broken input was dropped`, `co-op: simulated bad network`.

**On the screen** a client shows a banner: "Connecting to ADDRESS...", "Waiting for the host to choose the level...",
"Waiting for the host's first snapshot...", "Reconnecting to the host...", "Waiting for the host...",
the sentence of the table in section 6 (refusal or loss). About 3 s after a refusal or a loss the client returns to the menu.
The window title states: not verified.

## 6. Troubleshooting by symptom

### When something goes wrong (T08-074)

Every case ends in words on the screen, and a client that joined from the menu lands on MULTIPLAYER again about 3 s later with the
address kept (Enter joins again). Nothing waits longer than the times below. Checked by real-UDP loopback tests
(`coop_net::udp_tests`) for the connection outcome and by unit tests for the sentence; nobody played them.

| Case | Before | Now |
|---|---|---|
| No host answering | "Connecting to ADDR..." for 10 s, then "The host refused: no answer from the host" | after 10 s: "No answer from ADDR. Is the host running and the port open?", then the Join form |
| Host full | "Refused: the server is full" | "The host is full. Try again when someone leaves" |
| Different protocol version | "Different version: the server is newer (protocol ..): update this game" | "Different version: the host is newer (protocol ..). Update this game" / "... the host is older (...). The host needs to update" |
| Host stops while you play (goodbye) | "Connection lost: the host stopped" | at once: "The host stopped the game" |
| Host vanishes without goodbye | 10 s silence, then up to 90 s of "Connection interrupted..." | "Reconnecting to the host..." after 1.5 s of silence, with the seconds that are left once the seat is being won back; given up after about 70 s, when the host no longer keeps the seat either (T08-114; it was 35 s): "Lost the host: no answer for a minute. Check your network, then join again" |
| Your own network drops for 5 s | the connection survives (the 10 s idle limit is not reached) | same, with "Reconnecting to the host..." on the strip after 1.5 s; no action needed |
| Your network drops for 14 s | the client reconnects with its token | same; the seat is held 60 s by the host |
| Name already taken | "Refused: someone is already using that name" | "That name is taken on this host. Pick another name and join again" |
| Address: empty / port 0 / port 99999 / `a:` | explained at once on the form | unchanged |
| Address `a:b:c` | accepted, then "Could not resolve" | at once: "That is not an address. Use HOST or HOST:PORT, like 192.168.1.20:25600" |
| Address without a port | port 25600 | same; a bare IPv6 address now gets its brackets (it used to read `:25600` as part of it) |
| Host name that does not exist | "Could not resolve that address..." | "Cannot find NAME. Check the address." (T08-145; the lookup runs on a thread, 20 s at most, and can be cancelled) |
| Too many wrong passwords (host's lockout) | asked for the password again as if it were a plain wrong one | "Too many wrong passwords. Try again in N seconds." (T08-145; the host's text is unchanged) |
| Port to host cannot be opened (menu) | a game that looked hosted but was a single player game | stays on SESSION SETTINGS: "Cannot host on port N: it is in use or not allowed. Choose another port." (T08-145) |
| Connection trouble while the pause menu is up | not shown | the strip ("Reconnecting to the host...", "Lost the host") is drawn over the pause menu too (T08-145) |

- **"Connecting..." forever.** The packets do not arrive: a firewall (allow `ss2-app`, UDP), a wrong address or port, the router
  not forwarding UDP, or the host not running yet. On one PC try `127.0.0.1`. A different build usually gives a refusal, but a
  very old build that does not know the handshake may only time out.
- **"The host refused: ..."** The reasons the code knows: version mismatch (the message says the host's version: update the
  older side), schema mismatch (same version, different message layout: use the same build), mod mismatch, bad password, server
  full, banned, invalid name (empty, too long, control characters), name taken (another player has it: use `--name`), auth
  failed, rate limited (too many wrong tries: wait). A password is only asked for when the host set one, and a mod mismatch
  means that the two games were not started with the same mods.
- **Clients wait about 10 s after the host quit.** The host says goodbye on every normal exit (menu QUIT, closing the window, the
  console `quit`, an error or a panic caught in the main loop); a killed process (Ctrl+C in the terminal, Task Manager, a crash that
  aborts) cannot, so the clients only notice by the 10 s timeout. Quit with the menu to be sure.
- **Rubber-banding.** Look at `loss` and `ping` and at `corrections/s` and `snaps`. Loss above a few percent or a ping above
  about 150 ms is felt. Try a wired link or a VPN with a better route. Test whether it is the link with `--bad-network`.
- **Enemy positions jump.** By design far enemies (more than about 80 m from every player) are updated every fourth snapshot,
  and ones out of reach are left out; they refresh when someone comes near. Near enemies should be smooth: if not, check jitter.
- **No sound or flash of other players' shots.** Muzzle flashes, tracers, grenades and the Serious Bomb of others come as events
  from the host; one lost on the way is not repeated. If it is always missing for one weapon, report the weapon.
- **Cannot pick up or switch a weapon.** The host's copy of your seat is the truth. A pickup is given by the host; a switch is a
  request that the host may refuse (no ammo, weapon not owned). Check that `ping` is not very high.
- **The client goes back to the menu after the host's level change.** It should follow (T08-049, T08-058). Report it with the host's log.

## 7. Known gaps

- No voice chat.
- No internet relay, NAT traversal, invite codes or internet server list; the game search covers the local network only.
- The list's version marks compare the same number as the join. The search has not been tried between two real machines.
- No encryption or authentication (T08-027 is not done): everything is plain UDP, a person who can see the traffic can read it and
  a forged packet is only checked for sanity. Do not host for strangers on a network you do not trust.
- The dedicated server is `ss2-app --dedicated` (T08-004); it answers the LAN search with its name, level, players and password flag (T08-019b), and `docs/DEDICATED_SERVER.md` has its small Linux build. `ss2-server` starts it (T08-131).
- A few co-op rules are stand-ins (the roadmap lines T08-052 and T08-055 are done; what
  they and `T08-068` left is listed there). The dead body of another player is a stand-in too.
- Prediction near enemies, foliage and props still corrects more often than it should on a slow link (T08-071, partly done:
  on the village at 117 ms the corrections fell from 565 to 89 in 27 s, the largest 0.24 m, no snap; the cause left is the
  host's walker being held by the hull of an enemy that hit it).
- The host judges every shot of a remote player (bullets, saw, beam, missiles at their start, a ride's gun, the auto-aim) with
  the moving things where he saw them, up to 750 ms back: about 400 ms of ping on a line that jitters (T08-010b, T08-196). Whoever is slower has to lead his target
  by the rest; he is not warned.
- A host that leaves, a level change and a level reset after a team wipe are covered by tests (T08-057, T08-058, T08-072) and one
  two-process smoke run (T08-078, no level change in it); they have had little play on real links. Hardening against hostile
  packets is done as far as tests go (T08-059), not reviewed from outside.
- The snapshot cap and relevancy distances are tuned by test, not by play on real internet links.

## 8. For developers

- `crates/ss2-app/src/coop_runtime.rs`: command-line flags, the host and client loops, the input encoding.
- `crates/ss2-app/src/coop_net.rs`: UDP host and client runtimes, the handshake, player limit. `coop_impair.rs`: `--bad-network`.
- `crates/ss2-app/src/coop_app.rs`: the app side (banner, `net_graph` lines). `coop_keys.rs`: weapon and grenade keys.
  `scoreboard.rs`, `name_tags.rs`, `app_coop_menu.rs`; the menu form is `crates/ss2-ui/src/coop_menu.rs`.
- `crates/ss2-game/src/coop.rs` (traits, `NetInput`, tick and snapshot rates), `coop_replication.rs` (snapshots, relevancy),
  `coop_events.rs` (one-shot events), `coop_debug.rs` (the desync detector), `play_seats.rs` (several players in one session).
- `crates/ss2-transport` (`endpoint.rs`: host and client endpoints, deltas, seat hold, rejoin; UDP and loopback transports,
  `Impaired`) and `crates/ss2-net` (session handshake, time sync, netsim presets).

Quick tests, one crate at a time and filtered, for example:

```
cargo test -p ss2-app coop_ -- --test-threads=2
cargo test -p ss2-transport
cargo test -p ss2-game coop
```

Data-gated tests on real levels need the game: set `SS2_DATA_DIR` to the game folder and run for example
`cargo test -p ss2-app coop_real_level -- --test-threads=1` (they skip without the variable, and take minutes).

**Two-process smoke run (T08-078, 2026-12-22, `1_1_jungle`, loopback):** host and client for 75 s, a join 30 s after the
start, two clients with one killed and started again. No errors or unreadable snapshots, 0 % loss, no dropped deltas, at
most one correction (0.29 m) per client, about 5 s from connecting to the first snapshot (almost all of it the level load).
Found: a client's music never faded in (fixed). Seen: a killed player's seat is held 60 s, so a restarted game with the same
name is seated anew once the host has dropped the old connection (10 s) and refused as "name taken" before that. Not run:
`--bad-network`, a level change (nothing starts one without input). The log now has `co-op client link`, `co-op host link`
(every 5 s) and `co-op: first snapshot of the level`.

**Desync detector:** `ss2_game::coop_debug::first_difference(&host, &replica)` compares a host session with a replica session
(players, puppets, items, props, doors, corpses, progress) and returns the first differing field with both values, or `None`.
The tests in `coop_desync_tests.rs`, `coop_coverage_tests.rs` and `coop_real_level_tests.rs` call it after scripted runs.

**Leaving a game (T08-073):** Esc, QUIT asks "Leave the game?" (a host: "Leave? This ends the game for everybody."), says goodbye and returns to the main menu; a client lands on the Join form with its last address. The F2 scoreboard lists players by seat, the host first, on every machine.
