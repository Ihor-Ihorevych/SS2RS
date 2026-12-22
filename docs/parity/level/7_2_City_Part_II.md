# Parity checklist: LEVEL 7_2_City_Part_II

- Level file (file name only): `7_2_City_Part_II.wld`
- Install (store, version, `Patch_*` file names): Steam, 2.224.00:747079; Patch_02_068, 02_080 (six), 02_090_593613, 02_100_800000
- SS2RS commit: `96649f41`
- Task completed by this PR: none; a first, partial checklist asked for by the owner
- Evidence file: `docs/parity/level/7_2_City_Part_II.csv`

The original's side is `Demo_0003`, one of the three recordings the game ships with: 36.6 s from the level's
last third. It was compared with `ss2-app --demo-compare`, which puts our player on the recorded path and never fires.
The tolerances of the path (L1a, L1b) and of the pace (L4a) were
chosen before measuring; the same 0.10 s was applied to L4b to L4d and L6a afterwards, where the largest
difference is 0.02 s. One recording is one
repeat: nothing here says anything about the rest of the level.

| ID | Item | What to compare | Source of truth | Result | Evidence rows | Notes |
|---|---|---|---|---|---|---|
| L1 | Geometry and collision | Walk the route: walls, ledges, stairs, falls; where the player stops | `docs/re/wld-geometry.md`, `docs/re/wld-physics.md` | not checked | L1a, L1b, L1c | The replay sets the player on the recorded path at every step, so it cannot show where he would stop. The floor is at the same height all along the path. L1a is over its tolerance: about one step of running, sideways only, so it is likely the replay's own delay and not the collision; that was not proved |
| L2 | Lighting | Light positions, colours and falloff at fixed camera spots | `docs/re/wld-lighting.md` | not checked | | No pictures of the original were taken |
| L3 | Triggers and scripted events | Each trigger fires once, at the same place, with the same result | `docs/re/wld-macro.md`, `docs/re/wld-entities.md` | not checked | | A demo does not record triggers |
| L4 (kamikaze, rhino) | Spawns and counts | When these two spawners make their enemies | measured on the original | match | L4a to L4d | The order of the kamikazes' places differs between any two games: this formation is shuffled by a random table that the original makes anew at every start |
| L4 (all others) | Spawns and counts | Enemies and items created per spawner and per trigger | `docs/re/wld-entities.md` (Spawners), `docs/re/ai.md` | not checked | | Tanks and flying cars appear at other times than in the recording. What was killed before the recording began is not known, and the tanks come after kills, so this proves neither a match nor a difference (T09-110) |
| L5 | Secrets | Number and location of secrets; how each is found | `docs/re/wld-entities.md` (`CSecretEntity`) | not checked | | None is found in the recording |
| L6 (one armour item) | Pickups | When it is taken and what it gives | measured on the original | match | L6a, L6b | |
| L6 (all others) | Pickups | Pickup kinds and placement; amount given (measured) | `docs/re/player-rules.md` (Pickups) | not checked | | The recorded player took nothing else that shows in health or armour |
| L7 | Music and sound | Track changes and event sounds at the same triggers | `docs/re/audio.md` | not checked | | The comparison has no sound |
| L8 | Performance | Frame time and load time on the reference PC for this level | `docs/PERF_BUDGETS.md` | not checked | | No reference PC is chosen yet |

Sign-off
- Author: not signed; measured by an agent for @Alrighter, 2026-12-22
- Second person (required when any item is P0): not needed, no P0 item
