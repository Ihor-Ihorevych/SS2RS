# Level logic: triggers, doors, movers, chapters, secrets, objectives, cutscene triggers (T01-030)

- **Roadmap task:** T01-030
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the **interface** between scripts and entities (which entity class raises which events and receives which actions, with counts: every action, call, event, send and run of every macro program resolved to an entity class by the variable bindings, `tools/re/wld_logic_verify.py`), for the chapter chain and for the data of the logic entities; **medium** for what a name means (every reading below is **from the name and from where it is used**, not from run-time behaviour); **low** for timing and ordering (when an event fires, how long an action takes, how `Recharge` re-arms a detector): that needs the instrumentation tasks (T01-038/039). Scope: all 59 worlds and the 8 `.mac` files.

Prerequisites: `wld-macro.md` (the language), `wld-macro-vocab.md` (all names), `wld-entities.md` (the entities), `wld-physics.md` (doors and movers are mechanisms), `ai.md` (spawners and characters), `cutscenes.md` (movies), `help-digest.md` (the editor documentation of chapters).

## Summary

Level logic has **three layers**, all data:

1. **Sensors**: entities that raise named **events**: detector areas (`Activated`), spawners (`SpawneeAvailable`, `AllKilled`, …), characters (`Died`, `Damaged`, marker events), usable and destructible models (`Used`, `Destroyed`), chapters (`Started`, `Finished`), animation events of movers and cameras, and **user events** that macro entities send to each other (`Chapter002Ended`, `StartNextLevelLink`).
2. **Macro programs** (`wld-macro.md`): `On (event(Sensor.Event)) do { … }` handlers and function bodies that **wait** and call **actions** on entities.
3. **Actuators**: entities with **actions**: spawners, doors, barrier fields, movers, models, effects, sounds, objectives, secrets, the world info (music, timers, boss registration) and the player (Netricsa messages).

There is **no separate trigger system**: a "trigger" is a detector area entity raising `Activated` that a handler waits for (963 uses in 40 worlds), and "scripted sequences" are macro functions that wait and call actions. The complete interface (68 entity classes, every name with its use counts) is generated in **`level-logic-api.md`**.

## Evidence

`tools/re/wld_logic_verify.py` (read-only, `SS2_DATA_DIR`; about 20 minutes) over the retail install with all patches:

- **Resolution of the interface.** Object expressions resolve to an entity class through the macro entity's variable bindings (`bound`), through `This` (the function's class or the macro entity), or through a declared variable type (`hint`, shown as `~Class` and only a declared base-class name such as `CLeggedCharacterEntity`): of 5,453 actions 4,075 are bound (75 %), 490 `This`, 592 hinted and 296 unresolved; of 3,120 async actions 2,734 / 276 / 71 / 39; of 5,470 events 4,937 / 448 / 58 / 27; of 1,375 calls 1,114 / 50 / 22 / 105 unresolved and 84 on `NULL`.
- **Names.** Of 6,807 variables that hold one entity handle, 2,837 (42 %) are named like the entity's editor name (`CEntityProperties.4`): scripts do not rely on names matching.
- **Chapters.** 51 worlds have chapter info entities (307 in all, 1 to 12 per world); in all 51 the world info names the first chapter (`CWorldInfoEntity.2`) and the chapters form a **linear chain** (each is the next of at most one chapter, `CChapterInfoEntity.2`); 296 of the 307 are reached from the first by the next handle.

## Sensors and the events they raise

Counts are uses in scripts / worlds that use them (`level-logic-api.md` has all names).

