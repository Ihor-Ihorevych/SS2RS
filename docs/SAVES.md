# Save files

## Saved games (T10-045)

What the player saves (F6, F9, the menus, the autosave as a level starts; [Playing](PLAYING.md)) is `ss2_game::save_game`, not the `ss2_sim::save` below: much of a level's state is not in entity properties (puppet runtimes, scripts, doors, spawners, projectiles, the player), so it is the session's own types, serialized with serde.

- A file is `SS2RSAVE`, then a gzip stream (its checksum catches damage) of MessagePack with field names: the level, the weapons and ammunition, and `PlaySession::save_state`.
- A load starts the level as usual and lays the state over it (`PlaySession::load_state`). What the level and the game's data give (the scene, the difficulty table, the camera parameters, the class constructors) is not in the file. Every field of `PlaySession` is listed as saved or kept in `play_save.rs`; a new field does not compile until it is in one of the lists. **A new type in the state derives `Serialize` and `Deserialize`.**
- **A field added later does not make older saves refused.** A field a file lacks takes a default: a `PlaySession` field keeps the value the freshly made session has; a field of a saved struct takes its `Default` (the struct says `#[serde(default)]`, so **a new saved struct derives or implements `Default` and says `#[serde(default)]`**). The test `a_save_without_a_field_still_loads` (`save_game_tests.rs`) takes every field of every struct in a saved test session away, one at a time, and fails naming the way to the field that is not tolerated. What it leaves out is listed there with the reason: the table of entity classes (a save with other classes is refused by its hash) and a few fields that have nothing to fall back on. A field renamed or retyped, a changed enum, or other entity classes still make a save refused (there is no migration).
- Not kept: what is only drawn or heard at the moment (particles of the fight, sounds in flight, HUD lines, the sniper zoom, a mark where a shot hit). The pieces of broken models are kept, and a one-shot level effect that had played out stays over.
- The header (`SaveInfo`) holds the level's id and name and, since T10-093, the name the player typed in the "Enter name" popup of a new save (empty for the quick save, the autosave and saves of older builds, which the lists then name by their file). The lists show that name.
- The save and load lists (T10-033) read only the header of each file (`SaveInfo::read`: the first value of the packed stream), so a list of many saves does not unpack their states. A save's date is the file's modification time.
- **Writing a save cannot lose the one before it** (T08-022b). `SaveGame::write` writes a file beside the save, flushes it to the disk and only then renames it over the save; a failure (a full disk) removes the half-written file and leaves the save. The save that was there is kept as `<name>.bak`, unless it is damaged: then the older backup stays.
- **A damaged save is loaded from its backup** (`SaveGame::read_or_backup`) and the player is told. Damage is a wrong magic, a stream that is cut off or a wrong checksum. A whole file this build cannot read is a save of another build: it is refused with that reason, before the game being played is given up, and its backup is not taken for it. A file that is not there has no backup either (the campaign's end removes the automatic save with its backup).
- The lists show a file they cannot read as its backup, or as "Damaged save"; it keeps its number, so a new save never lands on it.
- The automatic save is written on a thread (`ss2-app`'s `save_writer`); what goes wrong there is shown on the HUD of the level being played. The app waits for that thread before it ends. A "Continue" that fails opens the load list with the reason.
- The test `save_round_trip_tests` (needs the game data) saves in a fight on `1_1_jungle`, loads into a second app, compares the whole state byte for byte, and again after both have played on and after a return to the chapter's start.

## The entity format of `ss2_sim::save`

`ss2_sim::save` (T08-022) writes the entities of a world as bytes and reads them back, in **a format of our own** (nothing from the original's saves). It works on any
`World` (`docs/rfcs/0009-sim-contract.md`): `save(&world, &header)` gives the bytes, `load(&bytes, &mut empty_world, &limits)` builds them into an empty world, and `parse` / `restore` do
the two halves separately.

## What is saved

- the **persistent properties** (`PropertyDesc::persistent`) of every entity, and its class and **parent**;
- a header: the **tick**, the random **seed**, the number of **players** (a co-op save says how many) and up to 16 **notes** (the level, the difficulty, a title for the save list; each key and value at most 256 bytes).

What is **not** saved comes back as its default: properties that are not marked persistent, the world's change and lifecycle records, the event queue, and **anything the game's behaviour keeps outside the
properties of an entity**. That last point is a rule for the code that is not written yet: **a system's private state must live in properties to survive a save**.

## The checks

[`parse`] reads the file and builds nothing until every check has passed: the magic, the **format version**, a **CRC-32 of every byte** (one flipped bit anywhere is caught: a test flips each byte of a file in turn),
the **schema hash** of the class registry (`ClassRegistry::schema_hash`: a save made with other classes or other property layouts is refused, not misread), every class id, every value (a boolean that is neither 0 nor 1, text that is not UTF-8),
entities in strictly ascending slot order, **parents that must be saved entities with the saved generation** (a stale handle does not become whatever entity now uses the slot), **no parent cycles**, and no bytes after the last entity.
**Limits** stop a damaged or hostile file from making the reader allocate: entities (default about a million), the longest text (64 KiB), the file (256 MiB), and an entity count that the file is too short to hold is refused
before anything is reserved (a test claims a billion entities in a tiny file).

## Loading

`restore` needs an **empty** world (otherwise `WorldNotEmpty` and nothing changes) whose registry has the save's schema hash. It spawns the entities in saved order, parents them, then sets their values.
**Entities get new handles**; the saved handles are only used to rebuild references: an entity-valued property is mapped to the new handle, and one that pointed at an entity that was not saved (or at a stale handle) comes back as the
**null entity and is counted** in `Restored::dangling_refs`. The world's lifecycle records hold the spawns afterwards; drain them if they are not wanted. A world that loads and is saved again gives the same bytes as the next load
(handles are compacted from slot 0), and **two worlds built by the same calls give the same bytes** (entities are written by slot index; floats are stored as their exact bits, so `-0.0` and NaN survive).

## The layout

All integers little endian: `"SS2S"`, format version `u16` (1), schema hash `u64`, tick `u64`, seed `u64`, players `u8`, notes (`u8` count, then pairs of `u32` length and UTF-8), entity count `u32`, then for each entity its index `u32`,
generation `u32`, class `u16`, parent `u64` (all ones for none) and its persistent property values in slot order (bool 1 byte, `i32`/`u32`/`f32` 4, vector 12, text `u32` length and UTF-8, entity `u64`), and the CRC-32 of everything before it.
There is no compression, no encryption and no thumbnail.

## What a save is worth across builds

**Every change to the classes (a property added, renamed, retyped, reordered, its replication changed) changes the schema hash, and an older save is then refused.** There is no migration. That is deliberate for now (a
refused save is better than a misread one), and it means saves are good only for the build that made them until a migration story exists. The hash also covers wire details a save does not need (replication mode, quantization),
so it can be stricter than necessary.

## How it was tested

Nineteen tests, a fuzz target and mutation checks. The tests: a world with gaps, a hierarchy, references, Unicode text, NaN, infinity and `-0.0` survives a round trip (every persistent property bit for bit, every parent, every reference
remapped; unsaved properties come back as defaults); saving is deterministic and loading compacts handles; stale and null references; an empty world; 5,000 entities; **every prefix of a file is refused, and every byte flipped is refused**;
another version; another schema (in `parse` and in `restore`); each limit at its boundary; checksum-correct damage (an unknown class, a parent that does not exist, a repeated or null index, trailing bytes, text that is not UTF-8, a boolean of 7);
hand-made files for cycles, stale generations and unordered entities; a world that is not empty; headers that cannot be written. **Seventeen deliberate breakages each fail a test** (checksum ignored, schema ignored in either place, the entity and
file and text limits off by one, no check of the count against the file size, order, null and stale-generation checks removed, a non-empty world accepted, dangling references not counted, the checksum over the wrong bytes, notes not written, the notes limit
off by one, the CRC polynomial). Five of them survived my first tests (order, the text limit, a stale parent generation, and two that were really one redundant check, which I removed), so I added the hand-made-file and text-limit tests.
The fuzz target `save_parse` (see `docs/FUZZING.md`) reads raw bytes and a scripted world that is saved, damaged and **re-sealed with a correct checksum** (otherwise the checksum hides every other check), and checks that what reads
restores, saves and reads again. I ran it for **60 seconds, 30,627 runs, no finding**; that is a smoke test, not coverage, and it has not run in CI.

## Not covered (follow-up T08-022c)

- **Co-op** (T08-022c): only the host saves, loads and restarts; a client is told so, and writes no automatic save. The host may save whenever it is alive itself. A save holds what every other player carries (`SaveInfo::team`: weapons, ammunition, health and armour, by the name the player goes by), those who have left included (the last 16). A player who sits down under a name that is in the list gets it, whichever seat it is; anybody else starts with what the chapter gives. The same list goes with the team into the next level and gives a player who lost the connection his weapons back. The players of a save who are not there leave no body in the world and do not count for the enemies' strength. **Chosen:** the name is all that tells players apart, so two players of one name get the two entries in no particular order. Not saved for the others: where they stood (they start at the chapter), score, kills and lives.
- **Writing the file safely** and a **save list**: done for the saved games of the player (`ss2_game::save_game`, above); nothing writes `ss2_sim::save` bytes to a file yet.
- **Co-op transfer**: sending a host's save to joining clients (it is the join-in-progress snapshot, T08-013, that carries a running game; a save is for resuming later).
- **Migration** between builds (above), **compression**, **thumbnails**, and **save games of the original** (not planned; they are not our format).
- **Speed and size** are not measured: a 5,000-entity round trip is inside a test that runs in well under a second, and that is all I know.
- **The real world implementation** (T08-002): the module is written against the `World` trait and tested only with `SimpleWorld`.
