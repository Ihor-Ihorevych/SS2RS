# Network protocol: versioning, compatibility and changelog

`ss2_net::protocol` (T08-030) defines how two peers decide whether they can talk. It does not define the messages
themselves: there is no wire format yet (the transport is T08-005, the handshake T08-006, the snapshot protocol T08-007).

## The version

`ProtocolVersion { major, minor }`, shown as `1.4`. It is the **protocol** version, not the product version: a release can
change the game without touching it, and a client and a server must refuse each other cleanly when it differs
(`docs/RELEASING.md` section 1).

| Change | Bump | Meaning |
|---|---|---|
| a field removed, retyped or reordered; a message removed or its meaning changed; a new required step | **major** | an older peer cannot understand it |
| a new message or a new trailing field that an older peer can ignore | **minor** | compatible: the peers talk at the **lower** minor of the two |
| before the first release (**major 0**) | any change is a minor bump | every minor may break, so peers must have **exactly the same** minor |

## The schema hash

A version number is a promise made by people. `Schema` is a check made by the machine: list every message and its fields in wire
order (`Schema::new().message("Input", &[("tick", "u64"), ("buttons", "u32")])...`) and `Schema::hash()` gives a 64-bit FNV-1a hash
of that layout (length-prefixed, so `("ab", "c")` differs from `("a", "bc")`). Changing a field name, a type, the order of fields or
of messages, or adding a field, changes the hash. FNV-1a is a fingerprint against **accidents**, not a security measure.

