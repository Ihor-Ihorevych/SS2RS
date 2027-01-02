# Mod loading (`ss2_vfs`, T13-001)

How SS2RS finds the mods of an install, puts them in a load order, mounts them on the file system stack and reports which
mod overrides which file. It is a **library plus two `ss2-doctor` options**; the game window mounts the chosen mod at start-up
(section "Starting the game with a mod", T13-001b), with a mod page in the menus (T13-007, T13-007b).

The file formats (`.mod`, `.nfo`, `DefaultMod.txt`, overlay archives) are in the spec `docs/re/mods.md`; the modder's view is in
[Modding: start here](modding/start-here.md); the lints are in [Mod validation](MOD_VALIDATION.md).

## What comes from the original game and what is ours

The original game starts **one** mod (`Content/CurrentMod.txt`, else `Content/DefaultMod.txt`) and the data does not say
how two mods would combine (`docs/re/mods.md`, "What is not in the data"). So:

| Rule | Source |
|---|---|
| a mod is `Content/<id>.mod` + `.nfo` + overlay `.gro` archives in `Content/<id>/` | the original game |
| the base game is the default mod `serioussam2`; `CurrentMod.txt` beats `DefaultMod.txt` | the original game |
| archives replace by path, without regard to case; a later archive wins | the original game |
| placeholder archives (only `dummy.txt`) are not mounted | spec reader invariant 3 |
| **several mods at once**, their order, and `REQUIRES_MOD` | **SS2RS's own choice**, not a statement about the original |

A stack of one mod behaves exactly like the original's "current mod".

## Finding the mods: `scan_installed_mods`

