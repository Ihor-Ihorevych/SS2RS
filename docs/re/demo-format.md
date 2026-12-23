# Recorded demos (`.dem`)

- **Roadmap task:** T01-095 (reader: `crates/ss2-format-dem`)
- **Author / reviewer:** @Ihor-Ihorevych/agent (spec author and implementer by the owner's decision of 2026-11-29)
- **Confidence:** **high** for the container and the message framing (all four demos of the install read to their last byte; the counts below are reproduced by the reader's data-gated test), for the bit layout of member bodies (a test writer built from this description reproduces the original's bytes, test vector 3) and for the puppet members 0, 4, 20 and 29 to 36 (values that make sense over 26,000 updates: positions that move smoothly, health that falls to 0 when the alive flag clears, mechanism names); **medium** for the playback rules and the version test (one static reading of the playback code), for the rest of the puppet prefix (member order and kinds from the class's member table, not every member seen with a value) and for the class names of the run-time codes (inferred from what their creates load).

## Summary

A demo is what the original's server sent to one extra client slot, the **recorder**, while a game ran: the
client-bound **network message stream**, cut into one block per simulation step and stamped with that step's
time. It contains **no player input and no camera**: it contains the server's decisions, entity creates and
deletes, member updates of every relevant entity (the player and the enemies included), remote calls. Playing
a demo back is a client that reads the messages from a file instead of a socket: the original's simulation
does not run (`netIsDemoPlayback`), entities show the recorded state.

Started with `+sam_bStartDemoPlayback 1 +sam_strDemoFile Content/SeriousSam2/Demos/Demo_0001.dem`
(`console-config.md`). The install ships three, `Content/SeriousSam2/Demos/Demo_0001.dem` to
`Demo_0003.dem`, each with a `.nfo` text file (`NAME="BRANCHESTER"`, `TIMESTAMP="Mon, 13-02-06 14:57:52"`).

This page completes `replication.md` section 3.10 (which decoded the framing) with the header, the playback
rules, the member bodies and how to build an entity timeline from them.

## Evidence

- The three shipped demos and a fourth one recorded locally on `1_4_ApproachingCity` (22.6 MB, 509.6 s):
  read to their last byte by `ss2_format_dem::Demo::from_bytes` (test `every_demo_of_the_install_reads`).
- The engine's playback interface, packet reader and network descriptor builder were read statically in
  `Engine.dll` (Ghidra 12.2, local decompile tree, `CLEANROOM.md`); the member tables of the puppet classes were
  read from `Sam2Game.dll`'s static class data. Nothing was run for this page.
- Statistical checks on the data, listed with each rule below.

## Layout

All numbers little endian. A `string` is a `u16` length and that many bytes (8-bit text, no terminator).
`Time` is a signed 64-bit count of 2^-32 s (`main-loop.md`).

### 1. Container

| Bytes | Content |
|---|---|
| 8 | `DMST` `AVTR` |
| 4 | `u32` **recorder slot**: the client index the recorder used (16 in all four demos: the host's own slot, `replication.md` 3.1). Playback stores it as its client index; its default before reading is 17. |
| 12 | `TIME` + `Time`: the **start time**. Playback sets its clock to it as soon as the file opens. |
| ... | blocks |
| 4 | `DMEN`: end of the demo. Nothing follows. |

A **block** is `TIME` + `Time`, then `MSGS`, then messages until the next `TIME` or `DMEN`. The first block
repeats the start time and carries the join snapshot. A message starts with its type byte; types are never
0 or above 19 (playback stops with "Invalid message type in the demo stream." otherwise).

### 2. Playback rules (medium)

- On open: check `DMST`, `AVTR`, read the slot, check `TIME`, read the start time, set the simulation clock to it.
- Each frame, while the clock is at or past the next block's time: read the next chunk ID; `TIME` reads the
  block's time; `MSGS` and the messages after it are handed to the normal client message handlers one by one;
  `DMEN` stops the simulation, closes the stream and posts the event `Message.Network.DemoPlaybackFinished`.
  Any other chunk ID is an error ("Unexpected chunk ID ... encountered in the demo file.") that also ends
  playback. A handler that cannot take a message yet (an entity or string it does not know) stops the block
  there and continues with it on the next frame.
- **Version test** on the connect response: the recorded version string is turned into a version number and
  accepted when its first and third parts equal the running build's, and the second part is equal or at
  least 68. The shipped demos carry `2.068.00:61409; 2006-PATCH-2-068-inc`, the build of the install.
- A demo can be recorded while playing one back: each message read is also written to the recording.

Consequence: playback time is the recorder's time. Blocks are spaced by the recording machine's frame time
(8.5 to 100 ms in the shipped demos, median 16 to 21 ms), not by a fixed tick.

### 3. Messages

The 19 types and their fields are `replication.md` section 3.3; in demos only 4 to 19 occur. Fixed layouts:

| # | Fields |
|---|---|
| 4 connect response | string version, string message (`DemoRec`), string world path, `u8` accepted, `u8` client index, `Time` |
| 5 disconnect | string reason |
| 6 session parameters | `u32` bandwidth (10,000), 3 x `f32` avatar position (0), 2 bytes unknown, `u8` pause requested, `u8` paused |
| 7 remap list | `u16` count, count x (`u32` level entity id, `u32` server handle) |
| 8 module index | string module (`Bin/Sam2Game.module`), `u8` index |
| 9 string index | string, `u32` index. **An index can be assigned again later** (index 4, first `Sight`, and index 0 are reused in `Demo_0001`): the newest string wins. |
| 10 create entity | `u32` handle, `u32` **level entity id** (`0xFFFFFFFF` for an entity made at run time), `u8` module index, `u32` **class code**, `u16` body size, body |
| 11 delete entity | `u32` handle |
| 12 update, 13 initial update | `u32` handle, `u8` body size, body (size 0 = nothing differs) |
| 14, 15 remote call | `u8` flags, `u32` handle, `u32` function id, `u16` size, arguments |
| 16, 17 keep-alive | nothing |
| 18 pre world change | string world |
| 19 post world change | `u8` success |

The create message's three naming fields are now resolved: the second field is the entity's id in the level
file (the props of the snapshot carry ids such as 9,823, in the range of level ids; not yet matched against
the world file, medium; spawned enemies, projectiles and
debris carry `0xFFFFFFFF`), the byte is the module index and the last field is the class code.

### 4. Class codes

The class code is the same number the world files use for an entity class (`ctsemeta-entity-codes.md`, high):
`0x1C003` legged character, `0x1C004` aircraft, `0x1C007` turret, `0x19001` prop, `0x15xxx` items and so on.
The demos also use codes no world contains; what their creates load and how long they live identify them
(**medium**):

| Code | Inferred class | Why |
|---|---|---|
| `0x16` | game info | one per demo, made in the snapshot |
| `0x11000` | player brain | one per demo, its create carries `Player16` |
| `0x11001` | player puppet | one per demo, its create carries the player's name; the weapon tool files arrive with it |
| `0x13001` | simple effect | the spawn effects and thunder sounds load with it |
| `0x16013` | debris | debris models and trails load with it; 222 in `Demo_0001`, deleted after a median 0.65 s |
| `0x16017` | generic projectile | projectile parameter files (`Rocket.ep`, `TankPlasma.ep`) load with it; deleted after a median 0.6 s |
| `0x17006`, `0x17008`, `0x17012`, `0x17014`, `0x17016` | player weapons | each is its weapon item's code plus one (rocket launcher, minigun, grenade launcher, auto shotgun, double shotgun) and appears when the player picks the item up |

### 5. Member bodies (bit packed)

Create, update and initial update bodies are a bit stream, **least significant bit first** (bit 0 of byte 0
is the first bit).

- The first 3 bits hold the number of bits used in the last byte (0 to 7). The **end** is at bit
  `(size - 1) x 8 + that number`. Reading starts at bit 3.
- Then `(member index: 8 bits, value)` pairs until the end. Indices increase within a body (no exception in
  the puppet bodies of `Demo_0001`).
- An index points into the class's **network descriptor**: the flagged members (`SMF_NETUPDATE`,
  `replication.md` 3.4) of the class and its parents, **parents first**, each table in its declared order;
  a fixed array (a `Vector3f` is three floats, a placement `QuatVect` seven) takes one slot per element.
  The stream does not carry the descriptor: a reader must know it.
- A value is **absolute**: an update carries the current value of each member that differs from the
  baseline (`replication.md` 3.4), never a difference.

Value encodings (the descriptor's member kind decides):

| Kind | Encoding |
|---|---|
| float | sign bit (1 = negative), then the magnitude of `round(value x 256)` as `ulong` |
| BOOL | 1 bit |
| 1-byte integer | 8 bits |
| 2-byte integer | 1 bit; 0: 8 bits follow, 1: 16 bits follow |
| 4-byte integer, enumeration, pointer, name (`IDENT`) and resource reference (as a string table index) | `ulong`: 2 size bits; 0: 8 bits, 1: 16 bits, 2: 8 high bits then 16 low bits, 3: 32 bits |
| string | a 2-byte integer length as above, then that many bytes starting at the next byte boundary |
| entity handle | 8 high bits, then an `ulong` for the low 24 bits |

Signed 4-byte members (health) use the unsigned `ulong`; a negative value travels as its 32-bit pattern.

### 6. The puppet prefix

Every puppet class (enemies, NPCs, turrets, vehicles, the player) starts its descriptor with the puppet base
class's members, none from further up (**medium**: order and kinds from the member table, confirmed by
values for the members marked *seen*):

| Index | Member | Kind |
|---|---|---|
| 0 | maximum health (*seen*: 15 to 500) | ulong |
| 1 | puppet parameter file (*seen*: `…/Puppets/Enemies/BullSoldier.ep`) | string index |
| 2 | character behaviour file | string index |
| 3 | alignment | ulong |
| 4 | health (*seen*: falls to 0 when 20 clears) | ulong |
| 5 | armour | ulong |
| 6, 7, 8 | rotate on goal point, pass through goal point, goal point reached | bit |
| 9-11 | position when the goal point was set | float x 3 |
| 12 | look target | handle |
| 13-15, 16-18 | goal point, last reached goal point | float x 3 each |
| 19 | move type | ulong |
| 20 | alive (*seen*) | bit |
| 21 | move abilities | ulong |
| 22-28 | original placement | float x 7 |
| 29 | current mechanism (*seen*: `Default`, `Crouch`, `RagdollSimple`) | string index |
| 30-32 | **position** x, y, z (*seen*) | float |
| 33-35 | velocity | float |
| 36 | **heading** in radians (*seen*) | float |
| 37-44 | speed, mover, deceleration, acceleration, turning, thrust angle, patrol speed, patrol turning multipliers | float |
| 45 | random value | float |

The derived classes follow from index 46 (the player puppet uses indices up to at least 112). With this prefix,
**99.0 % of the non-empty legged-character updates of `Demo_0001` read to their end mark exactly** (13,860 of
14,005); 83 stop at a member above 45 and 62 overrun, so one prefix member's kind is still wrong for some
value (open question).

### 6b. The game info (T09-791)

The game info entity (class `0x16`) says what game was recorded. Its descriptor is the replicated members of its
statistics, then those of the session parameters, then the screen size and the winner, each in the order of its own
table (`players-session-classes.md` section 8, `replication.md` 3.4). The create carries what differs from a game
with nothing chosen; an update carries the statistics that changed. With this table **every create and update of the
five demos of this install reads to its end mark exactly** (high).

| Index | Member | Kind |
|---|---|---|
| 0-5 | secrets found, secrets there are, kills, enemies there are, score, seconds played | integer |
| 6-8 | cheating, saving, statistics frozen | bool |
| 9, 10 | game type (1 is single player), difficulty (1 Tourist to 5 Serious; 3 when absent) | integer |
| 11 | friendly fire | bool |
| 12-16 | extra enemy strength, enemy strength per player, most lives, most players, private slots | integer |
| 17-23 | voice, play for statistics, infinite ammunition, no serious bombs, weapons stay, ammunition stays, health and armour stay | bool |
| 24, 25 | frag limit, time limit | integer |
| 26-28 | lives are used, respawn in place, sprinting | bool |
| 29-31 | enemy multiplier, multiplier per player, enemy max multiplier (per cent) | integer |
| 32 | rocket jumping | bool |
| 33 | seconds of invulnerability after a respawn | integer |
| 34 | combo weapons | bool |
| 35 | score for an extra life | integer |
| 36 | spawner multiplier | float |
| 37-39 | screen width, screen height, winner (not seen in any demo) | float, float, integer |

The three shipped demos are of Normal games with nothing chosen. `ss2_format_dem::game_info` reads the entity, and
`ss2-app --demo-compare` plays our level with the same difficulty, enemy multipliers and enemy strength.

### 7. Building a timeline

Fold the stream in order: string index messages fill the string table; remap lists map server handles to
level ids; a create starts an entity record (class, level id, time, decoded body); an initial update of an
unknown handle starts a record for a static level entity; updates apply to the live record; a delete ends it.
For puppets, **died** = the first time the alive bit is 0 or the health is at most 0, and the position track
is members 30 to 32. The parameter file's folder tells enemies (`Puppets/Enemies/`, `Turrets/`, `Vehicles/`)
from NPCs (`Puppets/NPCs/`). `ss2_format_dem::timeline::Timeline` does exactly this.

`Demo_0001` (`2_3_Branchester`, 45.4 s): 17 enemy puppets appear (12 die), 8 NPCs, one player whose track
has 2,331 position samples. `Demo_0002` (`5_1_Village`, 38.2 s): 37 enemies (13 die). `Demo_0003`
(`7_2_City_Part_II`, 36.6 s): 34 enemies (7 die).

## Invariants

- The file starts with `DMSTAVTR`, a `u32`, `TIME`; ends with `DMEN` and nothing after it.
- Every message type is 4 to 19; every length stays inside the file.
- A body's end is at or before its last bit; reading never needs bits past it.
- The reader must reject a truncated file at any point (it does: every prefix of the synthetic test demo fails).

## Message counts (high: the reader's data-gated test asserts them)

| | `Demo_0001` | `Demo_0002` | `Demo_0003` |
|---|---|---|---|
| size (bytes), level | 2,029,309, `2_3_Branchester` | 1,052,862, `5_1_Village` | 1,430,104, `7_2_City_Part_II` |
| blocks (steps), duration | 2,738, 45.41 s | 1,810, 38.25 s | 1,866, 36.58 s |
| creates, deletes | 350, 306 | 295, 280 | 301, 274 |
| updates, initial updates | 244,672, 186 | 95,223, 117 | 141,725, 171 |
| string index, remap lists | 96, 9 | 38, 8 | 50, 9 |
| reliable / unreliable calls | 31 / 91 | 29 / 48 | 21 / 30 |

## Open questions

- The members after index 45 for each puppet class (the player's weapons and inventory; the legged
  character's pose and emotion), and the descriptors of props, items, projectiles and debris (their positions
  would give projectile paths and item pickups).
- The remote call function ids: which number is which call (`DoGenericShooting`, `OnItemPicked`, …) would
  give shots and pickups as events.
- The two unknown bytes of the session parameters.
- Answered (T09-791): the difficulty and the game parameters are in the stream, in the game info entity
  (section 6b).

## Test vectors

1. **Header** (`Demo_0001`): `44 4d 53 54 41 56 54 52` (`DMSTAVTR`), `10 00 00 00` (slot 16), `54 49 4d 45`
   (`TIME`) + `dc 01 e3 6d 06 00 00 00` = 27,613,397,468 = 6.429245 s; then the same `TIME` again, `MSGS`
   and the connect response of `replication.md` test vector 2.
2. **An empty update**: `0c` + handle + `00`.
3. **A position update** (member 30 = 503.8828125 = 128,994 / 256): bytes `f6 60 80 f8 3d`. Bits from bit 0:
   `110` = end mark 6 (the body ends at bit 38); `01111000` = index 30; `0` = positive; `01` = size 2 (24 bits);
   `10000000` = high byte 1; 16 bits `0xF7E2`; 128,994 / 256 = 503.8828125. The reader's test writer produces
   these exact bytes from the value.
4. **A bit member**: bytes `84 0b`: end mark 4; index 112; one bit `1` (the end is at bit 12).