The build keeps its schema next to the message definitions and a test pins the hash of it, so that changing a message without
bumping the version fails the build. (The pinned value in `crates/ss2-net/src/protocol.rs` is a test of the hash function and the
encoding; the game's real schema does not exist yet.)

## The co-op wire number (T08-080)

The co-op game announces protocol **0.N**, where N is the sum of four revisions (`ss2-app`'s `coop_net::WIRE_PARTS`):

| Part | Constant | Raise it when |
|---|---|---|
| datagrams and session messages | `ss2_transport::wire::LAYOUT` | a byte of `wire`, `delta` or `ss2_net::session` changes |
| input | `ss2_game::coop::INPUT_LAYOUT` | `NetInput` or the meaning of one of its bits changes |
| snapshot | `coop_replication::VERSION` | the snapshot layout changes |
| events | `coop_events::LAYOUT` | a tag is added or a layout changes (the test `the_event_layout_is_pinned` fails until then) |

A constant is only ever raised, so **a higher N is a newer build**; a change that an older peer could ignore counts too.
The schema hash is made of the four single revisions, so two builds with the same sum from different changes (two
branches) are refused as "not from the same source".

- **Join:** the host refuses a different N with `VersionMismatch { server }`; the client says whether the host is newer
  ("Update this game") or older ("The host needs to update").
- **LAN list:** the discovery reply carries the same version and hash; the Join form marks the game `OLDER VERSION`,
  `NEWER VERSION` or `DIFFERENT VERSION` (hash only) and does not join it.
- **Builds before T08-080** announce 0.1. They read the refusal and the reply as they are, so they refuse and are
  refused cleanly.

## The handshake check

Each peer sends `Handshake { version, schema_hash }` first. `check_handshake(local, remote)` answers:

- `Compatible(version)`: same major (and, at 0.x, same minor); `version` is the lower minor, which both must restrict themselves to;
- `VersionMismatch { local, remote }`: the majors differ (or the 0.x minors do); `explanation()` says which side must update;
- `SchemaMismatch`: the **same** version but **different** layouts, which means the two builds are not from the same source or the
  version was not bumped. The hashes of different minors are not compared, because they differ by design.

`Compat::explanation()` returns a sentence for the player or the log (`the other side is newer (protocol 2.0, this build speaks
1.0): update this game`).

## Mod hash and session password

The roadmap line for the connection (T08-006) also checks a mod hash. That is a different mechanism (the loaded content, not the
wire format) and belongs there.

## How to change the protocol

1. Change the messages and the `Schema` in the same commit.
2. Decide major or minor with the table above; bump `PROTOCOL_VERSION` (when it exists) accordingly.
3. Re-pin the hash in the schema test.
4. Add a line to the changelog below.

## Wire-format changelog

| Version | Change |
|---|---|
| 0.0 | No wire format exists. The version check and the schema hash are defined (T08-030); the messages are not (T08-005, T08-006, T08-007). |
| 0.0 (additive) | T08-047: co-op wire tag `0x18` "unknown peer" (one byte, host to client): sent to an address with no connection, at most every 250 ms per address; the client starts its token rejoin at once. Old peers ignore an unknown tag, so no version bump. |
| 0.0 (game blob) | T08-116: co-op snapshot blob VERSION 17, the layout is that of 16: the `spawner` of a puppet record names, for a rider that was placed with its ride and that no spawner made, the ride it sits in, and once it has fallen off the spawner that made the ride (the ride itself when the level placed it). The client makes the rider from the ride's own mount list, seats it when it is told the ride, and takes it off when it is told anything else or the ride is gone. A client of version 16 would make the ride instead of the rider, so the two are kept apart by the version. |
| 0.0 (game blob) | T08-056: co-op snapshot blob VERSION 3 (first byte of the game snapshot): the puppet, item and prop sections are `u16 n | presence bitmap | n fixed records` (a slot per entity, an absent one repeats the last sent record), whole snapshots use the same layout with all bits set, and the animation blobs are slotted the same way. Corpses and projectiles beyond 150 m of every player are left out of partial snapshots. A host and client of different blob versions ignore each other's snapshots. No transport wire change: `HostEndpoint` only exposes the confirmed ticks it already tracked. |
| 0.0 (game blob) | T08-057: co-op snapshot blob VERSION 4: a world epoch byte follows the version byte (it grows when the host makes its world again after a team wipe); new key event tag 27 `ChapterRestored { chapter: u64 }`. A replica ignores older epochs and rebuilds its world on a newer one. A host and client of different blob versions ignore each other's snapshots. No transport wire change. |
| 0.0 (game blob) | T08-023b: new key event tag 30 `TeamOutOfLives` (no payload): the host says every player is out of lives, a client shows "Game over" until a `ChapterRestored` or its own `PlayerRespawned`. The snapshot VERSION is unchanged (host and client are expected to be the same build). |
| 0.0 (event) | T09-269: new key event tag 29 `CampaignEnd(String)` (the ending movie's install path, empty for none): the host's scripts ended the campaign; a client plays outro, statistics and the ending, then leaves for the menu. Older peers ignore an unknown tag. No transport or blob change. |
| 0.0 (event, input) | T08-075: new key events tag 31 `CameraStarted { camera: u64, clip: String }` (the level's camera entity id and the clip it plays; a client plays the clip from its own data) and tag 32 `CameraEnded` (no payload). New `NetInput::pressed` bit `1 << 5` (`SKIP_CAMERA`): a client's fire press while it shows the host's camera; the host breaks the camera on its rising edge, for any seat. Older peers ignore the unknown tag and bit. No transport or blob change. |
| 0.0 (game blob) | T08-065: co-op snapshot blob VERSION 5: each player record ends with one more byte, the weapon in the left hand of a seat with two (255: none), after the stats. A client reads the water depth of other players from the level's own water, so nothing for it is sent. A host and client of different blob versions ignore each other's snapshots. No transport wire change. |
| 0.0 (game blob) | T08-067: co-op snapshot blob VERSION 6: each replicated projectile ends with one more byte, the fire sequence of the shot that made it (0: none). The input a client sends is 21 bytes (one more, `fire_seq`, at the end): a host reads only inputs of its own length, so a client of another version is ignored. A host and client of different blob versions ignore each other's snapshots. |
| 0.0 (game blob) | T09-052: co-op snapshot blob VERSION 7: an item record gets flag bit 2 and then one more byte, the mask of the seats that took it (bit n for seat n), only when the mask is not 0. A pickup that "stays" (weapons, ammunition, health and armour, most power-ups) is no longer removed when a seat takes it: it stays in the world and is hidden for the seats whose bit is set. An item nobody took costs nothing more, so a delta of an unchanged world does not grow. A host and client of different blob versions ignore each other's snapshots. |
| 0.0 (additive) | T08-013b: co-op wire tag `0x19` "ready" (`Wire::Ready { stamp: u32 }`, client to host, 5 bytes): the client's game is built for the level start `stamp` and can take a snapshot. Repeated with every flush until the client's first snapshot of that level start arrives. A host holds a joiner's snapshot stream from its seating (and every client's from a level change) until it hears the matching stamp, then starts that client's stream over with a whole snapshot (`HostEvent::Ready`, `reset_snapshot_baseline`). A whole snapshot of more than 32 fragments goes out as 32 fragments at once and the rest at about 1000 fragments per second (at most 64 per flush); nothing newer is started for that client until it is out (since T08-188 as fast as its line takes it, see the row of that task). Old peers ignore the unknown tag, so no version bump, and the snapshot VERSION is unchanged (the layout is the same). The host gives up waiting for a "ready" after 120 s. |
| 0.0 (game blob) | T08-076: co-op snapshot blob VERSION 8: the progress block gets a `u32` after the play time, the secrets found so far (a client clamps it to the level's own total). New key event tag 33 `Music` (current slot byte, 255 none; then six times a path string and an `f32` volume): the host's music state, sent when it changes and with every roster (about every 2 s), so a joiner hears what the host's scripts started. A host and client of different blob versions ignore each other's snapshots. |
| 0.0 (event) | T06-015b: new event tags. 34 `StaticSound` (kind byte 0 play once, 1 play once waiting, 2 play looping, 3 stop, 4 stop looping; `u64` sound entity; kind 1 adds `f32` fade in, `f32` fade out): a command the host's scripts gave one of the level's sound entities, key. 35 `StaticLoops` (`u8` n at most 100, n times `u64`): every sound entity the host has looping, sent with every roster while there is one (and once empty after the last), key; a client starts what it lacks and stops what is not listed (not when the list is full). 36 `PropLand` (surface as in the impact event, point, normal, `f32` size, `f32` strength): a prop landed hard, cosmetic. Older peers ignore an unknown tag. No transport or blob change. |
| 0.0 (event, game blob) | T08-077: new event tag 37 `ScriptClips` (`u8` n, then per entity `u64` id, `u8` m at most 4, per clip: name, mode byte, `u32` host start tick, `f32` age, `f32` offset, `f32` length or below 0 when unknown, `f32` speed), key. The puppet record's flags byte uses bits 2 to 4 for burning (0 none, else flames plus one). The record layout and the snapshot VERSION are unchanged; older peers ignore the tag and the bits. |
| 0.0 (event) | T08-079: event tag 20 `PlayerHurt` (slot, `u16` amount) gets an optional tail of three `i16`: a unit vector in the world's frame towards what hurt the player, left out for harm with no direction. An event's reader ignores bytes after what it knows, so an older client reads the new event as before, and a newer client reads an older one as having no direction. No transport or blob change, the snapshot VERSION is unchanged. |
| 0.0 (game blob) | T08-079: co-op snapshot blob VERSION 9: the "taken" byte of a prop record (present only when not 0) holds in bit 0 whether a player holds the prop, as before, and in bits 1 to 7 how many times a break has turned it into a substitute model; a replica switches its prop to that model and its collision. Same record layout, but an older build would read a broken prop as a held one, so the version goes up. A host and client of different blob versions ignore each other's snapshots. |
| 0.0 (event, game blob) | T09-775: co-op snapshot blob VERSION 10: each player record ends with three more bytes, `u16` lives left and a byte that is 1 when the seat has spent them all. New key event tag 38 `Mission` (`u8` n, at most 40 objectives of `u64` id, `u8` state 1 to 3, `u32` slot; then `u8` count and `u64` active beacons, at most 24; then `u8` count and `u64` players whose Netricsa icon is up, at most 8), told on a change and with the roster when not empty. Event layout 2. |
| 0.12 | T08-080: the co-op game announces protocol `0.<wire number>` (below) instead of `0.1`, so builds that cannot read each other refuse each other. No byte layout changed: the handshake, the refusal and the discovery reply already carry the version and the hash. |
| 0.0 (event, input) | T09-012: new key event tag 39 `Ping` (slot, position, a byte that is 1 when an enemy stands there): a player marked a place for the team. New `NetInput::pressed` bit `1 << 6` (`PING`): the host marks what that seat looks at on its rising edge. `coop_events::LAYOUT` 4, `INPUT_LAYOUT` 2. |
| 0.0 (wire, event) | T10-014b: wire tags `0x1A` `Say` (client to host: `u32` number from 1, then a length and at most 800 bytes; repeated every 200 ms until confirmed, one at a time) and `0x1B` `SayAck` (host to client: that `u32`). New key event tag 40 `Chat` (slot, text of at most 200 characters). `wire::LAYOUT` 2, `coop_events::LAYOUT` 5. |
| 0.0 (snapshot 11) | T08-085: a blob after the movers: every co-op portal as (`u64` id, on, how far its animation is). `coop_replication::VERSION` 11. |
| 0.0 (event) | T09-009: new event tag 41 `Looks` (`u8` n at most 32, then per seat: slot, character), sent with the roster; a seat that is not in it is Sam. The character is the name of its `.nfo` file, lower case, at most 48 letters, digits, spaces and `_-+'`; anything else reads as Sam. A client asks for its own with a `Say` whose text starts with the byte 1, once a second until `Looks` agrees; the host does not show that as chat. `coop_events::LAYOUT` 6. |
| 0.0 (event) | T09-258: event tag 5 `Voice` starts with the host's entity of the character (`u64`), so the voice moves with it on every machine. `coop_events::LAYOUT` 7. |
| 0.0 (snapshot 12) | T09-264: a blob after the portals: every diamond hand of the Kleerofski arena as (`u64` id, how far it is open, the length of its beam or none). `coop_replication::VERSION` 12. Since 2026-12-23 a length of -1 says that the hand is disabled (no change of the layout: an older build draws no beam for it). |
| 0.0 (snapshot 13, event) | T08-089: two blobs after the diamond hands: the state of every effect entity in the order of the level (a byte each: bits 0-1 idle, started, stopped, terminating; bit 2 emitting), and the tools the dead still hold as (`u64` id, list of `u32` hashes of the tool file). The animation blob of a puppet has two more fields when it holds a tool or tilts a gun: its tools' hashes and the tilt in thousandths of a radian. `coop_replication::VERSION` 13. New event tags 42 `ToolFlew` (model, position, rotation, size, velocity, spin, seconds) and 43 `PropSplash` (position, size), neither a key event. `coop_events::LAYOUT` 8. |
| 0.0 (snapshot 14) | T08-091: each player record ends with the ride he sits in, 16 bytes, and bit 2 of its flags says that his hands are not free (a prop is in them). Since 2026-12-23 (T09-783) bits 3 to 5 say which side the blow that killed him came from, a `MovingAnimationDirection` of 0 to 7 (no change of the layout: an older build ignores them). The ride: `u64` id, `u8` seat (255: in none), `u8` 0 sitting, 1 getting on, 2 getting off, `u16` hundredths of a second into that, and two `u16` shots left for the fire keys (65535: no limit). The velocity of a player in a ride is the ride's. `coop_replication::VERSION` 14. |
| 0.0 (input 3) | T08-092: an input is 22 bytes. `weapon` is no key any more but the weapon the player has chosen, its index plus one (0: not said), sent with every input; the new last byte is the same for the left hand while the hands fire on their own (combo weapons), 0 otherwise. New `buttons` bits `1 << 5` (his view is behind him) `1 << 6` (he looks through the scope) and `1 << 7` (his "Auto aim" is on). `INPUT_LAYOUT` 3. |
| 0.0 (event) | T08-023b: new key event tag 44 `Difficulty` (`u8`, the index in the five levels, 0 Tourist to 4 Serious), sent with the roster: the host's difficulty, which a client's session takes (its menus, its auto-aim factor); an index the client does not know is ignored. `coop_events::LAYOUT` 9. |
| 0.0 (snapshot 15) | T09-066: a corpse record holds the speed, the spin and the rest time of the stiff body it has gone limp into. |
| 0.0 (event) | T09-829: event tags 9 `Burst`, 11 `Death` and 12 `ModelBroke` end with three `i16`: how fast the thing was moving in the world's frame, in steps of 1/64 m/s, which its pieces take. `coop_events::LAYOUT` 10. |
| 0.0 (event) | T08-093: event tag 10 `Impact` ends with the seat whose shot it was (`u8`, 255 for nobody's); that seat's machine has shown it by itself and ignores it, and it is not sent when nobody else is there. New tags, all cosmetic: 45 `Effect` (file, position, turn as four `i16`, `f32` size, seat), 46 `Touch` (`u8` 1 the beam, 0 the saw; surface, point, normal, direction, seat), 47 `Trail` (start, direction, `f32` length, `u8` moving, seat), 48 `Bubbles` (position, turn, seat), 49 `PuppetWater` (parameter file, `u8` drowns, position, turn). Tags 42 `ToolFlew` and 43 `PropSplash` are now really sent. `coop_events::LAYOUT` 11. |
| 0.0 (snapshot 16) | T08-095: a blob after the effects: what scripts switched. The barrier fields, force fields and bouncers that are on (a bit each, in the order of the level), a byte for each shaker (0 at rest, else a number that changes with every start), the hidden static models, what can be used, the characters with a health bar over them, those nothing hurts, and the registered boss with its title. A list of another length than the level's is ignored. |
| 0.0 (event) | T08-096: new key event tag 50 `View` (seat, `f32` yaw, `f32` pitch, radians): the host turned that player's view (a respawn, a teleport of a script, a chapter or a portal, getting on a ride), and his machine turns it too; the others ignore it. `coop_events::LAYOUT` 12. |
| 0.0 (event) | T06-069: event tag 24 `Say` ends with a byte that is 1 when a character of the level says the line (`SayPuppet`), and then the host's entity of him (`u64`): every machine plays it from where he stands. `coop_events::LAYOUT` 13. |
| 0.0 (no change of layout) | T08-130: a host numbers its events from a random number below 2^31, not from 1, and sends a newcomer the first event alone until he has confirmed it. A client must take whatever number the first packet starts at, as it does after a late join. |
| 0.0 (no change of layout) | T08-141: the events of one packet need not follow one another without a gap (each has its number), and one that was sent comes again after a round, after three when the line loses packets, and then when its confirmation is overdue. A snapshot may be made against one the client has not confirmed yet; a client that never got that one drops it, as before. |
| 0.0 (no change of layout) | T08-142: while a client's confirmations are late (its line is full) the host sends it fewer snapshots, and each event once until its confirmation is overdue. |
| 0.0 (no change of layout) | T08-147: nothing on the wire changes; builds 0.1.0, 0.1.1 and this one play together in both roles. A host keeps an input that came after the tick it was labelled for, once, for up to 30 ticks (before it threw it away) and does what its buttons pressed and its fire and jump taps did, on its next tick; with a guest of an older build the input is the same bytes, so an old guest gains the same. A new guest labels its inputs 3 to 8 ticks ahead of the host's tick (3 before), by the jitter of its line, and puts the taps of an input it folds into the next one it sends (an old host reads them as any input). A host repeats the last held input for 12 ticks (0.2 s, 30 before) and then stops the movement and lets go of the fire, jump and sprint keys; a new guest runs up to 16 ticks of a long frame (5 before). A host shields a seat that has said nothing for a second (the 3 s protection of a joiner, at most 20 s, then 40 s without) so that the guest's body is not killed while his machine is away. A guest keeps the events he has not read this frame (more than 256) and reads them in order the next frames, and drops the sounds and sparks of a backlog beyond 4,096, never the key ones. |
| 0.0 (no change of layout) | T08-159: the byte of each effect entity (T08-089) carries in bits 3-7 how often scripts started it, modulo 32, so that a second start of a running effect is seen. An older host leaves them 0, and an older client reads bits 0-2 only. |
| 0.0 (additive) | T08-168: co-op wire tags `0x1C` `Can` (client to host: `u32`, a bit for each thing this client understands beyond the first version; bit 0: snapshots that say what moved) and `0x1D` (host to client: a snapshot fragment laid out as tag `0x14`, whose bytes are coded by `delta::encode_moved`). `Can` goes with every ping, so a lost one is said again and needs no answer. The host sends `0x1D` only to a client that said bit 0. Older hosts ignore `Can` and older clients never say it: both go on with `0x14`. This is the way for further additions: a bit here, not a new version. |
| 0.0 (additive) | T08-171: co-op wire tag `0x1E` `Word`, both ways: a `u32` that says how things stand with the app now; the newest counts. A new one goes out at once and ten times a second for a second, one that stands every second. A host sends his only to a client that sent one, so no older version meets the tag from him, and an older host ignores it. The game uses it for the movies the team watches together (`crates/ss2-app/src/coop_showing.rs`). Client: byte 0 the number of the showing, byte 1 bit 0 "through with it", bit 1 "wants to skip", bit 2 "saw nothing of it" (he has no such movie, or came in the middle), bit 3 "it stands still for him" (both T08-172). Host: byte 0 the number, byte 1 what is shown (1 the movie after a level, 2 the ones before it, 3 a script's scene) with bit 7 "over", byte 2 how many want to skip, byte 3 how many it takes. |
| 0.0 (additive) | T08-151: a snapshot goes on after its destroyed ids with additions, each a `u8` kind and a `u32`-counted blob. A reader passes over a kind it does not know; versions up to 0.1.5 stop reading at the destroyed ids, and a snapshot of theirs has no additions: neither minds the other, so `VERSION` stays 17. Kind 1, what the characters do over what they stand or move with (a blow, a shot, an action): empty when nobody does anything, else the host's tick (`u32`) and for each such character within the reach of the snapshot its id (`u64`), the tick its clip began (`u32`), the last eight bits of which start of it this is (`u8`), flags (`u8`: bit 0 it loops, bit 1 it starts without a cross-fade), its speed (`f32`) and the clip's name (`u8` length, UTF-8). A character that is not named does nothing. |
| 0.0 (additive) | T08-143: co-op wire tag `0x1F`, client to host: several messages in one datagram, each as a `u16` length and the bytes it would have had by itself (at most 16 are read; one in another is not). A client says `Can` bit 1 when it knows this, the host answers such a `Can` with one of his own (tag `0x1C`, now also host to client) that says the same, and only after that the client's inputs, confirmations, words and chat of one flush travel together. A new connection starts without it. `Ping` and `Can` always go by themselves: a host of an older version that took the place of a newer one reads them and answers `0x18`. |
| 0.0 (additive) | T08-174: addition kind 2 of a snapshot, the full health of the living characters whose health a script set: an id (`u64`) and a health (`f32`) for each. Left out when there is none. The full health of the others follows from their files and the difficulty. |
| 0.0 (additive) | T13-006b: co-op wire tag `0x20` `Mods`, host to a guest it refuses with `ModMismatch`, sent just before the refusal and to all together at most ten times a second: a `u16`-counted blob of at most 800 bytes in the app's own layout: how many mods the host plays with (`u8`), then for each in load order the digest of its files (`u64`), its id and its display name (each a `u8` length and at most 48 bytes of UTF-8). A list that does not fit is not sent. Versions up to 0.1.5 ignore it, for they are not connected; a guest that does not get it tells the player to ask the host. |
| 0.0 (additive) | T08-176: addition kind 3 of a snapshot, the host's rules that a guest shows or counts by: `u8` (bit 0 infinite ammunition, bit 1 no lives are counted) and `u32`, how many times over the enemies come with the players there are. Left out when all three are as in a plain game, which is also what a guest of an older host goes by. |
| 0.0 (additive) | T09-896: bit 2 of the rules (addition kind 3): this host lets a sprint count in the water, so the addition now stands in every snapshot of such a host. A guest that read it sets bit 8 (`SPRINTS_IN_WATER`) in the buttons of every input, and the host steps his body by that bit; a guest of an older host never sets it, and an older host passes over it. |
| 0.0 (additive) | T10-151: bit 3 of the rules (addition kind 3): the players of this server may vote for another level. A guest that read it shows "Change Level" in the pause menu; the vote itself is the chat's word `!map LEVEL`, as before. An older guest passes over the bit. |
| 0.0 (additive) | T09-894: bit 9 (`NO_AUTO_JUMP`) of the buttons of an input: the guest has his option "Use auto jump" off, so his body does not jump by itself on the host. Sent under the same condition as bit 8. |
| 0.0 (timing) | T08-188: a whole snapshot of more than 16 fragments goes out as fast as the client's line takes it. The host tells by the confirmations of events that follow the fragments; when the game has none to send it sends an **empty event** (a sequence number and no bytes). A receiver confirms it like any other and ignores it, as every build since 0.1.0 does with an event it cannot read. The same whole snapshot may come again, the later part of its fragments first. A client counts the 600 ticks that a snapshot may be ahead from when its first one began to arrive, not from when it was whole; clients up to 0.1.7 do not, and refuse what follows a first one that was more than 10 s under way. No layout change, no version bump. |
| 0.0 (additive) | T08-191: the host's level announcement (the event with the first byte `0xA1`: level start `u32`, length `u16`, level id) ends with a `u64`: FNV-1a over the class names of the level file's entities in the order of the file, each followed by a line feed. Left out when the level came from no file. A guest whose own file gives another number leaves. Older builds read no further than the level id. |

## LAN discovery packets (T08-019b)

A separate, small protocol beside the game connection, over plain UDP on **port 25599** (`ss2_transport::DISCOVERY_PORT`).
The codec is `ss2_net::discovery`, the sockets `ss2_transport::lan`. Numbers are little-endian; a text is one length byte
and that many bytes of UTF-8.

Every packet starts with the magic `SS2D`, a discovery wire version (`u8`, **1**) and a kind (`u8`).

| Query (kind 1), client to the broadcast address | bytes |
|---|---|
| magic, version, kind | 6 |
| nonce (`u64`) | 8 |
| protocol major, minor (`u16` each) | 4 |
| zero padding up to **256 bytes** (required) | 238 |

| Info (kind 2), host to the sender of the query | bytes |
|---|---|
| magic, version, kind | 6 |
| the query's nonce (`u64`) | 8 |
| protocol major, minor (`u16` each) | 4 |
| schema hash (`u64`), mods hash (`u64`) | 16 |
| players, max players (`u8` each) | 2 |
| game port (`u16`) | 2 |
| password needed (`u8`) | 1 |
| host name (at most 32), level id (at most 48), game mode (at most 24; `coop`) | 3 + up to 104 |

Rules: a reply is at most 146 bytes, so never longer than the 256-byte query; anything that is not a padded query gets no
answer; a host answers one source address 4 times at once and then 2 per second, and everyone together 200 at once and
then 100 per second. The client accepts only an info packet with the nonce of its running scan, joins the **address the
reply came from** with the port in the packet, and marks a different protocol version or schema hash. Nothing is
authenticated: anyone on the network can answer.

A change of this layout bumps the discovery wire version, not the protocol version.

## Not covered

- The messages, the handshake exchange and the retry or timeout behaviour (T08-006).
- Negotiating optional features beyond the lower minor, and protocol upgrades of a running session.
