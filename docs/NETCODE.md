# Netcode architecture guide

For people who write gameplay code and need to know how it meets the network, and for people who write netcode and need to
know what the rest of it assumes. It describes the **model** (agreed in the design spec), the **pieces that exist**, and the
**pieces that do not yet**, and it says which is which on every page. Where something is only proposed, it points to the RFC
that proposes it: until a maintainer approves that RFC, treat it as a plan, not a rule.

**Playing co-op?** See the player guide, [`COOP.md`](COOP.md).

## 1. The model

From `docs/superpowers/specs/2026-11-21-ss2rs-design.md`:

- **Server-authoritative.** One simulation is the truth: the server's (a dedicated server, or the host of a listen server).
  Clients send **inputs**, never state.
- **Fixed timestep.** The simulation advances in ticks; time inside the simulation *is* the tick counter.
- **Snapshot interpolation for remote entities.** A client draws everyone else a little in the past, blended between snapshots.
- **Prediction and reconciliation for the local player.** A client runs its own player's movement ahead of the server with the
  inputs it has sent, and corrects itself when the server's answer differs.
- **Server-side lag compensation** for hitscan and melee (the server rewinds targets to what the shooter saw).
- **Co-op first**, join-in-progress included. **Deterministic lockstep or rollback was rejected**: it would depend on identical
  floating-point behaviour across CPU architectures, and join-in-progress is hard with it.

## 2. Layers

```
ss2-game     gameplay: player, weapons, enemies, level logic            (stub: no gameplay code yet)
ss2-sim      entities, components, the tick loop, replication           (stub; RFC 0005 proposes hecs behind a facade)
ss2-net      protocol logic over unreliable datagrams: pure, no sockets, no clock    (implemented, section 3)
ss2-transport   sockets, encryption, connections: QUIC datagrams       (proposed in RFC 0006; does not exist)
```

`ss2-sim`, `ss2-physics` and `ss2-net` are **sim-safe**: no `HashMap`/`HashSet`, no wall-clock time, no thread-order dependence
(`docs/CODING_STANDARDS.md`; `clippy.toml` in each crate enforces the first two). That is why the transport, which needs sockets
and a clock, is proposed as a separate crate. The design spec lists "transport" under `ss2-net`; RFC 0006 explains the change.

## 3. What exists in `ss2-net`

Everything is generic over the payload type, takes time as a number of microseconds, and was tested against the **network
simulator** (`docs/TESTING.md` section 3.7) with the numbers quoted in its own page. None of it is called by any game or transport
code yet.

| Module | Page | What it guarantees |
|---|---|---|
| `netsim` | `TESTING.md` 3.7 | deterministic latency, jitter, loss, duplication, reordering and bandwidth cap for tests; presets, including the **100 ms and 2 % loss** acceptance profile |
| `timesync` | `TIMESYNC.md` | clock offset and round trip from ping and pong (shortest round trip wins), tick conversion, jitter buffer delay |
| `inputstream` | `INPUTSTREAM.md` | tick-stamped inputs repeated until acknowledged; server-side validation, rate limit, per-tick buffering |
| `snapshots` | `SNAPSHOTS.md` | interpolation, short extrapolation, teleport and despawn handling, adaptive delay for remote entities |
| `events` | `EVENTS.md` | server-to-client events delivered exactly once, in order, with late-join suppression |
| `protocol` | `PROTOCOL.md` | protocol version rules, schema hash, handshake compatibility check |
| `session` | `SESSION.md` | joining (version, schema, mods, name, password, room, auth), welcome or a readable refusal, keepalives and timeouts, kick, ban, leaving, a lockout against password guessing |
| `netstats` | `NETSTATS.md` | traffic per tick by kind, round trip, jitter and loss over sliding windows, for an overlay and profiling |

Two properties run through all of them. **Reliability is built on unreliable datagrams by repetition** (inputs, events), so a lost
packet is repaired by the next one with no resend round trip; and **state is never repaired by resending**: the next snapshot
replaces it.

## 4. A tick, step by step

Steps marked **(built)** are the modules above; **(planned)** steps have a task but no code.

**Client, every frame**

1. Sample the input; stamp it with a tick that is a few ticks ahead of the server's; send the latest few unacknowledged frames
   (`InputSender`, built) in a datagram.
2. Run the local player's movement with that input (prediction, planned: T08-009).
3. Keep the clock in step with the server (`ClockSync`, built: ping every 100 ms at first, then every second).
4. Draw remote entities at `server_now - delay` (`SnapshotBuffer`, `InterpolationDelay`, `RenderClock`, built).
5. Hand out the events that arrived, in order (`EventReceiver`, built); acknowledge them in the next packet.

**Server, every tick**

1. Receive the inputs (`InputBuffer::receive`, built: refuses old, far-ahead, conflicting and flooding input), take one per client for
   this tick (`take`, built: repeats the last for a few ticks, then neutral).
2. Run the simulation phases in a fixed order: input, AI, move, physics, damage, cleanup, replicate (planned: T08-003).
3. Build the snapshot for each client from the replicated components (planned: T08-007) and put the unacknowledged events and the
   acknowledgement of the client's inputs in the same packet (`EventLog::packet`, `ack_tick`, built).
4. Send it as a datagram. A late joiner gets the full state as one **bulk** message instead (planned: T08-013).

## 5. Rules for gameplay code

### Sim-safe rules (in force today, for the crates that are sim-safe)

- Iterate in an order that depends only on what happened, never on a hasher, an address or a thread: use `BTreeMap`, `BTreeSet` or a
  `Vec`. Do not read the clock; time is the tick counter. Randomness only from a seeded generator whose state is part of the
  replicated state.