| Entity class | Events (uses/worlds) |
|---|---|
| `CDetectorAreaEntity` (1,077 entities) | `Activated` 963/40, `CustomDetection` 101/17 |
| `SSpawnerEntity` (3,783) | `SpawneeAvailable` 512/41, `AllKilled` 330/35, `OneKilled` 196/30, `OnePicked` 154/31, `GroupKilled` 97/25, `GroupSpawned` 49/14, `AllSpawned` 41/15, `OneSpawned` 27/12, `AllPicked` 18/10 |
| `CChapterInfoEntity` (307) | `Started` 680/42, `Finished` 455/32, `Ended` 71/7, `LevelFinished` 13/7, `Booted` 12/2, `Interrupted` 8/1, and many level-specific names |
| legged characters (declared type `CLeggedCharacterEntity`, class `SLeggedCharacterEntity`) | `Died` 57+22, `Damaged` 35+7, `LastPatrolMarkerReached` 31, `LastTacticMarkerReached` 22+12, `MarkerReached` 21, `TacticMarkerReached` 11, `Idle`, `UpClose`, `HealthUnder75/50/10`, `Invulnerable`, `Recharging`, `RechargingOver` |
| `CStaticModelEntity` (25,383) | `Used` 55/22, `Destroyed` 44/16, `Damaged` 18/7, `BossStartedRecharging` 4, `BossStoppedRecharging` 4 |
| `SAnimatedMoverEntity` (277) | level-specific **animation events** (`Lift_Down` 22, `Lift_Up` 16, `AnimFinished` 8, `Lift_Start` 6, …): names set in the mover's animation (`CSamMacroEvent`, `wld-sound-effects.md`) |
| `SCameraEntity` (76) | `AnimationFinished` 10/6, `UserBreak` 6/4 |
| `CWorldInfoEntity` (59) | `TimerFinished` 27/3, `DiamondDestroyed`, `PlayerBorn` |
| `SMissionObjectiveEntity` (131) | `ActivateMe` 25/9, `DeactivateMe` 21/9 (sent by scripts) |
| `CSecretEntity` (110) | `Found`, `Ended` (1 use each) |
| macro entities (`CMacroEntity`) | user events: `Chapter001Ended` … `Chapter008Ended`, `StartChapter002` …, `StartNextLevelLink` 9/9, `Crush` 14, `Idle` 14 |

Events are **names**: the sensor entity decides when it raises one (the detector when a player enters its primitive, the spawner when the spawnee exists or the group is dead, a mover when its animation passes the event). Scripts also raise events: `Send event Obj.Name` (884 uses, `wld-macro-vocab.md`; most used `Finished` 43, `AllKilled` 33, `Ended` 28, `ActivateMe` 27, `DeactivateMe` 23, `AllEnemiesKilled` 19). `any`/`all` combine several events (`wld-macro.md`).

## Actuators and their actions

| Entity class | Actions (sync + async uses) |
|---|---|
| `SSpawnerEntity` | `SpawnSimple` 882 + 588, `SpawnMaintainGroup` 253 + 191, `SpawnGroup` 228 + 226, `SpawnOne` 48 + 18, `RespawnByGroup` 39 + 13, `PauseSpawning` 13 + 3, `SetSpawnSource` 9 + 38; call `GetLastSpawned` 514 |
| `CDetectorAreaEntity` | `Recharge` 147 + 136 (re-arm), `RegisterCustomDetection` 121 + 5, `Deactivate`, `UnregisterCustomDetection` |
| `SDoorEntity` (176) | `Unlock` 38 + 42, `Lock` 26 + 15, `AssureOpened` 22 + 13, `Open` 18 + 12, `AssureLocked` 5 + 14, `EnableUsage` 4 |
| `SBarrierFieldEntity` (825) | `Disable` 77 + 18, `Enable` 25 + 6 |
| `SAnimatedMoverEntity` | `PlayAnim` 115 + 25, `PlayAnimWait` 38 + 101, `PlayAnimLoop` 22 + 53, `Start` 8, `Stop` 7 + 54 |
| `CStaticModelEntity` | `macDestroyOnePhase` 149 + 48, `Disappear` 60 + 42, `PlayAnimStay` 49 + 32, `EnableUsage` 37 + 12, `PlayAnimLoop` 28 + 11, `Appear`, `StopAllAnims` |
| `CGenericMotorEntity` (43) | `SetForceX/Y`, `SetPositionX/Y/P`, `SetVelocityX/Y`, `SetTorqueP`, `SetAngVelocityP` (motors of mechanisms, `wld-physics.md`) |
| `CEffectEntity` | `Start` 144 + 78, `Stop` 78 + 23, `DisableEmitting` 10, `Terminate` |
| `SStaticSoundEntity` | `PlayOnce` 69 + 192, `PlayLooping` 27 + 37, `Stop` 15 + 30, `StopLooping` 14 + 7, `PlayOnceWait` |
| `SMissionObjectiveEntity` | `Activate` 55 + 56, `MarkDone` 48 + 58 |
| `CSecretEntity` | `MarkFulfilled` 88 + 23 |
| `CPortalEntity` (54) | `Activate` 41 + 15, `Deactivate` 5 |
| `CChapterInfoEntity` | `Start` 249 + 6 |
| `CWorldInfoEntity` | `SetMusic` 11, `ForceMusic` 10 + 18, `SetMusicVolume` 3, `ActivateTimer` 12, `StopTimer` 3, `RegisterBoss` 6 + 1, `macAddScore` 6, `TeleportPlayersToCurentChapter` 2, `macResetWorldToCurrentChapter`, `macTheEndSequence` 2; calls `GetAllPlayersInRange` 243, `GetClosestPlayer` 83, `GetCharacters` 32 |
| `SCameraEntity` (76) | `PlayAnimWait` 16 + 39, `EnableUserBreak` |
| player puppet (declared type `CPlayerPuppetEntity`) | `SayNetricsa` 86, `HideNetricsaIcon` 82, `ShowNetricsaIcon` 82, `SayPlayer` 54 + 7, `SayPuppet`, `ClearConversation`, `macTeleport`, `DropDead` 13 |
| characters (declared `CLeggedCharacterEntity`) | `macSetThreatSensitivity` 58 + 29, `BeInvulnerable` 33 + 41, `ReportDamage` 32 + 33, `macSetHealth` 32 + 19, `SetTacticEntity` 26 + 27, `ChangeState` 23, `macSetLookTarget` 21, `PlayAnimWait` 20, `PatrolMarkers` 9 + 20, `AttackMelee`, `AttackShoot`, `macPickTool` 18, `macDrawTool`, `macThrowToolAtTargetEntity` |
| macro entity | `StartFunction` 189 + 214 (run a function of another macro entity) |

