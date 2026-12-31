# Replay files

`ss2_net::replay` (T08-025) is the file format and the reader and writer for **replays**: a recorded session that can be played
back, attached to a bug report, and checked for desyncs. It is pure data and logic (no clock, no hash map, no I/O of its own),
so it sits with the other sim-safe netcode modules and can be fuzzed.

It knows nothing about what an input or a snapshot **means**: payloads are opaque bytes that the game encodes. What it
guarantees is the container.

## What is in a replay

| Part | Content |
|---|---|
| **Header** | build text, protocol version, **schema hash** (a replay of another schema cannot be played), tick rate, random seed, map, player count, up to 16 short `key=value` notes |
| `Input` records | a player's input for a tick |
| `Snapshot` records | the whole game state **before** the inputs of that tick: keyframes to start playback or to seek from |
| `Event` records | gameplay events (for tools that read replays) |
| `StateHash` records | a hash of the state after a tick: playback calls `check_hash` and the first tick that differs is where it **drifted** from the recording |
| **End** record | the number of records: a replay with a right end record is **complete** |

Records are in tick order (the writer refuses a record for an earlier tick; the reader stops at one).

## The byte format (version 1, little endian)

```
file    = "SS2R" · version u16 · header_len u32 · header · crc32(header) u32 · record*
record  = kind u8 · len u32 · payload · crc32(kind, len, payload) u32
kinds   = 1 Input (tick u64, player u8, data) · 2 Snapshot (tick u64, data) · 3 Event (tick u64, data)
          · 4 StateHash (tick u64, hash u64) · 0xFF End (record count u64)
header  = build str · protocol u32 · schema_hash u64 · tick_hz u32 · seed u64 · map str · players u8 · meta_count u8 · (key str, value str)*
str     = len u16 · UTF-8 bytes (at most 256)
```

The CRC is the usual CRC-32 (IEEE 802.3, as in zip and PNG).

## Damaged, cut and hostile files

A crash is when a replay is most wanted, and a file attached to an issue is untrusted input, so the reader is built for both:

- **Only a bad header is an error** (`BadMagic`, `UnsupportedVersion`, `HeaderTruncated`, `HeaderCorrupt`, `HeaderInvalid`, each with a message).
  Anything wrong after the header ends the replay **at the last good record** and `Replay::end()` says why
  (`MissingEnd`, `CutShort`, `BadChecksum`, `UnknownKind`, `TooLarge`, `OutOfOrder`, `TooManyRecords`, `BadPayload`, `CountMismatch`,
  `TrailingData`), with the byte offset. A recording whose game crashed (no end record) is therefore still playable up to the crash.
- **Every record is checked by CRC-32** before it is used. A test flips **every** bit position of a replay (three bits per byte) and
  checks that the records read are always a prefix of the original and the file is never called complete; another cuts the file at
  every byte.
- **Lengths are checked before anything is read or allocated** (a record claiming 4 GiB is refused as `TooLarge` without reading it);
  memory is bounded by `Limits` (4 MiB per record, 5,000,000 records by default).
- The fuzz target `replay_parse` (`docs/FUZZING.md`) feeds raw bytes **and** a script that builds a valid replay and damages it in a few
  places (so the checksums are right and the fuzzer reaches the record logic); a replay that reads must play through and write out
  again to the same records. 90 seconds, 90,000 runs, no finding.

## Using it

```rust
// Recording (the game calls this once per tick)
let mut writer = ReplayWriter::new(header)?;
writer.push(Record::Snapshot { tick, data: state_bytes })?;     // every few seconds
writer.push(Record::Input { tick, player, data: input_bytes })?;
writer.push(Record::StateHash { tick, hash })?;
file.write_all(&writer.drain())?;                // optional: stream a long session to disk; never repeats bytes
file.write_all(&writer.finish())?;               // the rest, plus the end record

// Playback
let replay = Replay::parse(&bytes, &Limits::default())?;
let mut playback = Playback::new(&replay);
let (tick, state) = playback.seek(wanted_tick).unwrap();   // latest keyframe at or before: restore `state`
while let Some((tick, records)) = playback.step() {         // that tick's inputs, events and hashes, in order
    // apply the inputs, step the sim, then:
    // playback.check_hash(tick, sim.hash()) -> Match | Mismatch { expected } | NotRecorded
}
```

A keyframe is the state **before** the inputs of its tick, so after restoring it, `step()` returns that tick's inputs first.

## Recorded co-op games (T08-025b)

`crates/ss2-app/src/coop_tape.rs` writes and plays recordings of a game that was **joined**. *Options, Network, Record joined games* (off unless
chosen; `record_games` in `coop.toml`) records every game joined from then on as `co-op-<time>.ss2replay` in the folder `co-op` beside the log. The
newest ten are kept, one ends by itself at 512 MiB, and it is handed to the system once a second, so a crash loses no more.
PLAY DEMOS in the main menu lists them, and `ss2-app --replay FILE` plays one too: the level loads as in the recorded game, the recorded player walks and shoots with what they pressed, and at the end the
screen says that the recording is over.

While one is watched, the jump key plays it 2, 4 and 8 times as fast, then as it was again, and the screen says how far it is; a menu (or Netricsa, or the
console) over the game stops it (`coop_watch.rs`, T08-025e). Faster is more steps of the whole game in one frame, not longer ones, so what happens is the same;
a machine that cannot keep up plays less fast. The recording's clock is what was played of it.

What is in the file is what the client loop took in, in its order: an `Input` record for each tick the recorded player was stepped (the co-op input,
22 bytes), and an `Event` record for each thing the host said. The first byte of an event is its kind:

| Kind | Then |
|---|---|
| 0 connected | the seat |
| 1 another host, 2 refused, 3 disconnected | nothing (the reason may name a host and is left out) |
| 4 game event | the event as the host sent it |
| 5 state of the world | host tick u32, acknowledged input u32, the state as `ss2_transport::delta::encode_moved` tells it against the one before |
| 6 word on a showing | u32 |

There are no `Snapshot` records: a state of the world says nothing of what events did before (doors, chapters, broken things), so a recording plays from its
start and cannot be searched, only played faster. Playing takes the place of the network under the same loop as a live game (`ClientLink`): a recorded tick is a tick of the
game, and what the host said before it is heard before it, at any frame rate. So the played game goes through the code of the build that plays it,
which is what a fault is looked for with. A recording of another network version or with other mods is refused with a sentence.

### What a recording gives away (privacy)

It is meant to be attached to a public issue, so: it holds the **names** of the players, what was written in the **chat**, the level and the mods' hash, and
everything the recorded player did. It holds no address, no password and no reason text of the connection, and nothing of the machine but the build's
version. Nothing sends it anywhere; the option's own hint says that names and chat are in it.

## Not covered (follow-up T08-025d)

The host's own game (it hears nothing from anybody; its guests can record), searching in a recording, a free camera while watching, a way
to hand a file over from a phone, and state hashes.
