# Campaign flow: levels, level change, carry-over, unlocks and saves

How a campaign moves from level to level, and where each part lives in the game (T09-025, T09-025b, T09-069). An earlier model of this (a transition state machine, a co-op exit gate with ghosting, unlock rules and a campaign note, about 6,000 lines that nothing called) was **removed under T09-069**; this page says what took its place.

| Part | Where it is |
|---|---|
| The list of levels and their order | `ss2-app`'s `Levels` picker over `ss2_vfs::levels::discover_levels`: the 42 levels whose `.nfo` says `SINGLE; COOP;`, ordered by the `N_M` numbering of the ids. |
| The next level | The chapter's own link (`CChapterInfoEntity`, the record's member `"4"`): `PlaySession::level_exit`, `entities::level_id_from_next_level_path`. All 41 links match the numbering (`ss2-game/tests/next_level_links.rs`, data-gated). |
| The level change | `ss2-app` (`App::advance`): the statistics first, then the outro movie, the load and the intro, `leave_level`/`level_over`. The campaign's end is the end sequence (T09-020g). |
| Co-op | The host decides, as the original does: the chapter's trigger changes the world on the host (`mechanism-classes-world-info.md`, `OnTrigger`), and every client follows (`coop_level_change_tests.rs`, T08-058). The original has **no** "everyone at the exit" rule and no ghosting, so there is none here. |
| What a player carries | `campaign::PlayerCarry` (health, armor, weapons, ammo, items), raised to the next chapter's start inventory where lower (`merged_with_floor`, `docs/re/chapter-restore-players.md` section 2). |
| The difficulty | `ss2_game::difficulty`; part of the game and of a save (`SaveInfo::difficulty`, T09-583). |
| Finished levels | Recorded with the profile's saves (`level_records.rs`, T10-155): playing time and score, from which a save's two totals are worked out. |
| Saves | `ss2_game::save_game` (`docs/SAVES.md`): the level id, the difficulty, the carry of every player, the progress and the whole state. Nothing else needs to be kept. |
| Unlocks | **None, on purpose.** Every level can be chosen from the list (the original shows all levels when its level-list variable is at 2, and otherwise only the ones the profile has reached; which of these is the default was not established). The cheats are gated by `sv_cheats`. See "Left". |

## Measured on the real install

**Measured on the real install** (`SS2_DATA_DIR`, base game with all patches): 58 `LEVEL` `.nfo` files under `content/serioussam2/levels`, of which **42** say `SINGLE; COOP;` (they make the list) and 16 are deathmatch levels (left out); **7 episodes** (`01_mdigbo` 8 levels, `02_magnor` 6, `03_chifang` 5, `04_kleer` 4, `05_ellenier` 7, `06_kronor` 5, `07_sirius` 7); the numbering runs `1_1` to `7_7` without a gap, first `1_1_jungle`, last `7_7_mental`; the list **validates** and `main_path()` has all 42. Movies named: **7 episode movies** (exactly the first level of each episode), **42 intro movies** (every level) and **39 outro movies** (no outro on `6_1_compound`, whose `.nfo` has no `OUTRO_MOVIE` key, nor on `7_3_arenas_desertstadium` and `7_4_arenas_junglestadium`, whose key is empty): **88**, and every one of them exists in the install (the test checks each through the VFS). `cutscenes.md` counts 94 movie references and `misc-types.md` 47 `OUTRO_MOVIE` keys over all `.nfo` files; I count 88 and 39 non-empty outro movies in the campaign levels, and did not look for the difference (the other files, such as mod `.nfo`, are outside this list). The second data test walks the whole campaign of the real list through the state machine (all 42 levels, one player, exit 0 each time): 88 movies play in the order episode, intro, outro, intro, ..., the first two being `EPISODE_1.ogv` and `1_1_INTRO.ogv` and the last `7_7_OUTRO.ogv`, the campaign ends `Finished`, all 42 levels are unlocked and the final note round-trips. The data in the retail install has **no branching**: the real list has only main exits.

## Left