`scan_installed_mods(dir)` lists every mod of the install folder (the one with `All_PC_01.gro`): the ids that have a
`Content/<id>.mod` in the base archives or loose in `Content/`, plus every `Content/<id>/` folder with `.gro` archives.
For each mod it reads the descriptor from the **first** of these places that has it: a loose file, the mod's own archives
(the last mounted first), the base archives. (Renovation's descriptor is loose; InSamnity! 2's exists only inside its own
archive; the game's own `SeriousSam2.mod` is in a patch.) A descriptor or `.nfo` over 1 MiB is not read.

**A mod with nothing to mount is not listed** (T13-042). The game's patches carry the descriptors of mods that are not in the folder
(`InSamnity2.mod` and `Sam2Renovation.mod` of a patched install that has neither mod), so a scan finds an id with no archive.
`InstalledMod::has_files()` says whether a mod has anything to put on the game: an archive of its own that carries content (one
that cannot be opened counts, so the mod is shown as damaged), a mod it needs (`REQUIRES_MOD`: a pack), or a `ReplaceHistory.txt`
of its own (loose in its folder or in the game's archives). The base game is exempt. A mod without any of these (a folder of
placeholders only is one) is not in `InstalledMods::mods`, only its id in `InstalledMods::without_files`: the SELECT MOD page has no row for
it (so the page of a patched install with no mod says how a mod gets in), `--mod` of it is refused with a sentence, a saved choice
or a `CurrentMod.txt` that names it leaves it out **without a notice** (a line in the log; 0.1.3 let the player switch such a
mod on, and a player cannot switch it off now, so telling them at every start would be noise), it never enters the active mods, the
co-op hash or the stamp of a save, and a mod that needs it is refused as needing a mod that is not installed. A save that 0.1.3
stamped with such a mod loads without the "other mods" line (`App::saved_mods_that_count`); one stamped with a mod that is really
gone still gets it. A host on 0.1.3 with such a mod switched on plays with a mod it cannot be asked to drop, and its guests on
this build are refused for the difference; nothing on the wire or in a save file changed.

A damaged mod does not stop the scan. It becomes a `ModProblem` (`NoDescriptor`, `BadDescriptor`, `BadNfo`,
`UnreadableArchive`) and the others are still listed. A mod with no usable `.mod` cannot be loaded and is unknown to the
load order; a mod with a bad `.nfo` is listed under its id; a mod with an archive that cannot be opened is listed but
cannot be mounted (**a mod is mounted whole or not at all**).

`InstalledMod` carries the id (lower case), name, author, thumbnail, the parsed `.mod`, the archives in mount order, the
placeholder archives, where the descriptor came from, and `native_modules()` (game modules other than `Sam2Game`: SS2RS cannot
load them, so such a mod can only have its content used; InSamnity! 2 is one).

`InstalledMods::selected` is the id named by `CurrentMod.txt`/`DefaultMod.txt`; `default_request()` is that mod, or nothing
when it is the base game.

## Load order: `resolve_load_order`

The request is a list of mod ids, **first loaded first**; **a later mod wins**. The base game is always at the bottom and
is never in the plan (naming it changes nothing). Ids are compared lower-case and may be written with `.mod`.

1. A mod loads after every mod it needs, and what it needs is pulled in automatically, transitively.
2. Among the mods that may load next, a pulled-in dependency goes before a requested mod; requested mods keep the order of
   the request.
3. What is still tied is ordered by id.

So a request that already respects the dependencies comes out unchanged, the same request gives the same plan whatever
the order mods were scanned in, and planning a plan again gives the same plan (property tests). Errors, all naming the mod:
a mod that is not installed (or cannot be loaded) and a circle of mods that need each other (`a -> b -> c -> a`, from its
smallest id). A circle that is not reachable from the request is not an error.

### `REQUIRES_MOD`

An optional key of the descriptor `.nfo` (the original game ignores unknown keys): ids or `.mod` names separated by `;`, `,`
or white space.

```
NAME = "My addon" ;
REQUIRES_MOD = "Sam2Renovation.mod; OtherMod" ;
```

It orders and pulls in; it is **not** a version check and not a promise that the combination works. A mod that needs itself or
the base game needs nothing. There is no version field in the original format, so there are no version ranges.

## Mounting: `mount_mods`

`mount_mods(dir, &installed, &plan)` mounts the base archives and patches (`mount_install`: base archives, then
`Patch_*` in numeric order), then each planned mod's archives in plan order, each mod's archives in the natural name order
(so `z_` update packs come last). Layers are named `<mod id>/<archive>`; `LayeredVfs::source_of(path)` says which one
serves a path. Whatever is later in that stack wins:

```
All_PC_01 < ... < Patch_02_100_800000 < modA/modA.gro < modA/z_modAUpdate_01.gro < modB/modB.gro < ...
```

## Conflict report: `analyze_overlays`, `overlay_report`

For a plan, `OverlayReport` says per mod how many files it provides, how many replace a base file or are new, how many a later
archive of the same mod replaces again, and how many files it loses to or wins from other mods. `conflicts` lists every file that two
or more mods provide: the **winner**, the **losers** in load order, whether the base game has the path, and whether the winning
copy is `Identical`, `Different` or `Unknown` (over 8 MiB with equal sizes, or unreadable). `pairs` sums that per pair of mods,
with up to three example paths. Only files count; a folder is never a conflict. The winner of each conflict is the layer
`LayeredVfs` really serves (tested). `analyze_overlays` takes any file systems, so the validator (T13-009) and the mod browser
(T13-007) can call it without an install; `overlay_report` is the same for an install and a plan.

The report is deterministic: sorted, no hash order, no clock, ASCII text from `render()`.

## On the command line

```
ss2-doctor [FOLDER] --list-mods
ss2-doctor [FOLDER] --load-order [--mod NAME]...
```

`--list-mods` prints the mods; `--load-order` prints the plan (the `--mod` names, or the selected mod), a note for mods with a
native module, and the overlay report. Exit code 1 if the plan cannot be made. Example on the install's Renovation and
InSamnity! 2 (numbers as in `docs/re/mods.md`):

```
Mods in load order (a later mod wins):
  1. sam2renovation: 3194 files; base game files replaced: 1963; new: 1231; ...
  2. insamnity2: 3169 files; base game files replaced: 399; new: 2770; ...
Files that more than one mod provides: 168
  insamnity2 wins over sam2renovation: 168 files (identical: 0, different: 168, not compared: 0): ...
```

## Starting the game with a mod (`start_mods`, T13-001b)

The game mounts mods at start-up, and again when the SELECT MOD page of the main menu is left with another choice.

**The SELECT MOD page** (T13-007, T13-007b): Enter or a tap turns a mod on or off; left and right move a mod that is on earlier or
later in the load order (on a touch screen, turning it off and on puts it last). Mods that are on are listed first, in load
order, with what their `REQUIRES_MOD` pulls in. A mod's `THUMBNAIL` is shown beside its name. On "back" the install is mounted
again with the new choice and everything read from it (levels, strings, sounds, menu, HUD and loading pictures) is read again,
as at a start. With `--mod` on the command line the choice is only saved. With two or more mods on, each one's details say how many of its
files another mod has too, and how many of those it wins and loses (`overlay_report`).

Each profile has its own `mods.toml` beside its settings; a profile without one uses the first profile's, and choosing another
profile mounts its mods. There is still **one save folder** for all sets of mods (a save names its mods, see below).

Which mods are asked for, the first rule that has an answer wins:

1. **Command line**: `ss2-app --mod NAME[,NAME]...` (the names of `ss2-doctor --list-mods`; `--mod none` is the plain game
   even when a mod is saved or installed).
2. **Our own saved choice**: `mods.toml` of the profile (`enabled = ["sam2renovation"]`), written by the SELECT MOD page. An
   empty list is a choice too: the plain game.
3. **What the install says**: `Content/CurrentMod.txt`, then `Content/DefaultMod.txt` (a loose file, then one in an archive).
   The base game (`SeriousSam2.mod`) means no mod.

**`CurrentMod.txt` is never written**: our choice lives in `mods.toml`, the install stays as the player's launcher left it.

No mod asked for means the plain game, exactly as before. A mod that cannot be started (not installed, damaged archive, a
`REQUIRES_MOD` that is missing, **program code of its own**: a native module such as `InSamnity2Game`, `is_data_only()` is false,
which this engine cannot run) is never half mounted: all its archives are opened before the first one is mounted. What happens to
the others depends on who chose (T13-041):

- **The saved choice or the install's** (`mods.toml`, `CurrentMod.txt`): only the mod that cannot be started is left out, with every
  mod that needs it, and the rest start in their order. The HUD says once "The mod X was not started: ... The other mods run
  without it." (`ModStart::notices`); when nothing is left, "... The game runs without it." and the plain game starts. So one mod
  that was removed from the disk does not switch the others off, and the SELECT MOD page, which shows what is on, agrees with what runs.
  What is mounted is all that counts afterwards: the co-op hash, the stamp of a save and the "other mods" line of a loaded save
  describe the mods that really run, not the ones that were asked for.
- **`--mod`**: a whole request typed by a person or a script. One name that cannot be started leaves the plain game, with the
  same notice. (A server that is told `--mod a,b` must not quietly play `a` alone.)

A `mods.toml` that is there and cannot be read (not TOML, or `enabled` is not a list) counts as no choice, as before, so the
install's `CurrentMod.txt` may then decide; but the HUD now says "mods.toml cannot be read (...), so the mods you chose are not
used. The file is left as it is." The game never deletes or rewrites the file on its own; the next change on the SELECT MOD page
writes a new one.

A mod can carry a `ReplaceHistory.txt` (`Content/<Mod>/`, in its archive or on disk): pairs `"old path" "new path"`. The original
reads it and serves the new file where the old one is asked for; Renovation uses it to point the game's databases at its own
copies (588 pairs). `LayeredVfs::set_redirects` does the same here: the old path is served from the new path when that file
exists, and from itself otherwise; a later mod's pair wins. A loose copy is found whatever the case of its name (T13-001c: `replacehistory.TXT` on a case-sensitive disk).

Saves remember the mods they were made with (`SaveInfo.mods`, ids in load order, empty for the plain game and for older
saves). Loading a save made with other mods than the running ones says so on the HUD and loads anyway, so the two kinds of
saves are never silently mixed. Co-op (T13-006): the handshake's `mod_hash` is a hash of the mods in load order, each by its id and a
digest of its files (`ActiveMod::content`): for every mounted archive its name and `ArchiveVfs::fingerprint` (the path, size
and CRC-32 of every entry, read from the archive's directory that is already in memory, never from the contents, so a mod of
gigabytes costs nothing extra and the digest is made once, when the mod is mounted), then the pairs of its
`ReplaceHistory.txt`. Another version of a mod, another file in it or another order is another hash; no mod is 0, as before,
so players without mods still join a 0.1.1 host. A host that plays with fewer mods than its player chose (one was removed from the disk) hashes the mods it really has. A host and a guest with other mods refuse each other, and the guest reads
which mods the host plays with and which it has on itself, or of which mods it has other files than the host (T13-006b: the host
sends its list, ids, names and digests, just before the refusal). A host of 0.1.5 or older does not say; then the guest is told to ask
it. The LAN list marks a game with other mods ("OTHER MODS") before the guest tries; choosing it asks the host and shows its answer. A 0.1.1 build with a mod on computes the older id-only hash, so it and a
newer build with a mod refuse each other; with no mod on they play together.

## How it was verified

See the pull request for the commands run. Unit and property tests (`modload.rs`, `modinstall.rs`, `overlay.rs`, and
`crates/ss2-vfs/tests/doctor_cli.rs`) use hand-made `.gro` files; nothing from the game is in the repository. Data-gated tests
(skipped without `SS2_DATA_DIR`) run on the real install's mods: the scan finds `insamnity2`, `sam2renovation` and the base game
with the archive counts of the spec, every mod mounts, and the overlay counts equal the spec's measurements (Renovation 3,194 files,
1,963 replacing base files; InSamnity! 2 399 replacing; 168 files provided by both, all different).