## Patterns (readings from names and usage)

- **Chapters and level flow.** A chapter is started by `Chapter.Start` (249 uses) and raises `Started` and `Finished`; the macro entity of the chapter chain sends `ChapterNNNEnded` and `StartChapterNNN` (`Chapter001Ended` in 9 worlds), and the user event **`StartNextLevelLink`** (9 worlds) is, by its name, the end of the level; what actually loads the next level is not stated by the data (`CPortalEntity`, 54, receives `Activate` 41 times). The world info names the first chapter; macro functions named `ChapterControl` (25) or `Chapter001` (15) are the usual chapter bodies. Level movies (`cutscenes.md`) are played by the game after a level ends, not by these scripts.
- **Triggers.** A detector area `Activated` starts a handler; the handler usually calls `Recharge` on the detector (147 + 136 uses) to re-arm it, so a detector is one-shot unless recharged; `CustomDetection` with `RegisterCustomDetection` lets a script choose what a detector senses (`en_bCustomEventDetectorArea`, `en_eaCustomDetections`).
- **Doors and barriers.** Doors are `SDoorEntity` mechanisms (`wld-physics.md`) with `Lock`/`Unlock`/`Open`/`AssureOpened`/`AssureLocked` and a usage event `Used` (5); barrier fields are enabled or disabled (`Disable` 95 uses): the way scripts block and open areas.
- **Movers and elevators.** Elevators and platforms are `SAnimatedMoverEntity` playing a named animation (`PlayAnim`, `PlayAnimWait` 139 uses, `PlayAnimLoop`); their level-specific events (`Lift_Down`, `Lift_Up`, `WallClose`, …) come from the animation; free motion uses `CGenericMotorEntity` (`SetForce…`, `SetVelocity…`).
- **Spawning waves.** A handler waits on `SpawneeAvailable` and takes `GetLastSpawned`, then configures the spawnee (threat sensitivity, health, tactic, invulnerability) and runs a function on it (the most used run target is the function `Fight`: 132 uses); `AllKilled`/`OneKilled`/`GroupKilled` end waves (`ai.md`).
- **Secrets, objectives, music.** `CSecretEntity` (message, speech sound, "happy music" members) is filled by `MarkFulfilled` (111 uses); objectives by `Activate` and `MarkDone` (`wld-macro-vocab.md`); `SetMusic`/`ForceMusic` on the world info select the dynamic music (`audio.md`); Netricsa messages and icons are player actions (`SayNetricsa`).
- **Cutscene triggers.** In-engine cutscenes are `SCameraEntity` animations (`PlayAnimWait`, `EnableUserBreak`, events `AnimationFinished` and `UserBreak`) started by handlers; the camera count is 76 over the levels (`cutscenes.md`).
- **Bosses.** `RegisterBoss` on the world info and the events `BossStartedRecharging`/`BossStoppedRecharging` of the boss model mark boss fights; the per-boss logic is T01-048.

