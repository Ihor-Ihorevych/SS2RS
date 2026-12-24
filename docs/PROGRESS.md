# Roadmap progress report

`cargo xtask progress` prints how far the roadmap is: for each track (T00 to T13) the tasks **done**, **claimed** and **open** among the work scheduled now, the same for `PHASE 2` (Android and the rest, not before milestone M8), and the **follow-up tasks** still open. `cargo xtask progress --json` prints the same numbers as one JSON object for other tools (the net-tool of T11-010 plans to feed it, see T11-010b).

It reads the task lines of `docs/roadmap/T*.md` with the same parser as `cargo xtask roadmap-sync`, in the working tree, so it needs no network and no clock, and the same files always give the same report. Nothing is written to the repository: the numbers go stale the moment a PR merges, so the page is generated when you ask, not committed.

## What the numbers mean

- A task ticked `[x]` is **done**, `[~]` is **claimed**, `[ ]` is **open**. Tasks marked `PHASE 2` are counted on their own.
- **Follow-ups are the part of this report to read first.** A task is often ticked with a narrower scope than its title (the device-free logic is done, the GPU or the wiring is left), and the left-over part becomes a follow-up task: an ID with a letter after the number, such as `T04-016b`. Those count as open. At the time of writing about one open task in six scheduled now is a follow-up, which is what "45 % done" does not show.
- It counts **roadmap lines, not work**: an `S` task weighs the same as an `XL` one, and a task ticked with a narrow scope counts as done.
- The roadmap counts say nothing about the game. The section **The game** does, from `docs/progress-game.tsv`; see below.

A snapshot, from the day this was written: 205 of 452 tasks scheduled now were done (45 %), 46 open ones were follow-ups, and none of the 29 `PHASE 2` tasks were done. Run the command for today's numbers.

## How it was tested

Eleven unit tests: counting per track and per phase on a sample roadmap, follow-ups counted only while open and scheduled now (and across tracks: the total is the sum, not the largest), totals and the rounded-down percentage (no division by zero), the ID helpers, an empty roadmap, the Markdown (summary line and one row per track compared as exact text), the 20-cell bar's rounding at its edges, the JSON compared as exact text with a balance check, and one test over the **real roadmap** (every task is in exactly one bucket, no task ID appears twice, all tracks are there). **Fourteen deliberate breakages** (ticks inverted, the percentage denominator and rounding, the follow-up rules, the sums, the bar, the empty guard): thirteen failed a test, one of them only after I added a test (the sum of follow-ups across tracks needed a sample with follow-ups in two tracks); one is equivalent (treating any letter as a follow-up marker where only lowercase ones occur) and was left. A few mutation scripts first did not apply because rustfmt had reflowed the lines and were redone.

## The game part

`docs/progress-game.tsv` holds one row per measurement, oldest first: the date and then counts only (file types with a reader and those where every file loads, files and those that load, levels and those that load, entity classes of the levels and those the game registers, entity records and those of a registered class, weapons and those that work, enemies and those with every attack resolved). Add a row with `asset-export numbers --install DIR --date YYYY-MM-DD` (`docs/ASSET_EXPORT.md`) on an install; CI has no game data and only reads the file. `cargo xtask progress` shows the last row and the one before it, `--json` adds a `game` member (`null` without the file). A damaged file is an error. CI writes the report to the run summary; nothing is posted on pull requests.

Weapons and enemies (`ss2_game::census::implemented`, the retail game's parameter files only):

- **Weapons:** the `<name>Weapon.ep` files, without the circular saw's thrown blades. One works when the engine takes it up (its timing and first-person model load) and fires it (`weapon_fire::fire_kind` knows how and the shot's single-player data loads). It does not say that the weapon looks, sounds or hurts as in the original.
- **Enemies:** the parameter files of `Databases/Puppets/{Enemies,Bosses,Turrets,BossTurrets}` whose puppet attack record has something to hit with (variants of one enemy count each). One counts when every attack listed is read: named, a melee blast with its damage, every blast of a shooting process with bullets or a projectile that loads; a list of attacks the engine does not read counts against it. It does not say that the behaviour orders the attack, or that it plays as in the original. The two that did not count on 2026-12-24 (the transformer boss and the spawner mask turret) each list a shooting process with no blast at all.

"Registered" is not "implemented": a class the game registers can still lack behaviour. The other way round, a class that is not registered is not necessarily missing from the game: another pass of the level load may read its records (path markers, tactics and macro scripts are read that way), so the share of registered records understates what works.

## Not covered

A weighted measure by task size, a history of the roadmap numbers (the game numbers keep theirs as rows), a page on the documentation site. A CI step that comments the report on each pull request was left out on purpose (a bot comment on each push is noise and needs a token with write rights): CI writes it to the run summary.