## What Renovation has that the engine does not read (T13-003b)

Measured by reading the mod's archive and its `ReplaceHistory.txt` (743 pairs, 26 of them for native `Bin/*.module` files) against the
install's own files, and the engine's code for who asks for what. What the engine asks for by path (the databases of
entities, tools, behaviours and materials, fonts, `GlobalGameParameters.rsc`, `HudParams.rsc`, `PlayerCrosshairs.rsc`) is served from
the mod through the redirects and through the paths the mod's own files name, so it is read: 117 `.ep`, 30 `.ctl`, 5 `.cb` (BoneSnake,
BoneSnake_Big, Clown, Kamikaze, SciFi_JetPack) and 12 `.mat` files differ from the base game's, and the 5 changed fonts (the
Zurich and Verdana families) reach whatever loads them. What the engine **did not ask for** when this was measured, because it had the value in code, and what became of it:

| Mod file | What it changes for a player | Engine |
|---|---|---|
| `Menus/*.rsc` (136 redirects, 74 differ from the base) and `Databases/MenuLayout.rsc` | the look of the menu screens and three more screens (`CMSRenovationOptions`, `CMSAchievements`, `CMSModSelection`) | the menus are laid out in code from the original's numbers (`ss2-ui` `menu_skin`), so the layout, the added screens and the menu cursor picture are not used; the fonts do come through |
| `Databases/Cameras.rsc` | the camera behind the player comes nearer and higher as they look up, and the look goes to 90 degrees up, not 70; the range of `3rdPersonCamera` (-45 to 45) and the camera of the hover bike | read since T13-003d (`ss2_game::ride_cameras`), for rides and for the player; not looked at with Renovation on |
| `Databases/PowerUpEffects.rsc` | the particle effects and materials of the power-ups (`RenovationSeriousDamage.pfx`, `RenovationSeriousSpeed.pfx`, three `Renovation*.mtr`) | read since T04-164 (`ss2_game::power_up_looks`), for the base game too: a player with a power-up wears its material and has its sparks; not looked at with Renovation on |
| `Databases/SimpleHudBarParams*.rsc` | only its font | no code reads the file |
| `GlobalGameParameters.rsc`: the default crosshair picture entry | `Crosshair01` instead of the console crosshair | the crosshair comes from `PlayerCrosshairs.rsc`, which is read |
| `Sam2Renovation.ini` and the mod's `PlayerProfiles` | the player's own settings, keys and crosshair while the mod is on | read since T13-045, in the place of the base game's |
| the 26 `.module` redirects | the mod's own program code | never part of a data mod |

What is left is the menus: the menu code would have to follow the files. It is written down as T13-003c.

## Not done

- A separate save folder per set of mods.
- A description of a mod on the page: the original's mod files have no key for one.
- Mods with their own program code (InSamnity! 2): recognised and refused, not run.
- No version checks between mods; `REQUIRES_MOD` is only an order and a pull-in.
- Whether the original engine could load several mods together is unknown, so the multi-mod rules above are SS2RS's own and
  have not been compared with any original behaviour.
- Played with a mod on Windows only. On Android the mods are copied or read in place (`docs/ANDROID.md`), which is tested with
  made-up mods, not with a real one on a phone.