## Animation commands of static models, characters and cameras (T09-080)

Read by T09-080 from the game module's own classes and checked on the retail data (the decompiled code is trusted over the one-line summaries above; counts from `crates/ss2-game/tests/macro_animations.rs`). Prose only, **medium** confidence for the camera (the camera's own commands are script-compiled code that is not in the decompiled tree: its states and events are read from its native state function), **high** for the lengths and the static-model and character rules.

- **Clip names are not remapped.** A script's `PlayAnim*` names a clip of the model's animation set directly; the animation scheme (`mat.md`) is used by the `.cb` behaviours' ids and by an entity's initial animation only. A clip lasts `(last frame - first frame + 1) / fps`; the engine's length function answers 0 for a clip the model does not have.
- **Static model.** `PlayAnim` plays once, `PlayAnimStay` once and holds the last frame, `PlayAnimLoop` loops, `PlayAnimNLoops(id, n)` loops, is latent like `PlayAnimWait` and schedules the end of its own clip `n` lengths later (no trim; a count of -1 loops for ever and does not wait). `PlayAnim`, `PlayAnimStay` and `PlayAnimLoop` do not wait and do not touch the entity's one pending think. `PlayAnimWait(id, fade, offset)` plays once and is latent: it schedules the end of the wait as the entity's pending think, `length - offset - 0.2` seconds away (a fixed 0.2 s trim, not the `fade` argument, which is only the blend), and only when `length - offset` is more than 0.2 s. The end ends the entity's latent slot. A later `PlayAnim*` does not cancel a pending wait; a later `PlayAnimWait` replaces it and, by beginning the slot, ends the first waiter at once. `StopAnim(id)` removes one clip, `StopAllAnims` all; neither touches the think. A wait that would not be scheduled (a clip of 0.2 s or less, a missing clip) begins no latent slot: the script goes on at once, and an earlier waiter keeps waiting. No retail script does it (the 200 named clips of the campaign's static-model commands that could be checked all exist in their models). **Groups:** a command on a group is called on each member by itself; each latent call begins that member's slot (ending its previous waiter), and the calling thread is woken only by the last one it began.
- **Character** (legged and aircraft). A character that is gone ignores every command. `PlayAnim`/`PlayAnimLoop` play on the macro layer, which holds one clip (it is cleared first); `PlayAnimNet`, `StopAnimNet` are the same on every machine, and the call form of `PlayAnimNet` answers the clip's length. `PlayAnimWait(id, blend, offset)` plays once and waits `length - offset - L` seconds, `L` the character's own default animation lerp time (`SPuppetBodyParams.pbp_fDefaultAnimationLerpTime`, 0.2 s by default and when negative), only when that is positive. `StopAnim` clears the layer.
- **Camera.** The camera has two states, idle and playing. `PlayAnimWait(id)` (the camera's own animation name, `SCameraProperties.1`, when no id is given) enters the playing state; one step later the camera looks the clip up in its own animation set (`SCameraProperties.10`, the same `CEntityAnimConfiguration` shape as a mover's) and schedules its end that many seconds later. Leaving the playing state returns to idle, sends the event `AnimationFinished` to the camera and ends the latent slot; `Stop` on a playing camera does the same at once. `EnableUserBreak` and `DisableUserBreak` set a flag. Over the campaign: 55 camera commands on a statically named camera, all with a clip the camera's set has. Which input skips a cutscene, the view switch and the letterbox stay open (`cutscenes.md`, T09-024).
- **Counts** over the retail campaign's programs (statically resolvable targets only): 207 commands on static models (202 name a clip: 200 of them exist in their models, the 2 others, `Push` on `dm_cockaleekie`, are on a model embedded in the world that was not read; the other 5 are `StopAllAnims`), 16 on characters (all found), 55 on cameras (all found); 131 static models are the target of some animation command; clip lengths of the named clips: 0.03 s to 60.5 s, median 2.9 s.

## The logic entities' own data (`wld-entity-schema.md`)

