# Recorded demos (`.dem`)

- **Roadmap task:** T01-095 (reader: `crates/ss2-format-dem`)
- **Author / reviewer:** @Ihor-Ihorevych/agent (spec author and implementer by the owner's decision of 2026-11-29)
- **Confidence:** **high** for the container and the message framing (all four demos of the install read to their last byte; the counts below are reproduced by the reader's data-gated test), for the bit layout of member bodies (a test writer built from this description reproduces the original's bytes, test vector 3) for the class member tables of section 6c (every body of those classes in the five demos reads to its end mark) and for the puppet members 0, 4, 20 and 29 to 36 (values that make sense over 26,000 updates: positions that move smoothly, health that falls to 0 when the alive flag clears, mechanism names); **medium** for the playback rules and the version test (one static reading of the playback code), for the members of those tables that were never seen with a value (order and kinds from the member table only) and for the class names of the run-time codes (inferred from what their creates load).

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

- The three shipped demos and two recorded locally on `1_4_ApproachingCity` (22.6 MB and 1.5 MB):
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

- The first 3 bits hold the number of bits used in the last byte: 1 to 7, and **0 for all eight**. The **end** is
  at bit `(size - 1) x 8 + that number` (8 for a 0). Reading starts at bit 3. (An earlier reading took 0 as no bits,
  which made every body that fills its last byte look broken; with the correction the bodies read, high.)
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

### 6. The puppet members

Every puppet class (enemies, NPCs, turrets, vehicles, the player) starts its descriptor with the puppet base
class's members, none from further up (**high**: order and kinds from the member table, and every puppet body of the
five demos reads to its end with it; *seen* marks the members whose values were checked for sense):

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

| 46 | ride | handle |
| 47, 48, 49 | riding state, seat (name), way to the seat | ulong |
| 50 | stretch (*seen*: 1) | float |
| 51 | avatar view mode | bit |
| 52, 53 | barrier collision, net flags | ulong |
| 54, 55 | carried entity, carried part | handle, ulong |
| 56-62 | grab placement | float x 7 |
| 63, 64, 65 | wanted tool of the right hand (*seen*: the `.ctl` file of the held weapon), the entity picked for it, take it at once | string index, handle, bit |
| 66, 67, 68 | the same for the left hand (*seen*: `…_L.ctl`) | string index, handle, bit |
| 69 | tool entity to pick up | handle |
| 70, 71 | primary and secondary ammunition | ulong |
| 72 | maximum altitude | float |
| 73 | placement entity | handle |
| 74 | death damage type | ulong |
| 75-81 | placement at death | float x 7 |

The area velocity adjuster sits between members 45 and 46 in the table and has no replicated member of its own, so it
takes no index. A **placement** is four quaternion floats (unit length, *seen*) and then the position.

### 6c. The other classes

Descriptor indices continue from the parent's. `Vector3f` takes three slots, a placement seven. All **high** for the
kinds (every body reads to its end); the names are the member tables' own.