- **Locking levels until they are reached** is a decision, not work: the original's single player list keeps a level locked until the profile has played the one before it (`docs/re/menu-classes-play.md`, `chapter-restore-players.md` section 5b), unless its `.nfo` says `LOCKED=no`. Ours shows all, as 0.1.0 and 0.1.1 did. If it is wanted, the record to build it on is `level_records.rs`.
- **No real unlock rules from the data.** The retail data has an unlock-key screen (`SMSEnterUnlockKey`, a demo's) and a cheats screen, and no rule for what unlocks what.

## Rides, turrets and flying craft in the levels (T07-022)

Counted over the worlds of the retail install (campaign and multiplayer). "Placed" is a live puppet at the level's
start; "other" is every other record that names the parameter file, in the main the templates of spawners, so it is
not a count of how many appear in play. Level names are the short ids.

### With a seat (21 of the 22 parameter files that declare one; `albinowithchick` is in no level)

Every one of the 21 is read by `ss2_game::rides` as a turret, a ground ride or an aircraft.

| File | Placed / other | Kind | Player | Levels |
|---|---|---|---|---|
| `turret_machinegun` | 2 / 2 | turret | sits | 1_4, 1_6 |
| `turret_plasma` | 5 / 11 | turret | sits | 1_7, 2_3, 2_4, 6_1, 6_2, 7_1, 7_6 |
| `turret_cannon` | 0 / 2 | turret | sits | 5_1 |
| `turret_crossbow` | 0 / 1 | turret | sits | 5_7 |
| `kwongo_machinegun` | 5 / 0 | turret | sits | 1_8 |
| `turret_machinegun_ctf` | 0 / 1 | turret | sits | dm_cockaleekie |
| `dino_s`, `dino_m` | 0 / 1 each | ground | sits | 1_1 |
| `hoverfighter` (and `_slowrate`, `_pyramidfight`) | 0 / 25 | ground | sits | 1_4, 5_1, 5_2, 6_1, 6_2, 7_6, 7_7 |
| `hoversaucer` | 0 / 8 | ground | sits | 1_7, 3_4 |
| `rollingball_player` | 0 / 6 | ground | sits | 1_4, 7_4 |
| `playerhelicopter` | 0 / 4 | aircraft, flown | sits | 6_5 |
| `airfighter_rockets` | 0 / 3 | aircraft, flown | sits | 7_1 |
| `simba_bomber` | 0 / 4 | aircraft | enemy's seat | 1_2, 1_4 |
| `robotfloater` | 0 / 25 | aircraft | enemy's seat | 7_1, 7_2, 7_3, 7_5, 7_6 |
| `albino` | 0 / 45 | ground | enemy's seat | 1_3 and 11 more |
| `rhino`, `lizard`, `harpy` | 0 / 108 | ground | enemy's seat | many |

### Without a seat (enemies, traffic, machines)

* **Turrets with their own brain:** `autoturret_cannon`, `_plasma`, `_plasmalaser`, `_rocket` (spawned only),
  `shooter_mask` (11 placed, 1_7), `spawnermask` (1 placed, 1_5), `kwongocatapult` (4 placed, 1_8),
  `turret_cannondm` (1 placed, dm_yodeller). Each file gives a shooting attack to the engine.
* **Aircraft and flying enemies:** `helicopter` (94 records), `fighter01_mental` and `fighter02_mental` (with their
  pyramid variants), `dropship_mental`, `witch_flying`, `kungfumaster`, `levitator_air`, `fly`, the four
  `sirius_car05_*` flying cars (traffic, `7_1` and `7_2`). `levitator` is a hovercraft, `rollingball` the enemy ball.
  The aircraft and hovercraft files tried (`helicopter`, both fighters, `dropship_mental`, both levitators,
  `kungfumaster`, `witch_flying`, `fly`, a flying car) give `enemy_attacks::resolve_one` no attack profile of their own
  (neither a legged puppet nor a turret), so that profile is the shared stand-in; their attack tables are read.

### What this says about our code

Every seated file is one the engine reads as a ride. The player's rides were made under
T09-162, T09-168, T09-169, T09-225 and their follow-ups; what is left of them is in those rows (T09-247: the flown
craft's body). This list was made from the parameter files: it did not play the levels, so it does not show that each
placement behaves well in its level.