`CDetectorAreaEntity` (a primitive hull, a renderable, an event flag, a container of custom detections), `SDoorEntity` (a model renderable, a mechanism, a hull, door flags, current animation), `CSecretEntity` (message text, message stay time 3 to 6, a speech sound, happy music, state, finder handle), `SMissionObjectiveEntity` (texts and sounds for added and accomplished, a state, scanner visibility), `SKillerEntity` (a hull, instant kill, damage period and amount 1 to 100,000, an "abyss" flag), `CBouncerEntity` (bounce direction and speed 10 to 500, air control, an auto-activate flag), `CChapterInfoEntity` (start inventory, `wld-entities.md`).

## Reader invariants

1. Treat scripts as the only trigger system: build the interface from the sensor events and actuator actions; keep names as strings.
2. Resolve an object expression through the macro entity's bindings; `This` is the function's class or the macro entity; an unbound variable with a declared type is only a type hint.
3. A detector raises `Activated` once until a script calls `Recharge` (high: `mechanism-classes-triggers.md` section 2).
4. Load the chapter chain from the world info's first chapter and `CChapterInfoEntity.2`; 11 chapters of the retail data are not on that chain ("Timing and ordering" says which).
5. An entity class that gets an action it does not implement must fail loudly in tests: the API file lists what the retail data uses.

## Timing and ordering (T01-069)

Each rule is read in the page named; this section only collects them.

- **When a script runs, and `Wait`** (`main-loop.md` section 7, high): a started macro entity runs its threads every simulation step and also at once when a subscribed event is sent. A `Wait` is never passed on the step that reaches it. An event sent before the `Wait` was reached is not heard.
- **`Recharge`** (`mechanism-classes-triggers.md` section 2, high): a detector switches itself off at its first touch and raises `Activated` once; `Recharge` re-creates its hull and re-arms it. A detector in custom mode stays on and raises `CustomDetection` once per registered entity.
- **`AssureOpened` / `AssureLocked`** (`door-mover-rules.md` section 4, medium): the same entries as `Open` / `Lock`. Both set the lock flag, then open or close; a door already there does not move.
- **`MarkDone` / `MarkFailed`** (`mechanism-classes-triggers.md` section 6, medium): set the objective state and play its sound at once; the text follows the Netricsa icon.
- **`macDestroyOnePhase`** (`worldcontent-models-props.md` section 2, medium): runs one destruction phase of the model, as damage would.
- **What ends a level** (`chapter-restore.md` section 5, high for the order): activating a chapter that has a next level path makes the host change the world at once. `StartNextLevelLink` is only a user event: the chapter control macro answers it by calling `Start` on the link chapter. A portal does not end a level; it moves the player to the start placement of its chapter.
- **Chapters off the chain** (`chapter-restore.md` section 5): a script cannot make one current (the walk along next-chapter links does not find it, a message is logged). A portal can still send a player to its placement.
- **The 11 chapters off the chain** (T01-069, **medium**): they are the chapters that **no macro variable refers to**. Their editor names mark them as portal or temporary chapters, or as a spare chapter info. They sit in eight campaign levels: one each in 1_5, 1_6, 2_2, 6_1 and 7_7, two each in 2_3, 7_1 and 7_2. In the seven of these whose chain length was recorded, the count equals the level's chapter entities minus its chain. The total also fits: 298 campaign chapter entities, 9 in other worlds, 296 on a chain.
- **The unresolved expressions** (T01-069, **high**): every one is a **named variable with no binding and no declared type** (`level-logic-api.md`, section `?var`): 296 actions, 39 async actions, 27 events, 1 sent event, 105 calls and 207 runs. None is written as the result of a call or as another expression. The script gives such a variable its value while it runs. Of the 105 calls, 95 are `macIsAlive`, mostly on the loop variable of a `foreach` over the players. Of the actions, most are player messages (`SayPlayer`, `SayNetricsa` and the two Netricsa icon actions: 194 of 296) on a variable set by a player query. In the campaign levels the targets of `Run` on a variable are nearly all spawnees (taken with `GetLastSpawned` or `SpawnOne`; a count that includes the variables with a declared type).
- **Boss fights:** `bosses.md` (T01-077).

## Open questions

- The per-entity details of the weapons, enemies, bosses and vehicles are T01-028, T01-029, T01-047 and T01-048.
