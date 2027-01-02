# Save files

## Saved games (T10-045)

What the player saves (F6, F9, the menus, the autosave as a level starts, the save as a phone's app goes to the background; [Playing](PLAYING.md)) is `ss2_game::save_game`, not the `ss2_sim::save` below: much of a level's state is not in entity properties (puppet runtimes, scripts, doors, spawners, projectiles, the player), so it is the session's own types, serialized with serde.

- A file is `SS2RSAVE`, then a gzip stream (its checksum catches damage) of MessagePack with field names: the level, the weapons and ammunition, and `PlaySession::save_state`.
- A load starts the level as usual and lays the state over it (`PlaySession::load_state`). What the level and the game's data give (the scene, the difficulty table, the camera parameters, the class constructors) is not in the file. Every field of `PlaySession` is listed as saved or kept in `play_save.rs`; a new field does not compile until it is in one of the lists. **A new type in the state derives `Serialize` and `Deserialize`.**
- **A field added later does not make older saves refused.** A field a file lacks takes a default: a `PlaySession` field keeps the value the freshly made session has; a field of a saved struct takes its `Default` (the struct says `#[serde(default)]`, so **a new saved struct derives or implements `Default` and says `#[serde(default)]`**). The test `a_save_without_a_field_still_loads` (`save_game_tests.rs`) takes every field of every struct in a saved test session away, one at a time, and fails naming the way to the field that is not tolerated. What it leaves out is listed there with the reason: the table of entity classes (a save with other classes is refused by its hash) and a few fields that have nothing to fall back on. A field renamed or retyped, a changed enum, or other entity classes still make a save refused (there is no migration).
- **A save across builds (T08-022c).** The next section says what survives an update of the game, what is refused and how a developer keeps it so.
- Not kept: what is only drawn or heard at the moment (particles of the fight, sounds in flight, the pickup and damage lines of the HUD, the sniper zoom, a mark where a shot hit). **The lines of a conversation are kept** (T09-875, `SaveInfo::spoken`, `said_lines.rs`): the line that was on and those waiting are said again after a load, the one that was on from its beginning (a stand-in: not from where its voice had come to). The pieces of broken models are kept, and a one-shot level effect that had played out stays over.
- The header (`SaveInfo`) holds the level's id and name and, since T10-093, the name the player typed in the "Enter name" popup of a new save (empty for the quick save, the autosave and saves of older builds, which the lists then name by their file). The lists show that name.
- The save and load lists (T10-033) read only the header of each file (`SaveInfo::read`: the first value of the packed stream), so a list of many saves does not unpack their states. A save's date is the file's modification time.
- **Writing a save cannot lose the one before it** (T08-022b). `SaveGame::write` writes a file beside the save, flushes it to the disk and only then renames it over the save; a failure (a full disk) removes the half-written file and leaves the save. The save that was there is kept as `<name>.bak`, unless it is damaged: then the older backup stays.
- **A damaged save is loaded from its backup** (`SaveGame::read_or_backup`) and the player is told. Damage is a wrong magic, a stream that is cut off or a wrong checksum. A whole file this build cannot read is a save of another build: it is refused with that reason, before the game being played is given up, and its backup is not taken for it. A file that is not there has no backup either (the campaign's end removes the automatic save with its backup).
- The lists show a file they cannot read as its backup, or as "Damaged save"; it keeps its number, so a new save never lands on it.
- The automatic save and F6 are written on a thread (`ss2-app`'s `save_writer`); what goes wrong there is shown on the HUD of the level being played. The app waits for that thread before it ends, and a load, a list of the saves, "Continue" and the end of the campaign wait for it first. A "Continue" that fails opens the load list with the reason.
- **What the frame pays for a save (T08-022c).** The frame takes a copy of the state (`PlaySession::freeze_state`, a `FrozenState`: clones of the same fields that are saved, `Send`) and the thread encodes it (`SaveDraft::finish`), packs it and writes the file; the bytes are those `save_state` gives (a test compares them). Measured in a release build on three real levels after 300 frames of play (one run of seven saves each, a fast PC, the machine in use): the encoding on the frame took 4.9 to 6.5 ms on `1_1_jungle` (3.7 MB of state) and `1_2_approachingvillage` (3.3 MB) and 8.7 to 12.3 ms on `1_5_city_suburbs` (5.5 MB); the copy took 0.8 to 0.9 ms, 0.8 to 1.1 ms and 1.2 to 1.8 ms. That is about a fifth to a sixth of the time. Not counted: the copy is dropped on the thread; the thread's own encoding takes the same time as before, off the frame. The saves of the menus (a named save from the list) still encode on the frame, since the player waits there anyway.
- **Which file a game writes, and what "Continue" offers (T09-912).** The automatic save as a level starts, and where a level was left for the next, is `autosave.ss2save`; the one written as the player leaves (a phone going to the background, since T09-912 the window of a PC being closed, and since T03-174 a program ended from outside: its terminal closed, Ctrl+C, `kill`; not the console window of Windows, whose closing ends the program at once) is `left_off.ss2save`. A level picked from "Custom Level" writes **no** automatic save (it would take the campaign's place), and what it writes as the player leaves is `custom_left_off.ss2save` (T09-920; "CUSTOM LEVEL: WHERE YOU LEFT OFF" in the load list); the header says of every save of a game played alone whether it is of a custom level, so a loaded one stays one and never writes over the campaign's; "New Game" over an automatic save asks before it starts. A co-op host's game writes `coop_autosave.ss2save`, `coop_left_off.ss2save` and (F6, T09-952) `coop_quicksave.ss2save` instead, which "Continue" does not offer (the load list shows them as "CO-OP AUTOSAVE", "CO-OP: WHERE YOU LEFT OFF" and "CO-OP QUICK SAVE"; F9 in a hosted game reads the last, or the single player's while there is none, and a save of a team loads for one player too: the others' seats are kept for when they join). The end of a campaign removes the automatic saves **of the game that was played** and writes `campaign_end.txt` (the id of the level the end came in; its date is the end's): "Continue" then does not offer a save of that level made before the end, and goes to the next newest save, or is not offered at all. The player's own saves (F6, the lists) are never removed. "Continue" is the newest save, by the file's date, whose header reads (or whose backup does); if its game then fails to load, the next newest is tried, and the player is told only when none loads.
- The test `save_round_trip_tests` (needs the game data) saves in a fight on `1_1_jungle`, loads into a second app, compares the whole state byte for byte, and again after both have played on and after a return to the chapter's start.

## A save and an update of the game (T08-022c)

Betas come often, and a player's saves have to live through them. This is what holds, and what a developer owes it.

**What is versioned.** Before T08-022c nothing in a saved game was: the only check was the hash of the entity classes (`StateError::Schema`). Now the header (`SaveInfo`) holds `format` (the layout, `FORMAT` in `save_game.rs`) and `build` (the version of the game that wrote it). A file of a build before the stamp has `format` 0 and no `build`. Not in a save file at all, but versioned: `settings.toml` (a `version` and a migration per step, `ss2_core::settings`). Not versioned, and read key by key so that a missing or unknown key does no harm: `options.toml`, `profiles.toml`, `level_records.toml` (the profile's progress). A file of those that cannot be parsed is read as empty (the defaults), and the next write replaces it.

A co-op save is the same file (the host writes it; the other players' weapons, ammunition, health and armour are in `SaveInfo::team`, their score, kills and lives in the state's `seats`), so everything here holds for it, and an older save without those parts loads with the other players starting at the chapter.

**The encoding** is MessagePack with field names (`rmp_serde::to_vec_named`), so a file says what each value is:

| change to a saved type | what a load does |
| --- | --- |
| a field added | the file lacks it: a `PlaySession` field keeps the fresh session's value, any other takes the struct's `Default` (`#[serde(default)]` on the struct). **Loads.** |
| a field removed | the file has one the type does not know: it is ignored, and what it held is lost. **Loads, loses data**: the test of the fixture (below) names it. |
| a field renamed | the same as removed plus added: the old value is lost. Caught by the fixture; `#[serde(alias = "old")]` keeps it. |
| a field reordered | no effect (a struct is a map by name). |
| a field retyped | a decode error: **refused**. |
| an enum variant added | loads (older files do not use it). A file of a newer build that uses it is refused. |
| an enum variant removed or renamed | a file that uses it is **refused** (a variant is written by its name). |
| a tuple, tuple struct or fixed array changed in length or order | positional, with no names: the length is checked, the order is not. **Never reorder or insert into one** that is saved; add a field to a named struct instead. |
| the entity classes (the table in `ss2_sim`, hashed as `schema`) changed | **refused** (`StateError::Schema`), whatever else is the same. |
| a map | an entry is found by its key (a number, an id or text), never by its place, so the order of entries is no matter. |

**What a load says.** A refusal is one plain sentence in the menu (the load list, "Continue" and F9), the file stays on the disk exactly as it was, no level is started and the game being played is not given up:

- "this save was made by a newer version of the game": `format` is above this build's `FORMAT`, or a state does not read and `build` is a later version. Nothing of it is read.
- "this save was made by an older version of the game that can no longer be read": `format` is below `OLDEST_FORMAT`, or a state does not read and `build` is an earlier version (or missing).
- "this save cannot be read by this version of the game": the same layout and version, yet it does not read. That is a bug of ours (the fixture below should have found it), or a file that is not a save.

A newer build's save that only added things loads in an older build and the added things are ignored; saving again from that game writes the older layout. The backup is not taken for any of these: the backup is for damage (a cut-off file, a bad checksum, a wrong magic).

**The level and the mods.** A save holds the level's id and the state of every entity; the level's own data (geometry, the class constructors, the sounds) is read from the game's files when it is loaded, as for a new game. A level whose id is gone (a mod that is not installed) cannot be loaded: the load fails as any level that cannot be found does and the game being played stays. A level that was changed by the player's own files loads and lays the saved entities over the new geometry; that is not checked. The ids of the mods a save was made with are in the header, and a load with other mods says so on the HUD (T13-001b). Level data is not compared with the level the save was made in: **a stand-in** (the original has no such check either).

**A damaged file, a full disk, a read-only folder.** Written beside the save, flushed and renamed (T08-022b); a failure leaves the save before it and no half file, and says why on the HUD ("the disk is full", "the system denied access to the save file", "the save folder is read-only"). A cut-off or flipped file is read from its backup, and the player is told. The tests: `a_disk_that_fills_up_leaves_the_last_save_and_its_backup`, `a_save_that_cannot_be_written_leaves_the_one_before_it_and_no_half_file`, `a_save_file_that_may_not_be_changed_keeps_its_content_whatever_the_system_does`, `a_damaged_save_is_read_from_its_backup_and_does_not_replace_it` (`save_game_tests.rs`).

- **What a save leaves out is named** (T09-875). A field of `PlaySession` is saved, or kept in `play_save.rs` with the reason (a new field does not compile otherwise); a member deeper in the state that the encoder skips (`#[serde(skip)]`, also `skip_deserializing`, but not `skip_serializing_if`, which saves it while it is not its default) has to be listed with its reason in `save_left_out_tests.rs`, or the test `every_member_a_save_skips_is_named_with_its_reason` fails. The audit that compares a save with the game it came from in every level is in `SCENARIOS.md`.

### When you change a saved type

1. **Add, do not change.** A new field of a saved struct: give the struct `#[serde(default)]` and the field a sensible `Default`. The test `a_save_without_a_field_still_loads` fails if you forgot.
2. **A rename** needs `#[serde(alias = "the old name")]` on the new name. **A removal** loses what players had: say so in the PR, and if it matters keep the field (`#[serde(default, skip_serializing)]`).
3. **A change nothing can read** (a retype, a removed variant, a changed meaning): raise `FORMAT` in `save_game.rs` by one, and `OLDEST_FORMAT` to the same number if older saves cannot be kept (they are then refused as "older version"). Write in the PR what a player's save does.
4. **The committed saves** `testdata/saves/test_room_*.ss2save` are of the synthetic test room, made by our own code (no game content): one of 2026-12-24 and one of each released version. The test `an_earlier_build_s_save_of_a_synthetic_level_still_loads` loads each, and checks that every named place in it is still written by this build. If it fails, you changed the format by accident: step 1 or 2. If you did mean it, step 3. **Never make a committed save again**: it stands for the files players have.
5. **The list of saved types** `testdata/saves/types.txt` (T08-129) has every field and variant of every type a save can hold, as the released versions had them; the test room has no enemies, items or doors, so the committed saves alone would not notice a change there. The test `everything_a_released_game_saved_can_still_be_read` reads the sources and names each one that is gone or has another type. A change that old saves survive goes into `CHANGED` in `save_types_tests.rs` with the reason. What is new since the last release is free to change.
6. **A change to the entity classes** (a class or property added, renamed or retyped in `ss2_sim`'s registry) makes every older save refused. That needs the same care as step 3.
7. A type that is new in the state derives `Serialize` and `Deserialize`, and is `Clone` (the frame hands a copy to the save thread, below).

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
- **Migration** between builds: a save that cannot be read is refused with a plain sentence (above, T08-022c); nothing converts an old layout. **Compression**, **thumbnails**, and **save games of the original** (not planned; they are not our format).
- **Speed and size** of `ss2_sim::save` are not measured: a 5,000-entity round trip is inside a test that runs in well under a second, and that is all I know. (The saved game of the player is measured, above.)
- **The real world implementation** (T08-002): the module is written against the `World` trait and tested only with `SimpleWorld`.
