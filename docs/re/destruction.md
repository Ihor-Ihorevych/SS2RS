# Destruction: breakable objects, phases, debris and effects (T01-046)

- **Roadmap task:** T01-046 (the destruction part of T01-057 is specified here)
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the stored structure (holder, configurations, custom data, effects, substitute models, platform masks), for the counts, for the phase chains and for how many placed objects can break (all 3,707 models and 59 worlds, `tools/re/destruction_verify.py`; members from the files' own type tables); **medium** for the roles of members that only have numbers; **low** for the run-time rules: when damage accumulates into a break, how debris is simulated, how the platform is chosen. Scope: all 3,707 `.mdl` files and all 59 worlds.

Prerequisites: `mdl.md` (the model file; `CModelConfiguration.14` is the holder), `pfx.md` (particle effects), `wld-sound-effects.md` (sound), `environment.md` (shakers), `level-logic.md` (the script actions), `wld-entities.md`.

## Summary

- **Destruction is data in the model.** A model that can break has a `CDestructionHolder` (`CModelConfiguration.14`) with one or two **destruction configurations** (`CDestructionConfig`): custom data (health and damage rules), a list of **effects** (`CDFX…`: debris, particle effects, sounds, a camera shaker, each placed by a **distribution**) and an optional **substitute model** that replaces the object.
- **Destruction goes in phases.** A substitute model can itself have a destruction holder: 147 of the 224 substitute models do (chains such as `phase_01` → `phase_02` → `phase_03`), which is what the script action `macDestroyOnePhase` (197 uses) steps through.
- 740 of 3,707 models have at least one configuration (754 configurations), and **10,526 of 28,641 placed model renderables** (37 %) use such a model: 8,981 static model entities, 1,487 props, 28 turret characters, 16 doors and 14 legged characters.

## Evidence

`tools/re/destruction_verify.py` (read-only, `SS2_DATA_DIR`; about 12 minutes) over the retail install with all patches:

- **Models:** 3,707 `.mdl`; 2,938 have a destruction holder (769 have none); 2,198 holders are empty, 726 have one configuration and 14 have two: **740 models** with at least one, **754 configurations**.
- **Configurations:** 468 have custom data (`CModelDestructionCustomData`); 224 name an external substitute model (all 224 exist), 4 embed one, 526 have none; 26 have no effect and the others 1 to 40 (5.1 on average).
- **Effects:** 3,832 effects: debris 2,140, particle 1,153, sound 504, shaker 35, each with a distribution (point 3,499, box 165, line 71, sphere 97).
- **References:** 2,142 debris model references, 1,151 particle effect references (1,148 are existing `.pfx` files), 504 sounds; 2,642 of the debris and sound references resolve to files of the install.
- **Worlds:** 28,641 model renderables name a model; 10,526 name one with destruction configurations (table below).

## The stored structure

```
CModelConfiguration.14 -> CDestructionHolder            (embedded in 2,938 models)
CDestructionHolder
  .1  list of CDestructionConfig (0, 1 or 2)       .2  an editor holder (null in the shipped files)
CDestructionConfig
  .1  IDENT name        Default 594, PC 44, FlowerDeath 16, Player 7, Generic_Flesh 6, Generic_Mech 6, HoverFighter 6, TankExplosion 5, ... (59 names)
  .9  EPlatform mask    0xFFFFFFFF (553), 0xFFFFFFFD (191), 0xFFFFFFFE (10)
  .4  -> CModelDestructionCustomData (468) | null (286)
  .2  -> CModelConfiguration: the substitute model (224 external .mdl, 4 embedded, null in 526)
  .3  list of -> CBaseDFX effects (0 to 40)
  .5  IDENT shake name ('' in 669; Shake 34, Shake_01 27, tree 6)      .8 IDENT animation ('' in 732; Idle_01 22)      .7 BOOL      .10 stale
CModelDestructionCustomData
  mdcd_slHealth       -1 (13), up to 100 (321), up to 1,000 (129), above 1,000 (5)
  mdcd_mbtBodyType    ModelBodyType 0 .. 6  (3: 184, 1: 162, 4: 70, 5: 30, 0: 16, 2: 5, 6: 1)
  mdcd_slRangeDamage  -1, 5, 150 or 4000        mdcd_fForceImpulse 10 or 2000 (+ UpRatio 0.5)
  mdcd_fDamageHotSpot 2, 4 or 10                mdcd_fDamageFalloff 4, 16 or 20
  mdcd_dtDamageType   EDamageType 11 (429), 19 (28), 7 (1), 0xFFFFFFFF (10)
CBaseDFX (the effect base)        .1 IDENT name (820 distinct: 'Debris_01', 'Sound', 'Particles', 'Shaker', ...)   .2 -> CDFXDistribution   bde_bTransferVelocity BOOL
  CDFXDebris (2,140)    .1 list of CWeightedModel: weight, the debris model (.mdl), size and speed ranges, a direction vector, a disturbance, a collision mode (.20, DebrisCollision: 0 meets nothing, 1 solids only, 3 everything; 2 is obsolete; 45, 1,960 and 116 of the PC alternatives are 0, 1 and 3), toughness (0 to 4), a trail effect (.pfx)
  CDFXParticles (1,153) .1 list of CWeightedParticlesEffect: weight, the .pfx (ref), a scale
  CDFXSound (504)       .1 the sound (.wav), volume, pitch, pitch randomness 0.01 to 0.1, hot spot 1 to 1,500, fall-off 15 to 2,000, cone angles 360, SndFlags 2
  CDFXShaker (35)       dfxs_spShakingParams: the camera shake of `environment.md` (hot spot, fall-off, damping, intensities, frequencies)
CDFXDistribution (placement of the effect): point (a QuatVect and a bone name, 25 bone names such as R_LowerArm), CDFXDistributionBox (size, count 2 to 30), ...Line (length, count 1 to 20), ...Sphere (radii, angle ranges, count 2 to 20)
```

- **Platform alternatives.** Ten of the 14 two-configuration holders pair a configuration masked `0xFFFFFFFD` with one masked `0xFFFFFFFE` (`Player`/`Generic_Flesh` 6, `TankExplosion`/`Generic_DeadFlesh` 2, `Helicopter`/`Generic_Mech`, `Default`/`XboxGeneric`); the other four pairs have both masks `0xFFFFFFFF` and differ by name (`PC`/`Xbox`, `Default`/`Xbox`, `Default`/`XboxGeneric`, `Default`/`Default`). The names `PC` (44 configurations), `XboxGeneric` (4) and `Xbox` say which build a configuration is meant for: the **mask and the name select the configuration for the running platform** (reading; **bit 0 is the PC and bit 1 the Xbox** as decoded from the menu gadgets' platform masks in `gui.md`, so `0xFFFFFFFD` is every platform except the Xbox and `0xFFFFFFFE` every platform except the PC; how the engine picks between two matching configurations is not stated by the data).
- **Phases.** `CDestructionConfig.2` replaces the object with the substitute model; 147 of the 224 substitutes have their own holder, so a break is a **chain of phases** (`phase_01` → `phase_02` → `phase_03`; `junglebush_07c` → `phase_01`). No substitute is its own model. Scripts advance one step with `macDestroyOnePhase` (149 + 48 uses on static models) and observe `Destroyed` (44 uses) and `Damaged` (18).
- **Damage rules.** `mdcd_slHealth` is the object's health (most are 1 to 100), `mdcd_dtDamageType` is probably the damage class that counts (a number: the names are in the game module); the hot spot and fall-off have the names of the two-radius model of `audio.md` and probably describe **damage around an explosion**; `mdcd_slRangeDamage` is probably the damage the destroyed object deals around itself (−1 none). The placed entity keeps an accumulated damage (`CStaticModelEntity.en_slAccuDamage`) and sound slots for the destruction (`en_hssDestruction`, `wld-sound-effects.md`).

## Which placed objects can break

| Owner of the model renderable | Renderables | With destruction configurations |
|---|---|---|
| `CStaticModelEntity` | 25,383 | 8,981 |
| `SPropEntity` | 1,690 | 1,487 |
| `SDoorEntity` | 176 | 16 |
| others (pickups, portals, characters, …) | 1,392 | 42 (`STurretCharacterEntity` 28, `SLeggedCharacterEntity` 14) |

First configuration names of the 10,526: `Default` 9,223, `PC` 1,241, `XboxGeneric` 17, `Generic_Acid` 10, `MachineGun_Static` 7, `FlowerDeath` 6, `TankExplosion` 6, `PlasmaLauncher` 5, `Catapult_Explode` 4, and a few more. `destruction-models.md` (generated) lists every model with its configurations, effect counts (`D` debris, `P` particles, `S` sound, `K` shaker) and health.

## Reader invariants

1. Read the holder from `CModelConfiguration.14`; null or an empty list means the model cannot break.
2. Choose the configuration for the running platform by mask and name (14 holders have two; in 10 the masks are exclusive; the rule for the rest is not determined).
3. A substitute model is a complete model with its own holder: follow the chain; no cycle exists in the data (no substitute is its own model).
4. Effects are independent: debris, particles, sound and shaker of one configuration start together; each is placed by its distribution (default a point relative to the model or a named bone).
5. Treat `mdcd_dtDamageType` and `mdcd_mbtBodyType` as opaque numbers until the game rules spec names them.
6. Fail on an unknown `CBaseDFX` or `CDFXDistribution` class; the four effect classes and four distribution classes above are the complete list of the retail data.

## Test vector

`Content/SeriousSam2/Models/Animals/Bear/Bear2.mdl` (57,667 bytes): `IDNT` begins `['', 'Rendering 1', 'Default', 'Bear', 'TankExplosion', 'Explosion', 'Sound_Explosion', 'Shaker', 'Flesh']`. Its `CDestructionHolder` has one configuration `TankExplosion` (mask `0xFFFFFFFD`, no substitute, no idle animation) with custom data health 100, body type 0, range damage −1, force impulse 2,000 (up ratio 0.5), damage hot spot 4, fall-off 16, damage type 11, and four effects: particles (`Flesh_Explode.pfx`, scale 1.2), a sound (`Impact_FleshLarge04.wav`, floats 1 and 1, pitch randomness 0.05, hot spot 10, fall-off 150), a shaker (hot spot 20, fall-off 50, damping 5, intensities 0.1, 0.1, 1) and debris (`Flesh_02.mdl`, a sphere distribution, trail `Flesh_Trail.pfx`).

## Run-time rules of a placed model that takes damage (read by T09-084)

Read in the game module (`CPropEntity`'s damage and destruction methods and the model damage routine they share with `CStaticModelEntity`; **medium**: one reading, nothing run). `Content` below is the model's first configuration whose platform mask has bit 0 (the PC); a model with no holder, no such configuration or no custom data **cannot be hurt**.

1. **Applied damage** = `trunc(amount x body multiplier x global multiplier)`. The **body multiplier** is a table over (`mdcd_mbtBodyType`, damage type): **0** for body 1 against damage types 1, 2 and 13 to 21; for body 2 and 5 against 15; for body 3 against 13 and 15; for body 4 against 1, 2, 3, 5, 6, 9, 13 to 21 and 25; for body 6 against 13 and 15 to 21; **1.5** for body 3 against 3 and body 6 against 3 and 14; **1** for everything else (body 0 takes all). The **global multipliers** (`CDamageMultipliers` of the global game parameters, 0.25 / 1.5 / 2 / 6): type 3 (cutting) x0.25; types 8, 11 and 12 x1.5; types 5, 6, 7 and 25 x2; and x6 when the damager is not the player puppet (no damager: x1).
2. **Accumulation.** The entity keeps a sum and the time of the last hit. A hit more than **0.15 s** after the last one resets the sum to 0; the applied damage is then added. The model **breaks when `mdcd_slHealth` is below the sum** (health -1: any hit); the sum is then reset. So 100 health is not reached by one pistol shot every 0.3 s, but is by a shotgun blast or a minigun.
3. **A break** (`ExecuteDestruction`): the entity's death spawner fires (once), the children are deleted, the debris, particles, sound and shaker of the configuration are made, and one **phase** is destroyed: with a substitute model the entity changes to it (its own holder gives the next health and phase); without one the renderable is hidden and the mechanism deleted (the entity can no longer be hit). A break caused by damage types 3, 6, 7, 12 or 25 (or a script argument that is not 0) goes through **every** remaining phase at once. The script action `macDestroyOnePhase(everyPhase)` is the same break.
4. **What the next phase plays (T09-906).** The configuration of the phase that broke names two clips, and the model that takes its place plays them: `.5` once, over `.8`, which loops. Both begin with the break, without a fade, after every clip of the old phase was dropped. The first is gone the moment it ends, and what is seen then is the second in the middle of its run, or the rest pose. 52 models that placed things of the campaign turn into have such a clip: palms, trees, mushrooms and flowers, the cage, the sieve, the strainer and the shuttlecock of the Brimland boss, a street lamp of Sirius. None of these clips starts a sound or an effect.
5. The global numbers read from the data section: the accumulation window 0.15 s.

## Debris and names (T01-071)

Read in `CDebrisEntity` (`OnCreate`, `OnBoot`, `OnHullTouched`, `ExplodeAndDie`), `CWorldInfoEntity::AddDebris`, the renovation options menu and the enumeration tables of the game module. Nothing was run.

- **A piece** (medium) is a physics body with the mechanism of its model; a model with no mechanism makes no piece. It takes its size, speed, turning, time, toughness and collision mode from the chosen `CWeightedModel` (the place, way and value ranges are in `crates/ss2-format-mdl/src/effects.rs`). When its time is up it breaks, if its record says so, else it goes.
- **The breaker's velocity** (T09-829; high for the rule, **medium** for the frame): an effect with `bde_bTransferVelocity` (on unless the file says no; on in 2,081 of the 2,123 debris effects of the PC configurations under `Content/SeriousSam2/Models`) adds the velocity of the thing that broke to each piece's own throw. The original takes that velocity into the frame of the throw and the piece's own placement turns it back, so it arrives as the thing moved (for a spread that throws outward from its middle the two frames were not compared). Particles, sounds and shakers take no velocity.
- **The frame of a fixed way** (T09-829, medium: the debris effect and the piece's creation read in the game module): a direction the file fixes is one of the **world**. The original takes it into the piece's frame and turns it back by the same placement, as it does the breaker's velocity; the disturbance is drawn in between, in the piece's frame (ours draws it in the world's, the same for an upright model).
- **A bursting projectile** hands its own linear velocity to its model's effects (same page, medium); how much of it the contact that bursts it has left by then was not read. Ours takes the speed of its flight.
- **Collision mode** (`DebrisCollision`, high for the values): 0 meets nothing, 1 solids only, 3 everything. The obsolete mode 2 changes to solids only at the first touch slower than 0.1 m/s.
- **Toughness** (`DebrisToughness`, high for the names, medium for the speeds): 0 breaks on any touch; 1 "Easy to break" above half of V; 2 "Normal to break" above V; 3 "Tough to break" above twice V; 4 "Never breaks". V is `ggp_fNormalDebrisBreakVelocity`, compared with the speed of the touch; a touch is judged on the host only. A break plays the effects of the piece's own model's destruction configuration and its "destruction" sound.
- **Limits** (medium): `sam_bEnableDebris` off makes no pieces at all. The world holds at most `sam_ctMaxDebris` pieces (**20** by default; the menu offers 15, 20, 25, 30, 35, 40). One more makes the first of the list (about the oldest) break at once, without throwing pieces of its own.
- **`ModelBodyType`** (high): 0 Flesh, 1 Rock, 2 Bones, 3 Wood, 4 Metal, 5 Ice, 6 Hard wood.
- **`EDamageType`** (high): the table is `trigger-area-rules.md` section 1.
- **`EPlatform`**: bit 0 PC, bit 1 Xbox (`gui.md`); the retail destruction data tests no other bit. The choice between configurations is made at load (`worldcontent-models-props.md`, "The model destruction data").
- **Models without a holder** cannot break or be hurt (reader invariant 1).

## Open questions

- The names of the `EPlatform` bits above 1, and which of two configurations with the same mask is meant (the first one in the list is used).
- The editor classes (`CEdtDestructionConfig`, `CEdtDestructionEffect`, `CEdtDestructionHolder`) appear only as editor data (`mdl.md`).