- Code that **predicts** (the player's movement) must give the **same result on the client and on the server** for the same inputs and
  state, on x86_64 and aarch64: the same operations in the same order, no platform-specific math. The one exception is the sine
  and cosine of the view's angles, which the system's library rounds. **Measured (T07-026, 2026-12-27):** 20 players run, jump and
  are thrown through a yard for ten seconds each. Linux x86_64, Linux aarch64 and macOS aarch64 are off the Windows x86_64 run
  by the same amounts: 5 of the 20 players get to places that differ in some digit, the farthest by 0.06 mm after ten seconds without
  a word from the host. With two of three angles turned by a last digit on purpose, 2 of 7,600 half seconds were off by more than
  1 mm, the worst by 7 mm (a foot that just catches an edge, or just does not); from 2 cm on the client is put right. So
  players on different systems need no tolerance of their own. `crates/ss2-physics/tests/same_everywhere.rs` keeps it so.

### What to replicate (proposed in RFC 0005; not yet a rule)

Each component type is registered once with a name, a numeric id and a **replication mode**. The guidance, until the replication
framework (T08-007) fixes the vocabulary:

| Kind of thing | Mode | Why |
|---|---|---|
| State the other players must see and that changes continuously (position, orientation, health, animation state) | in the **snapshot**, quantized | the next snapshot replaces a lost one |
| A thing that happens once (an explosion, a pickup taken, a chat line, a sound) | a **reliable event** (`EventLog`) | it cannot be reconstructed from state, and must not play twice |
| Something every client can derive from replicated state (a particle effect, a footstep, a muzzle flash that follows the shot event) | **not replicated**; derive it on the client | bandwidth |
| The local player's own input | an **input frame** (`InputSender`), never state | the client does not tell the server where it is |

An event for something that also changes state (a pickup removes an item and plays a sound): replicate the state change in the
snapshot and the sound as an event, and let the late joiner get the state without the sound (the event log's late-join cursor does this).

### Co-op snapshots: relevancy and the byte budget (T08-051)

`ss2-game`'s `coop_replication` makes the host's snapshot per client. A client's first snapshot is whole; every later one is
**partial** (a flag byte after the viewer): a record that is not there means "unchanged", never "gone", and destroyed puppets
and items are named in an id list at the very end (kept for 60 snapshots). Per client the host remembers what it last sent of
each puppet, item and prop, and sorts them by distance to the nearest player and by what they do:

| Class | Who | Sent |
| --- | --- | --- |
| always | bosses, shooters, scripted, knocked out, dead, within 35 m of a player, new ones | whenever changed, even over the cap |
| near | within 80 m | whenever changed, until the cap is reached |
| far | the rest | when changed, every 4th snapshot (spread by id) |
| asleep | unchanged | not at all (see acknowledgements below) |

The payload cap defaults to 6000 bytes (`PlaySession::set_coop_budget`). Beyond the always class, entities are taken by
priority until it is full: first those that waited 8 snapshots or more (starvation guard, best effort), then near before
far, then by time since sent, distance moved and distance. The cap counts the records that are *present* in a snapshot (what a
delta carries), not the repeated ones of the stable layout below.

**Acknowledgements (T08-056).** `HostEndpoint::acked_snapshot_tick(slot)` is the newest snapshot tick a client confirmed and
`acked_snapshot_ticks(slot)` the last 64 confirmed ticks (a lost one is missing even when a later one arrived). The host loop
(`coop_runtime`) hands them to the game before each snapshot (`CoopHost::set_client_ack`, a defaulted trait method), and
the relevancy state keeps, per entity, the snapshot it was last sent in. An entity counts as had only when that snapshot is
confirmed. An unchanged entity that was sent and is not confirmed 6 snapshots later is sent again (priority); a confirmed one
is refreshed only every 120 snapshots (safety). A client whose confirmations stop for 45 snapshots (1.5 s at 30 Hz) gets a
whole snapshot (flag byte 0, the replica prunes what is absent). A link that cannot tell (no acks) keeps the blind pattern
(repeat a change every 3rd snapshot for 13, refresh every 32).

**After the world is made again (T08-081).** The host sends whole snapshots until the client confirms one: a lost first one would leave only partial ones, which the replica drops. The camera that plays (or that none does) is told again with the roster of names, and the replica shows it again on a world made after the message.

**Team wipe (T08-057, snapshot VERSION 4).** The header is `VERSION | epoch | viewer | partial | ...`. The host bumps the `epoch` byte each time it makes its world again from the level and the chapter's save (every player died) and sends the key event `ChapterRestored { chapter }`; every client's next snapshot is a whole one. A replica drops a snapshot of an older epoch (wrapping order), waits for a whole one of a newer epoch, then rebuilds its world from its own copy of the level (so what the level placed has the same ids) and applies it.

**Left-hand weapon (T08-065, snapshot VERSION 5).** The player record ends with one byte more, the weapon in the left hand of a seat with two (255: none), so other players' dual weapons show on their bodies; it changes rarely and costs a delta of about 9 bytes when it does. The water a body stands in is not sent: every machine reads it from the level's water boxes at the replicated feet.

**Pickups that stay (T09-052, snapshot VERSION 7).** In a session of more than one seat a weapon, ammunition, health/armour or (most) power-up pickup is not removed when a seat takes it (`docs/COOP_RULES.md`): the host gives it to that seat only and sets the seat's bit in the item's *taken* mask. An item record's flag byte gets bit 2 when a mask byte follows (only when it is not 0, so an untaken item and a delta of an unchanged world cost nothing more; one taken item adds 1 byte to a whole snapshot). Each replica hides an item whose bit for its own seat is set (`GameplayWorld::alive_items`), so seat A's client hides it while seat B's still shows it. The hide arrives with the next snapshot (a client takes nothing itself), together with the pickup event's sound. The classes the record marks "only the first player picks" (treasure, extra life, the story item, serious damage/jump/bomb) and the case of one seat are still removed for everybody. Nothing respawns in co-op (the original's respawn timer is deathmatch only).

**Stable layout (snapshot VERSION 4, was 3 before T08-057).** Each of the puppet, item and prop sections is `u16 n | bitmap (n bits, 1 = present) |
n fixed-size records`, with one slot per entity of the host's list in id order; an entity not sent now repeats the record last
sent to that client, so unchanged slots are byte-identical between snapshots and a skipped far puppet costs the XOR delta
nothing. The animation blobs are slotted the same way. Whole snapshots use the same layout with every bit set, so the step
from the whole to the first partial one is a small delta too. Raw partial snapshots are therefore as large as whole ones
(26 kB for 300 puppets, 69 kB for 800); only the delta against the confirmed snapshot goes on the wire. Mean delta of
consecutive snapshots of the synthetic horde (unit test `run_horde`): 300 puppets 839 B -> 229 B, 800 puppets 750 B -> 238 B
(packed layout of T08-051 -> stable slots).

**Screen cone and reach.** A far puppet, item or prop within 150 m of a player and within about 50 degrees of that player's
view yaw counts as near. In partial snapshots the corpses and the flying projectiles farther than 150 m from every player are
left out (the replica then does not show them; a whole snapshot has all). Stand-in: a corpse that is out of reach vanishes on
the replica and returns when a player comes near, instead of being refreshed rarely.

**Join in progress (T08-013b).** A joiner's stream is held until its game says it is built for the level (`Wire::Ready`,
`docs/PROTOCOL.md`), then starts with a whole snapshot; a whole snapshot of more than 32 fragments is paced (32 at once, then about 1000 a
second). No snapshot layout changed by that task. Details and gaps: `docs/JOIN.md`.

**Secrets and music for joiners (T08-076, snapshot VERSION 8).** The progress block of every snapshot (whole or partial) holds one more `u32`, the secrets found so far; a replica sets its counter to it (never above the level's own total), so the HUD and the statistics agree with the host for a joiner, after a level change and when a secret is found while the client plays (the next snapshot, at most a tick later). The key event `Music` (tag 33) carries the host's music state (current slot, each slot's track and volume); it is sent when the state changes and again with every roster (about every 2 s, because events before a client's first snapshot are dropped), and a replica's own fight watch is off: it follows the host (`WorldMusic::apply_sync`).

**A game that goes on (T08-113).** Nothing on the wire is new; what changed is what each side does with it. (1) A level is announced once and the reliable stream forgets an event after 10 s, but a silent client's seat is held for 60 s: when a client is back in its seat (`HostLinkEvent::Rejoined`) the host announces the level again, and gives it its whole time to load. An announcement a client has already followed changes nothing, and announcements are not cut by the client's limit of events per frame. (2) The host's ticks stand still while it loads, shows its statistics or its list of levels, or has a long frame; the labels of a client's inputs go on by its own clock. The host takes none more than 30 ticks ahead (`InputConfig::max_ahead_ticks`), so a client whose labels are further ahead than that starts them again from the host's tick (it was 600: the keys were dead for as long as the host had stood still, up to 10 s). (3) From a change of level until a client says it is ready, the inputs that come from it are of the old level and are dropped. (4) Told once and true whatever the world looks like, and so not dropped before a client's first snapshot: the end of a level and of the campaign; for a client that had a world and comes back also the chat and the turn of its own view. (5) What is told again every second (loops, the mission) is told again too when there is none any more. (6) What the host remembers of a seat to tell a death, a wound or a respawn goes with the player who leaves it.

**A guest's own ride (T08-167).** The ride a guest drives alone is predicted as his feet are: `predict` runs the host's own steps for it (`play_rides::steer`) with his input, and keeps the state after each tick. The snapshot that confirms a tick is compared with what was kept (place, height, heading, speed, what the host sends of a ride). When they agree nothing happens; when not, the ride is put to the host's state and the inputs since are run again. What is left of the jump fades on the screen, from 6 m on it is a teleport. The host's values are the wire's as before; for an aircraft its speed is now the flight's, which hosts of 0.1.x send as 0: the guest keeps his own speed then. The guest learns the height a script allows an aircraft from the corrections. Not predicted: a ride with a second player in it, collisions with what only the host moves, kicks, damage and the shots' hits.

**Bad moments (T08-114).** Nothing on the wire is new. (1) *A machine that stood still is no jitter.* The delay the others are drawn with counts only what the line does: a snapshot that is late because the host's world stood, or because this machine did, is told by the arrivals after it (from a line that held things up they come in a heap, from a host that stood they come evenly from then on; three even ones settle it), the answers to pings that lay in our own socket are not counted, and the jitter of the round trips is a median. (2) *Another host.* A client that has its seat back asks the host's clock (a ping) before it takes anything else from him: one that is more than 2 s behind what it should be, twice, is that of a program started since. Then the event numbers, the clock and the number of the level start of the one before are forgotten (`ClientEvent::AnotherHost`), whatever his tick is. Until the clock is known only a tick that went back tells it. (3) *A return that is no `Rejoined` of a held seat.* A client that could not hear the host while he heard it gives him up and says hello again: the host takes that as a return too and tells the level again. (4) *Goodbyes* (a client's, a host's) are sent three times: the one who says it is gone and cannot repeat it. (5) *A silent guest* lets go of what he holds after 10 s (`CoopHost::let_go`): a prop, a vehicle on the ground, its gun; an aircraft he keeps, he would fall. (6) *A held seat has a name.* A new program of the same player (another token, the same name) gets the seat that is held for him; the old body leaves first (`docs/RECONNECT.md`).

**A lean line (T08-166).** Nothing on the wire is new; what changed is how often each side says a thing. (1) A guest confirms the newest snapshot, and repeats his inputs, at most every 14 ms: he did so in every frame, so a screen of 240 frames a second sent four times the packets of one of 60, and a phone's radio paid for them. (2) The host confirms the inputs in every snapshot anyway; a confirmation of its own goes out only when no snapshot has for 100 ms. (3) A confirmation of events is sent three times after some have come, and then every 250 ms, instead of in every frame. (4) The copies of an event are apart in time as well (14 ms, then 56 ms): Wi-Fi and mobile lines are dead for some tens of milliseconds at a time, and all three copies used to fall into one such gap at a host with a fast screen. (5) A whole snapshot that was not confirmed yet is sent again after the round trip and a half and not after 80 ms: on a longer line every one was sent twice. Measured in `crates/ss2-transport/tests/thin_line.rs` (one guest, 30 snapshots a second, 40 ms each way): a guest of 240 frames a second sends 141 packets a second instead of 721 (9.4 KB instead of 43 KB), one of 60 sends 148 instead of 188, and the host sends 41 instead of 101. On a line that is dead for 60 ms twice a second (`LinkConfig::bursty_wifi`) 95 of 100 events are there within 66 ms at a host of 60 ticks a second, and 100 ms with the old copies; the worst took 133 ms and 300 ms.

**What moved (T08-168).** The plain delta compares byte by byte in place, so one enemy more or less moved all that came after him in the snapshot, and nearly all of it was sent again, over several datagrams, each of which had to arrive. The host now has a second coding (`ss2_transport::delta::encode_moved`): it finds the pieces of the confirmed snapshot the new one is made of, names them, and codes the difference to those. It is tried when the plain delta is over 300 bytes, used when smaller, and sent only to a guest that says he understands it (`Wire::Can`, [`PROTOCOL.md`](PROTOCOL.md)); guests and hosts of 0.1.x go on as before. In 40 s of a fight each on `1_3`, `2_1`, `4_2` and `7_3` with a round trip of 230 ms the mean snapshot shrank from 1065, 2724, 158 and 814 bytes to 403, 610, 104 and 421, and those that need more than one datagram from 721, 980, 31 and 277 of 1200 to 13, 15, 1 and 0. That is why no fragment is repaired or sent twice: nearly every snapshot is one datagram, and the next makes up for a lost one. It costs the host about 0.08 ms for a snapshot of 8 kB and 0.3 ms for one of 30 kB (optimised build); a search that finds nothing ends early.
**The host's list (T08-169).** Every partial snapshot has a slot for each puppet, item and prop the host has, with what he last said of it, and a guest threw all of that away but the new records. Now he compares. Who is named and missing here is made from the repeated record in the same snapshot: somebody whose first record was lost is there with the next snapshot, and not when the host has found out about the loss (6 snapshots and a round trip later). A puppet or item that is here and is not named for 6 snapshots in a row (0.2 s) goes. What cannot be made here is tried 5 times, then once a second, and said in the log. The wire is the same, so it works with hosts of 0.1.x.

**Who stands, stands (T08-170).** No new record of somebody means that he has not changed, not that a snapshot was lost: the snapshot came, and his slot in it repeats the old record. So his track gets a pose at that tick, where he last was, and nothing is guessed past it. The host may put off the news of who is more than 35 m from every player: such a one is only taken to stand when nothing came for 12 ticks. A repeated record whose hash is not that of the last one heard is taken as new: the snapshot that first had it was lost.

**Sounds (T06-015b).** No sound is replicated as audio: the host sends what happened and every machine plays it from its own data. The sounds of the level's sound entities are commanded by scripts, which a client does not run, so the commands the host's app takes are forwarded (event tag 34), and the loops that play are told again with every roster (tag 35) for a client that came in later. Doors, movement and alive loops of enemies and their footsteps follow replicated state; weapon shots, voices, bursts, breaks and pickups are events (T08-037, T08-063); a prop's hard landing is tag 36. What stands in the level and sounds by itself (trees in the wind, lamps, machines, lava), what is heard as it breaks, a door's animation and a shot's flight need nothing of their own: every machine takes them from its own data and from what it is told anyway (what broke, which door moves, which shot flies) (T06-069). `ss2_audio_api::replication` (`docs/AUDIO_REPLICATION.md`) is not used by the game.

**Script clips (T08-077).** Clips scripts (and rides and tools) start on static models and characters are event tag 37: an entry per entity with all its clips (name, mode, the host's start tick, age, offset, length, speed; none means stopped), sent when an entity's set changes and retold with the roster (at most 6 events a turn, the rest the next turn; a character whose clips are all over is not retold) for a client that came in later. The level's authored auto-start loops are not sent: a replica starts them itself. A replica's macro clock runs with its input ticks, so the clips play on and fire their own animation sounds; being told the same clip again starts nothing over. A level change or chapter restore makes the replica's world anew.

**Fire (T08-077).** Bits 2 to 4 of a puppet record's flags byte say whether it burns (0: no) and with how many flames (value less one); the record's size and the snapshot VERSION are unchanged. A replica draws the flames and plays the burning loop from it.

**Join measurement** (`coop_desync_tests`, 800 synthetic puppets, `Impaired` 50 ms each way, 5 % loss, 3 seeds): the client
had the whole world 23-29 ticks (0.4-0.5 s) after connecting; the host sent 212-282 kB in that time (the whole 69 kB snapshot
plus up to 3 repeats of its fragments). No transport change was needed.

### Prediction among moving bodies (T08-071)

The host steps a seat against its puppets as they are when the input arrives, `lead` ticks after the
client's tick, while the replica draws the puppets about 100 ms behind its newest snapshot. So the
predicted step (and each step of a replay) puts the puppets within 8 m of the walker where the host will
have them (`place_bodies_for_prediction`: the newest snapshot's pose carried on at the speed of the last
6 snapshots, at most 9 ticks; `lead` is the newest snapshot's tick minus the input tick it acknowledges),
and puts them back after the step. The `Grip` (the bodies the walker is let through) is state of the step
and is kept in each predicted tick and restored on a rewind. In the test room (`coop_near_enemies_tests`,
117 ms round trip) heavy characters pacing at 2 m/s into the seat went from 48 to 16 corrections a minute
(velocity-only rewinds down to 12; the Grip alone was most of that, the pose carry most of the rest; max error 0.09 m); standing and shoved characters stay at 0. What is left
are 5 to 9 cm position errors at the turns of a body that paces to and fro (the snapshot poses come in 1.6 cm
steps).

Tried and dropped (T08-071 part 4), all measured in the same harness (baseline: pacing heavy 8 corrections in 30 s, hits 16 for 15 hits, standing and shoved 0): (a) a softer contact rule in `solid_bodies::limit` (allowed approach speed capped at 20 per second times the gap instead of gap/dt) made it worse (pacing 12, shoved 4, standing 1); (b) finer snapshot positions (1/512 m instead of 1/64) did not help (pacing 11), so the quantisation is not the cause; a shorter or longer velocity window for the pose carry (2 or 4 ticks instead of 6) is noise (7 to 11). The residual mismatches are a body that changes speed inside the 7-tick carry (a 2 cm error from the pose carried past the newest snapshot, plus the delay of the speed window): the walker is held by it on the host and by a body a few cm elsewhere on the client, 3 m/s of velocity on 5 cm of position. Sending the host's contact state would not remove that: the carried poses of each predicted tick would still differ from the host's. The remaining way is to re-evaluate each acknowledged step with the exact puppet poses (which are all there when the snapshot arrives) before judging it; it has to replay a step with the session's side effects undone, so it was not started.

Part 5 (kept): when a stored acknowledged step is off, the client first runs the acknowledged steps again from the state it judged last time (`Prediction::base`), with the puppet poses that have arrived by then (for those ticks the newest snapshot is already past them, so the poses are interpolated, not carried), and judges that result against the host. If it matches, the replay of the unacknowledged inputs starts from it and nothing is counted as a correction (`PredictionStats::resims`; the player moves by the centimetres the smoothing absorbs); otherwise the host's state is used as before. Harness (same seed, A/B): pacing heavy 16 -> 8 corrections a minute (8 resims; velocity-only rewinds 12 -> 10), max error 5.5 -> 8.9 cm, no snap; hits (a shove the client cannot predict) 32 -> 32 a minute, standing and shoved 0 -> 0. The target of under 5 a minute is not met for pacing bodies: what is left are turns of a body whose pose differs from the host's by more than the exact interpolation can know (the host steps its live puppet, the replica one 1.6 cm-quantised snapshot). Not tried: applying a small correction only through the visual smoothing.

The big one was a dead client: the host takes no walking from a dead player (`step_death` keeps only the fire
key), but only the host ran that, so the replica's predicted step kept walking (about 1.5 m/s into a wall) and
rewound at every snapshot for as long as the player lay dead. The replica now drops the input of a player the
host says is dead. On `1_2_approachingvillage` (a scripted client walking into the two enemies at the path
start, 117 ms round trip, 27 s; run `walking_into_the_enemies_of_the_village_at_117_ms --ignored`) the
corrections went from 565 (max error 0.24 m) to 89, no snap. What is left happens while enemies hit the
player: the host's hit impulses and the enemies' fast charge are not in the client's step, so each hit costs a
run of 2 to 20 cm corrections (not predicted yet).

**Hits.** A hit's knockback is added to the seat's velocity on the host before its step; the replica needs no
copy of it, because a rewind starts from the host's velocity of the acknowledged tick (test room, a hit every
2 s at 117 ms: one correction per hit). What does follow a hit on the village is the host's hull rule holding
the walker against the enemy that hit him (its speed falls from 7 to 0 within 5 ticks) while the replayed step,
with the puppet a centimetre elsewhere, is not held: 2 to 5 cm mismatches every 2 ticks. Open; a wider
tolerance beside a puppet was tried and made it worse.

**Solid things that are not characters (T08-071 part 6).** The replica's predicted step collides with its
own static and moving colliders, and a snapshot changed only the state they are made from: a broken static
model stayed solid, a door stayed where the level put it, a moved, broken or carried prop kept its old
collision. A snapshot now settles the scenery, places the movers, moves a prop's hulls with its model, lets
a carried prop through (the prop record's "taken" byte) and rebuilds the moving colliders. Test room,
117 ms, corrections a minute before -> after (biggest): door opening and closing on the walker 84 (42 cm) ->
10 (5 cm); pushed 100 kg prop 92 (19 cm) -> 0; carried prop 30 (12 cm) -> 0; prop the host breaks 36
(12 cm) -> 0; wall the host breaks 117 (57 cm, over the 7 s after the start) -> 0; a fixed solid prop 0 -> 0.
What is left at a door is its position being a
`lead` behind. Not replicated: the substitute model of a broken prop (its old hulls stay).

**What a correction looks like (T08-071 part 7).** The harness now also measures, per client frame, the drawn
eye's step minus the walker's own predicted step (the landing dip left out): what the corrections alone move on
screen. It found three faults outside the simulation. (1) The offset was added twice: the prediction put it
into the camera and `rendered_camera` added it again, so each correction jumped the view by its whole size the
wrong way and shots left from the offset eye. The camera is now the true eye; only `rendered_camera` adds the
offset. (2) A replay ran the presentation again: the walk bob and landing dip moved on by the replayed ticks,
footsteps and cries played twice, and the view went back to the last sent tick's angles (mouse movement of the
frames since was lost, in the aim too). `Feel` puts all of that back after a reconcile. (3) The decay took 38 %
of the offset in the first frame; it is now `SMOOTH_TAU` 70 ms and no faster than `SLIDE_SPEED` 1.5 m/s (3 per
second of the offset when that is more). The offset is measured at the eye, not the feet. Test room, 117 ms,
correction motion rms / biggest frame, before -> after: a hit every 2 s 37 mm / 328 mm -> 7 mm / 25 mm; shoved
light bodies 20 / 408 -> 3.7 / 39; standing heavy 3.1 / 58 -> 1.2 / 12; pacing heavy 1.9 / 58 -> 0.5 / 12; the
weapon bob's biggest step 25 -> 8 mm. The correction count is the same. Not checked in a real game.

**Part 8 (T08-071, hit shove and enemy contact; one attempt).** Two findings and one kept change.
(1) The harness had stopped testing contact: the seat's lane in the test room now starts at x = -1.0 and runs at
7.5 m/s, but the ring of characters was built around x = 0, so the seat ran past the pacing ones (0 corrections, 0
resims: the "8 a minute" of part 5 could not be reproduced and the scenario proved nothing). The ring now stands in
the lane (`START_X`) and the pacing and standing tests assert that the bodies were met. Baseline of the repaired
harness, 117 ms, 30 s, corrections a minute (biggest error): standing heavy 2 (2 cm), pacing heavy 4 (2 cm; 8
resims), light shoved 6 (11 cm; 3 corrections), a hit every 2 s 34 (8 cm; 15 hits, 17 corrections).
(2) Light shoved bodies: the replica's predicted step shoved a body that it had just placed at the host's
snapshot pose, which is already shoved (the host's walker limits against the shifted body, `walk_among`). So the
body went away a second time every tick of a contact and the client's walker advanced a shove's length further
than the host's: a velocity of 1.5 m/s against a body that holds the host's walker still, and an overshoot of up to
12 cm at the first touch. A replica now shoves only bodies whose pose is a guess (carried past the newest
snapshot, where the shove of that very tick is not in any snapshot yet): `GameplayWorld::replica_shovable`,
set by `place_bodies_for_prediction`. Light shoved: 6 -> 2 corrections a minute, 11 -> 2.5 cm; standing, pacing and
hits unchanged. (Not shoving at all was tried first: 14 a minute, worse, because a carried pose has not had its
own tick's shove.)
What is left: the hit shove. A hit's knockback is added by the host and nothing the client has before the
snapshot says so; each hit costs one correction (15 hits, 17 corrections), which is the floor without predicting
the enemy's blow, so the scenario keeps its bound of 2 a hit and the target of under 5 a minute holds for
fights where the player is hit less than about every 12 s (it is 34 a minute at a hit every 2 s). Not played, not
measured on the village (data-gated).

### Writing predicted code (planned: T08-009)

Predicted code is a **pure function of (state, input)**. It may read only replicated state, so that the server, which has exactly that
state, computes the same answer. It must not call anything that reads the clock, a hash order, an unseeded generator or state the
server does not have (the client's UI, its camera). When prediction and the server disagree, the client replays its unacknowledged
inputs from the server's state; code that cannot be replayed (it has side effects outside the replicated state) must be kept out of
the predicted path, and side effects such as sounds triggered by predicted movement are decided by the event rules above.

## 6. Testing netcode

- **Unit and scenario tests** drive the pieces with a virtual clock and `ss2_net::netsim` (`NetSim`, `Duplex`, `LinkConfig` presets).
  Each module's page lists what it was run against. The acceptance profile of the roadmap is `LinkConfig::acceptance_100ms_2pct()`.
- **Determinism tests** for the sim-safe crates: run the same script twice, compare; the entity store gets an iteration-order test
  (RFC 0005).
- **Fuzzing** (`docs/FUZZING.md`) covers parsers that take untrusted bytes; the packet decoders will join it when the wire format exists.
- **A real network**: `net-tool proxy` (T08-017b, `docs/NET_TOOL.md`) puts a `LinkConfig` on the real UDP traffic of unmodified
  builds, and `--bad-network` does it inside one process. Most numbers in these pages still come from a simulation.

### Hit fairness (T08-064)

A client sees the puppets about 100 ms in the past (interpolation delay) plus the trip of its input to the host. It stamps every
input with `NetInput::view_tick`: the host tick of the render time its link derives (`CoopLink::render_time_us`: newest snapshot
tick, plus the time since it arrived, minus the interpolation delay; the same time `set_render_time_us` draws at), not the newest
snapshot tick. The host's ticks go on over a level change, while each level is a new `PlaySession`: the runtime tells the session the
tick of every step (`CoopHost::set_host_tick`, T12-027), so that `view_tick` and the history are of one clock on every level. The host
steps each remote seat in `ss2-app/src/seat_weapons.rs` and wraps **every** shot in
`PlaySession::with_rewound_world(input.view_tick, ..)`; `LagHistory::at` serves the colliders of that tick (46 ticks kept, at most
45 = 750 ms back, T08-196; `0`, `now` and the future mean the live world; older than the limit is taken as the limit). Only the target
colliders are rewound; static geometry and the damage itself are live (nothing is hit through a wall that exists now, and a
puppet that is already dead cannot be hit).
The doors and the lifts are not rewound (T08-197): a client shows them at the tick the host plays its input in, later than the bodies, and draws
a body that stands on one on it there. So the host leaves them where they are and moves who stood on one by what it has gone since (`Past::seen`).

**What is drawn and what is judged (T08-123).** The render time of a client (`NetClientLink::render_time_us`) runs evenly now
(`RenderSlew`: it follows the time found afresh each frame by at most a quarter of the time that passed, and is taken at once when it is
200 ms off), and `view_tick` is made from that same time, so the drawn place and the judged one are still of one tick; on an even link
the two clocks are the same number, frame for frame. A puppet whose guess was wrong, or whose last record was lost, slides to its
right place (`Ease`, time constant 0.1 s) instead of stepping; for that quarter of a second what the guest sees is the right place
plus the part that is left of the slide (2 m at first for a rhino that stopped, 0.9 m after 0.1 s, under 0.2 m after 0.25 s), and a shot at it
is judged at the right place: it can pass that far beside it. It happens to an enemy a few times in a hundred seconds of play on a
phone's link, and not on an even one.

**Projectiles a shot can shoot down (T09-786).** `LagHistory` also keeps, for the same ticks, where each solid projectile in flight was. Inside `with_rewound_world` a hitscan shot, beam or saw of a remote seat (`fire_weapon_shot_from`) meets those projectiles at the positions of its `view_tick` (`LagHistory::missiles_as_seen`), and one that was made after that tick is not there for it; the damage it deals goes to the live projectile. Not rewound: the blasts of a remote player's rockets (they are judged where the blast is, as the other blasts) and the ray bullets of a ride. Nothing is sent: the host already has the history.

| Weapon kind of a remote seat | Where the hit is resolved | Rewound |
|---|---|---|
| Hitscan (Colt, shotguns incl. every pellet, minigun, sniper) | `fire_weapon_shot_from` rays against `shot_colliders()` | yes |
| Circular saw (melee cut) | same call, `SawCut` volume against `shot_colliders()` | yes |
| Beam gun (one damage tick per shot) | same call, beam against `shot_colliders()` | yes |
| Projectile weapons (rocket, grenade launcher, plasma, zap, cannon, flamer) | launched by the same call at the seat's live eye; the missile carries the lag of the shot (`ProjectileWorld::set_launch_lag`, set by `with_rewound_world`) and for its first second its touch test meets the targets as of `now - lag` (`step_lagged`, `LagView`: live statics, the targets rewound, the doors and lifts where they are now, which is where the shooter's machine puts them (T08-195)); the explosion and all damage are live | the touch, for 1 s of flight |
| Hand grenade | `throw_hand_grenade` inside `with_rewound_world`: same lag as a launcher's missile | the touch, for 1 s of flight |
| Serious Bomb | blast on the host at the fuse's end, hits what lives now | live (no aim) |
| Pickups, use key | live | live |

Why projectiles are judged lagged for their first second (T08-066): the missile starts at the seat's live eye, half a round trip
late, and the target it was aimed at is drawn 150 ms in the past; a missile flying in the live world meets the target about 1 m
(5 m/s) away from where the shooter's screen showed it. Measured with 12 ticks of lag, a puppet at 5 m/s and rockets aimed at
what the client shows: 0 % direct hits in the live world, 100 % with the lag (97 rockets), 0 % when aimed 1 m behind. Rocket age `a`
meets the targets of tick `view_tick + a`, which is exactly the picture the shooter's client shows at age `a`. Chosen over
catching the missile up by whole ticks at launch (needs the missile's flight simulated several times in one tick and its
events replayed) and over judging only the first N frames (the offset does not shrink, so a late frame would miss again): the
lag is one byte on the host's missile, not replicated, not saved, so snapshots do not grow. The limits stay: the lag is the
`view_tick` distance clamped to `MAX_REWIND_TICKS` (a hostile value gains at most 750 ms), static geometry and the damage are
live, a collider of a target that no longer exists is not met, single player has no lag (`0`). After 1 s the missile is a live
one, so a grenade that bounces for seconds is not rewound. The Serious Bomb has no aim and stays live. Cost, debug build:
a rocket's whole flight (about 40 ticks, 1 puppet, history copy included) 0.45 ms with the lag against 0.18 ms without, an upper
bound that includes the test's own copying.

### The client's own missile (T08-067)

Until the host's snapshot brought it (a round trip plus the snapshot gap later) a client did not see its own rocket leave.
Now the shot is predicted like the sound and the flash:

* **Identity.** `NetInput::fire_seq` (one more byte) is the sequence of the next missile shot of the
  client (`PlaySession::next_fire_seq`: 1 to 255, never 0, wraps; the counter moves only when a shot made a missile).
  The host stamps every missile a seat's weapon shot makes from that input with it (`Projectile::shot`, set around the shot
  in `seat_weapons.rs`; the hand grenade is not stamped). The owner seat is the missile's `shooter`, which was replicated
  already. Snapshot `VERSION` 7.
* **Client.** `fire_weapon_shot_from` on a replica spawns the shot's missiles as *predicted* ones (same class, speed and
  model as the host's), tagged with the sequence and the input tick. Each predicted tick they fly straight (gravity for a
  grenade) and meet only the static world (`ProjectileWorld::step_predicted`); they die silently at a wall, after 1.5 s, and
  never make a burst, damage or explosion: the explosion is drawn from the host's events as before.
* **Replacing.** `apply_replicated_for` runs on each snapshot: a host missile of the local seat with sequence `s` removes one
  predicted missile of `s` (one for one, so a shot of several missiles works), and takes its place with a position blend
  (the jump decays with a 30 ms time constant, gone in about 100 ms), so one missile is drawn, never two. When the host fired a
  tick later than the client, its stamp is the next sequence: a missile younger than 0.3 s with no exact match replaces the
  predicted one of the sequence before. A predicted missile that the host did not make (no ammunition, blocked, out of the
  150 m of a partial snapshot) is dropped when a snapshot acknowledges its input tick plus 15 ticks (250 ms). A lost snapshot
  changes nothing: the next one does the same. A hostile sequence value matches nothing (0, another seat's, or one that was
  not fired) and costs nothing but a missile that expires.
* **Size.** One byte per missile at most (a small integer is one byte in the encoding): measured with `encode_delta`, a rocket
  blob of 271 bytes becomes 272, and a one-tick delta stays 15 bytes (the stamp does not change while it flies).
* **Single player, the host's own view and other players' missiles** do not change (no stamp, no prediction).

### The client's own hand grenade and the host's burst (T08-070)

* **Grenade.** The throw key is its own press, not the weapon. When a client presses it (`predict_hand_grenade`, same checks as the
  host's: alive, not riding, nothing carried, the interval, one grenade in the last known inventory) the grenade is spawned at once
  as a predicted one, with the next fire sequence. The press's first input carries that sequence in `fire_seq` (`CoopKeys`), the host
  stamps the grenade it throws on that rising edge with it (`seat_weapons.rs`), and the snapshot replaces the predicted one exactly
  as for a missile (same blend, same fallback to the sequence before, same grace). Nothing is taken from the client's ammunition and
  the predicted one does no damage and no burst: the host stays the only one that throws for real. No snapshot layout change.
* **Refused throw** (no grenade on the host, dead there): the host makes none, so the predicted one goes when a snapshot
  acknowledges its tick plus 250 ms, and at the latest by its age of 1.5 s.
* **Burst.** When the host's `Burst` event of a kind arrives, the nearest predicted missile of that kind within 4 m ends at once
  (`end_predicted_at`, in `apply_event`), without waiting for the next snapshot. A predicted missile never bursts itself, so the
  burst is drawn once, from the event.

Not done: a predicted grenade flies straight with gravity and ends at a wall; it does not bounce before the host's replaces it.

`coop_hit_fairness_tests.rs` (ss2-game, no game data) models the whole chain with the real `LagHistory` and `RemoteInterpolator`
over `NetSim` links of 100 ms round trip and 1 % loss each way: a scripted client aims at what its interpolation shows of a puppet
at 5 m/s; the host registers 200 of 200 shots (100 %), against 0 % when judged in the live world, and none (0 %) of
those aimed 1 m behind. A hostile `view_tick` (`0`, `u32::MAX`, `1`, the future) gains at most the limit. Cost: 1000
rewound casts with 4 seats and 100 puppets took 0.33 s in a debug build (0.33 ms per cast, copy of 100 colliders included; measured, not a release number).

## 7. What the player sees when something goes wrong

| Event | Effect | Handled by |
|---|---|---|
| a packet is lost | nothing visible: inputs and events repeat, the next snapshot replaces the state | redundancy |
| snapshots arrive late | remote entities extrapolate for up to 150 ms, then hold still where the guess ended (`Sample::Stale`: show a connection warning; T08-123: they held at the newest snapshot, which snapped a runner back by the whole guess) | `SnapshotBuffer` |
| the delay rises, or a snapshot comes early or late (jitter) | the clock the picture is drawn at runs on evenly: it follows the one found afresh each frame by at most a quarter of the time that passed (T08-123: found afresh it stepped by the jitter, a running enemy 1 to 1.5 m in one frame, and a shot was judged against the same stepping time) | `RenderSlew` (`NetClientLink::render_time_us`) |
| the last record of an enemy that stopped is lost (the guess ran on, the host tells again after 7 snapshots) | the drawn place slides to the right one over about a quarter of a second, not in one frame; a step of 5 m or more is a teleport and is not eased; a step is judged by the speed of the run times the time that passed, so a hitch of the machine (one long frame) is no surprise (T08-123) | `Ease` (`RemoteWorld::ease_puppets`) |
| an entity teleports or respawns | a jump, not a streak | `SnapshotFlags::teleport` |
| an event is older than the log keeps | skipped, not waited for | `EventReceiver` |
| a client floods or forges inputs | refused and counted; a kick policy can use the count | `InputBuffer`, T08-021 |
| client and server run different protocol versions | refused with a message that says who must update | `check_handshake` |
| the client's prediction is wrong | it is corrected (smoothly) | planned: T08-009 |

## 8. Glossary

- **Tick**: one step of the fixed-timestep simulation. **Snapshot**: the replicated state at a tick. **Input frame**: one tick's input from one client.
- **Interpolation delay**: how far in the past remote entities are drawn. **Reconciliation**: correcting the predicted local player to the server's state.
- **Datagram**: one unreliable packet. **Bulk**: a large reliable message, only for joining and level data.
- **Sim-safe**: allowed in code that must behave identically on every machine and every run.

## 9. Not covered yet

- The replication framework, prediction, lag compensation, join-in-progress, co-op rules, the server and client split: tasks T08-007, T08-009, T08-010, T08-013, T08-023, T08-004.
- The transport and the connection (T08-005's RFC 0006, T08-006), the wire format of every message, and session discovery (T08-019).
- Anti-cheat beyond the input stream's sanity limits (T08-021), net profiling (T08-018) and replays (T08-025).
- This guide is **provisional** where it describes the planned parts (sections 4 and 5): revise it when T08-007 and T08-009 land.

**Part 9 (T08-071, what a blow costs).** A blow's knockback is added on the host and nothing the client has before the
snapshot says so, so one position error per blow is the floor (part 8). The host's `PlayerHurt` message for the local
player now explains it: a position error that comes within 0.5 s (predicted time) of such a message, before or after it,
is counted in `PredictionStats::hit_fixes` (and logged as `hit_fixes` beside `corrections`) and not in `corrections`. A snap
is never explained away. Test room, 117 ms, 30 s, a hit every 2 s: 17 corrections (34 a minute) -> 2 corrections (4 a
minute) and 15 hit fixes, max error 8 cm, no snap. The other scenes are as in part 8 (standing 2, pacing 4, light shoved
2, props 0, door 6 a minute, 2 to 5 cm). Not measured: the village (data-gated, not played), and only blows that take
health send the message (a blow the armour takes up entirely does not).