| Class | Members (in index order) |
|---|---|
| legged character (`0x1C003`), 84 | puppet 0-81, then pose, emotion |
| aircraft, hovercraft, rolling ball, 82 | the puppet members |
| turret (`0x1C007`), 90 | puppet, then parent entity (handle), placement relative to it |
| player puppet (`0x11001`), 131 | legged 0-83; lives 84 (*seen*: 3), weapons owned 85 and weapons held in pairs 86 (bit sets, *seen*), 11 ammunition counts 87-97 (*seen*); five weapon indices 98-102 (last selected right and left, the one before, the left and right one to raise); four jump power-up floats 103-106; last combo weapons right and left 107, 108; dual wielding bit 109; cheat flags 110; current chapter (handle) 111; player name 112 and model 113 (strings); auto aim, auto change, view bobbing (bits) 114-116; last damage heading and damage count (bytes) 117, 118; flipped fire buttons (bit) 119; frags, deaths, damage position, auto change mode, last damage (ulong) 120-124; third person (bit) 125; crosshair texture, size (float), colour 126-128; sprint toggled, auto jump (bits) 129, 130 |
| player brain (`0x11000`), 26 | the puppet it drives (handle) 0; look reset (byte) 1; auto aimed entity 2; hit distance 3; player index 4; name (string) 5; **look direction** 6-8 (heading, **pitch**, bank, radians); relative movement 9-11; velocity correction 12-14; position reset (byte) 15; last server position 16-18; floor and mover (handles) 19, 20; invulnerable (bit) 21; fire buttons (byte) 22; entity under the view ray (handle) 23, has one (bit) 24; usable entity (handle) 25 |
| player weapon (`0x17006` and the other weapons), 4 | last fire power (float), weapon index, player, right hand (bit; default yes) |
| projectile (`0x16017`), 22 | firing power, stretch (floats), owner (handle), parameter file 3 (string index, *seen*: `Rocket.ep`), damage multiplier, placement 5-11, velocity 12-14, original placement 15-21 |
| item (classes with `Item` in their name), 21 | visibility, original placement 1-7, spawner (handle), no gravity (bit), desired velocity 10-12, placement 13-19, body model |
| debris (`0x16013`), 29 | stretch, life time, collision, toughness, trail, explode on timer (bit), launch velocity 6-8, launch rotation 9-11, owner, ignore the owner (bit), placement 14-20, original placement 21-27, model |
| prop (`0x19001`), 34 | flags, manipulation flags, mechanism name, spawn effects (bit), two collision speeds (floats), original placement 6-12, looping animation, active at start (bit), stretch, default model, fade length, cull distance, shadows, physics (bit), placement 21-27, velocity 28-30, active (bit), current model, hidden (bit) |
| simple effect (`0x13001`), 26 | sound flags, sound, particle effect, initial placement 3-9, stretch, power, collision normal and penetration, volume, pitch, pitch random, hot spot, fall-off, two cone angles, cone volume |

**The shipped demos have a shorter player table.** `Demo_0001` to `Demo_0003` read only when three members are
absent (taken as contiguous, they start between 101 and 108); the two recorded on the installed build read with them. Which three cannot be told from the
data (the members there were not sent). The reader takes them to be the combo weapons and the dual wielding flag
(**low to medium**: an inference), and picks the table by whether the player's create reads to its end.

Two things the data shows about these members:

- **The view pitch** is brain member 7, positive looking up (**high**: for the player's own rockets the elevation of
  the projectile's velocity equals the last sent pitch in every sample).
- **Exception to the fixed baseline** for the player's brain and puppet (**medium**): an update that does not carry
  a member leaves the last value standing (the pitch holds between updates that omit it, and a wanted tool equal to
  its created value is sent again). The rule of section 5 and `replication.md` 3.4 would put it back to the baseline;
  what differs for these two classes was not traced.
- **The held weapon** is player members 63 and 66: the string is the weapon's tool file, `PlayerWeapon_<name>_R.ctl`
  or `_L.ctl`; an empty string (or an index the table does not have) means nothing in that hand (**medium**). In
  a demo of the installed build member 63 held the `_L` file and 66 the `_R` one, so a reader takes the side from
  the file's name (**seen** in one demo).

**The static level entities** arrive by an initial update and carry no class in the stream: their class is in the level
file, by the id of the remap list (`Timeline::build_with_level` takes it from the caller; the five demos' ids all
resolve). Their tables (**high**: every body of the five demos reads to its end; the base entity has no replicated
member of its own):

| Class | Members (in index order) |
|---|---|
| door (`SDoorEntity`), 5 | locked (bit), animation flags, current animation (string index, `Open`), seconds into it (float), door state (`EDoorState`: 1 closed, 2 closing, 3 opening, 4 open) |
| animated mover, 12 | default placement 0-6, relative path (bit), animation config, looping (bit), current animation (string index), seconds into it (float) |
| static model, 15 | current model, hidden (bit), flags, animated by a macro (bit), animation action, animation name (string index), fade in, cut back, fade into the new state (floats), animation flags, speed, strength (floats), wait (bit), loop count, seconds into the animation (floats) |

A door that is opening sends the seconds into its `Open` animation each step, and a closing one the seconds into the
same animation played backwards (the animation flags become 4, medium); it lasts about 0.5 s on the doors seen. An
update that leaves the state out keeps the last one (as for the player's classes, medium).

The external joint (`0xC`), the classes `0x21`, `0x17024` and the voting and world info entities have no table here.

### 8. Remote calls (T11-018)

A call's **function number** counts through the target's class chain, root first: each class adds the functions of its
own function list, network functions or not, in that list's order. So a number means something only with the target's
class. `CEntity` adds 3 and `CBaseEntity` 89; a puppet class adds 152 more, a legged character 25 more. Read from the
installed build's static class tables; every call of the two demos recorded on that build whose target the stream
knows carries the flags and the argument size of the function so numbered (**high**).

The arguments travel in the order the function declares them, four bytes each for a number, a flag, an entity handle
and a name (a string table index); a vector is three floats.

The shipped demos come from an **older build** with different numbers for some puppet calls. There a number is named
only where what the calls carry says which function it is (the animation, weapon tool file and shooting names), or
where the targets and the number agree with the installed build (**medium**):

| Function | Arguments | Installed | Shipped |
|---|---|---|---|
| `OnItemPicked` (item) | only the first player picks (flag), picker | 93 | 93 |
| `Destroy` (prop; static model 94 installed) | cascade (flag) | 93 | 93 |
| `OnProjectileKilled` (generic projectile) | none | 97 | 97 |
| `StoreTool` (puppet) | at once (flag), tool | 97 | 98 |
| `DoGenericAnimation` (puppet) | animation | 99 | 110 |
| `DoGenericShooting` (puppet) | shots, shooting process | 112 | 113 |
| `DoExplode` (puppet) | none | 137 | 132 |
| `DoStartPatroling`, `DoStopPatroling` (puppet) | none | 148, 149 | 148, 149 |
| `PlayEnteringIntoRideSequence`, `PlayExitingFromRideSequence` (legged) | way to the seat, seat, ride, ... | 245, 246 | 250, 251 |
| `DoGenericLeapOntoFoe` (legged) | leap | 248 | 261 |
| `DoKnockOut` (legged) | impulse (vector), add it (flag) | 261 | 244 |

`ss2_format_dem::calls` has the whole installed table (104 network functions). **There is no call for the player's
fire**: the input that fires goes to the server, which a demo does not hold, so the player's shots show as projectile
creates and falling ammunition counts. **A death is the alive bit**, not a call. On a level entity the class (and so the
name) needs the level file.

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
is members 30 to 32. Projectiles, items, debris and props have their position in their placement members, and a
projectile's parameter file is member 3. The chapter the player was in when the recording began is player member 111
(108 in the shipped demos' shorter table), a handle the remap list turns into the chapter entity's level id; all five
demos of this install carry it (T09-110). The scripts' own progress is not in the stream, and of the enemies killed
before the recording only their number (the game info's kills). The parameter file's folder tells enemies (`Puppets/Enemies/`, `Turrets/`, `Vehicles/`)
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

- Answered (T11-018): the members after the puppet's, and the descriptors of the player, the brain, projectiles,
  items, debris, props, effects and weapons (section 6c).
- Answered (T11-018): the remote call numbers (section 8) and the members of the static level entities (section 6c).
  Open: the numbers of the shipped demos' build for functions those demos do not call, and calls on a target the stream
  never created (seen in the long local recording).
- Which three player members the shipped demos lack.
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
