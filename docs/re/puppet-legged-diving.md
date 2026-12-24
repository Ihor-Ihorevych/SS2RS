# Diving, breath and drowning of legged puppets (T01-149)

- **Roadmap task:** T01-149 (follow-up of [`puppet-legged-classes.md`](puppet-legged-classes.md) section 3 and open question 4)
- **Author:** @Ihor-Ihorevych/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **high** for the breath-period table (reproduced by `tools/re/legged_diving_verify.py` over all `.ep` files); **medium** for every rule read from `Sam2Game.dll` (one reading of each function, the periodic tests and the thresholds re-checked in the instruction listing); **medium-low** where marked. **Nothing was run on the original game.**

Prerequisites: [`puppet-legged-classes.md`](puppet-legged-classes.md) (members `en_fFluidRatio`, `en_fFluidDensity`, `en_tmDived`, `en_fLastFluidRatio`; the pose enumeration), [`puppet-entity-classes.md`](puppet-entity-classes.md) section 7 (the damage record and `GetNominalHealth`), [`puppet-moving-anim.md`](puppet-moving-anim.md) (the dive and swim poses).

## Summary

A legged puppet is **"diving" while the fluid ratio of its body is above 0.99**. The fluid ratio is written by the physics hook `OnFluidTouched`; the legged `OnStep` watches it and does four things: it **starts the dive** (the clock `en_tmDived`, the sounds `Diving` and `DiveIn`), **ends it** (the sound `DiveOut` and one of three inhale sounds chosen by how much of the breath was used), makes **periodic sounds and effects** while under water (bubbles every 3 s of the dive; a warning after two thirds of the breath, every 2 s), and **deals drowning damage once per second after the breath period is over: one tenth of the puppet's nominal health per hit** (damage type `DMT_DROWNING`, 13).

- **Breath period** = `pbp_fKeepBreathPeriod` of the body parameters (`SLeggedPuppetBodyParams`, last member): **5.0 s in 84 of 86 legged parameter files, 60.0 s in the two player files `EntityParams/PlayerPuppet.ep` and `PlayerPuppet_DM.ep`** (the cut-scene player `Player/Player.ep` and `Santa.ep` have 5.0). A value below 0 disables the whole dive logic of `OnStep` (no file stores one).
- The numbers are in section 2; every time constant below is in seconds of the dive (`e` = seconds since `en_tmDived`).
- **Correction to `puppet-legged-classes.md`:** `GetDipContent` does **not** read the fluid ratio; it answers by the **pose** (section 1).

## Evidence

- **Binary:** `Sam2Game.dll` of the install used for the other specs. Read in full: the legged `OnStep` (the whole dive and drowning part; the listing was read for the periodic tests and the thresholds), `OnStartedDiving`, `OnStoppedDiving`, `OnFluidTouched`, `GetDipContent`. The meaning of the virtual calls was taken from the puppet's virtual table (`GetNominalHealth`, `GetFreeSoundSource`, `GetPuppetModel`).
- **Data:** `tools/re/legged_diving_verify.py` reads all `.ep` files: the breath period of the 86 legged parameter files, and evaluates the periodic tests of the page (a 12 s dive at 30 steps/s) for the test vectors.
- **Not checked:** nothing was run; the fluid's drag operands (section 1a); the swim and dive poses of the movement step (T01-141); the scheme sounds and effects named here (`Diving`, `DiveIn`, `DiveOut`, `InhaleEasy/Medium/Hard`, `UnderWaterBubbles`, `Drown`: their content is in the sound and effect schemes of the models).

## 1. Fluid ratio and `GetDipContent`

- **`OnFluidTouched(own hull, fluid hull, ratio)`** (physics hook, read): `en_fFluidRatio` := `ratio` (the submerged fraction the physics reports; **0 to 1** as the code uses it) and `en_fFluidDensity` := the density member of the fluid hull's entity (0 when the other hull is not such a fluid). The base entity's hook is empty, so only legged puppets keep these values.
- **At the end of every `OnStep`** both members are **reset to 0 when the puppet has no body or the body is active** (T01-269, **medium**: the tested body flag is the one `CBody::Activate` sets and `Deactivate` clears, so it marks a body that is being simulated). The engine's contact handler (section 1a) reports the contact again each time it processes the pair; a deactivated body keeps its last values.
- **`GetDipContent`** (read): **pose `PP_FLY` (5) -> 1 (air), `PP_DIVE` (3) or `PP_SWIM` (4) -> 2 (water), every other pose -> 0 (land)**. The pose itself is set by the movement step (T01-141).

## 1a. The fluid contact in the engine (T01-269; **medium**, the drag **low**)

Read in `Engine.dll`: the handler of a primitive hull touching a fluid hull. It does nothing when the primitive hull has no body, when one body flag (meaning not read) or one engine-wide switch (not read) is set, or when the two boxes do not overlap or the submerged volume is not above a small constant (value not read).

- **Submerged volume and its centre:** the hull's shape is cut by the fluid box. Four shape types are handled by three volume routines (sphere, box, and one cylinder-like routine shared by two types); any other type gets none.
- **Ratio** = submerged volume / whole volume of the hull. It is what `OnFluidTouched` receives.
- **Buoyancy force** = -gravity x submerged volume x fluid density x the hull's **buoyancy adjustment**. The adjustment is (mass / hull volume) / material density, set with the hull's material (material density 10000 when there is none), so a fully submerged body's lift over its weight is **fluid density / material density**. `CMechanism::SetBuoyancyMultiplier(m)` divides the adjustment by `m`. No other use of the fluid density was found in this handler; the puppet keeps it for its pose rule.
- **Turning:** when the centre of the submerged volume is away from the hull's own position (more than a small constant), the force also turns the body (arm x force).
- **Drag:** the body's **linear and angular velocity** are both multiplied by one factor, `exp(-k x step)` with `k` = `CFluidHull.2` (0.85 or 1.25 per second in the retail data), held to at most 1, however little of the body is in (operands read for T07-067 from the machine code: `wld-physics.md`). No drag grows with speed. The engine: `ss2_game::fluids::damping_over`, for falling projectiles, free props, debris and, since T07-095, a puppet held in a swim or dive pose (its vertical speed; the way over the ground is a motor's and keeps its speed) and a falling corpse. Not done: a corpse's lift, a knocked-out body, a puppet that only falls into water, a floating item, and the player, whose float keeps its own stand-in damping of the bobbing. Open: whether the motion joint also brakes a puppet swimmer's vertical speed (with only this factor it bobs for several seconds).

## 2. The dive in `OnStep` (read)

Applies **only when the puppet has legged parameters and its body and mechanism exist** (otherwise `OnStep` returns before). Let `B` = the breath period (above), `f` = `en_fFluidRatio`, `f0` = `en_fLastFluidRatio` (the value of the previous step), `dt` = the simulation step length in seconds (`simGetStep`). The dive block runs **only for `B >= 0`**:

1. `e` := seconds since `en_tmDived`; `r` := **clamp(e / B, 0, 1)** (the "held fraction"; for `B = 0` the quotient is taken as read, no division guard was seen).
2. **Start:** if **`f0 < 0.99` and `f > 0.99`**: `en_tmDived` := now and **`OnStartedDiving`** is called.
3. **End:** if **`f0 > 0.99` and `f < 0.99`**: **`OnStoppedDiving(r)`** is called with the held fraction `r` of this step (computed from the `en_tmDived` of the dive just ending).
4. `en_fLastFluidRatio` := `f`.
5. **While `f > 0.99`** (still under water this step; the start step counts):
   - **Bubbles:** `UnderWaterBubbles` (a scheme effect from the model's effect scheme) is spawned at the puppet's view origin and the scheme sound `UnderWaterBubbles` is played on a free sound source, **in the step in which `floor(e / 3)` is greater than `floor((e - dt) / 3)`: once every 3.0 s of the dive** (the constant is the float 0.33333334; the first at e = 3 s).
   - **Breath warning, when `r > 0.6666`:** in the step in which **`floor(e x 0.5) > floor((e - dt) x 0.5)`** (once every 2.0 s of the dive, at the even seconds) the scheme sound **`Drown`** is played on the puppet's "alive" sound source and the scheme effect **`Drown`** is spawned at the view origin. (`0.6666 x B` = 3.333 s for a 5 s breath, 40 s for the player's 60 s breath: the first warning is at the first even second after that.)
   - **Drowning damage, when `e > B`:** with `x = e - B`, in the step in which **`floor(x) > floor(x - dt)`** (once per second of overtime, at `e = B + 1, B + 2, ...`) **the puppet receives a damage record: type `DMT_DROWNING` (13), amount `GetNominalHealth() / 10` (integer division, truncated), no attacker, zero direction, zero hit point and zero impulse**, delivered through `OnReceiveDamage` (alignment, invulnerability and the god cheat apply as for any damage: `puppet-entity-classes.md` section 7). So a puppet with the nominal health `H` loses **`H / 10` per second** after the breath is used up and is dead after about 10 s if nothing heals it; an `H` below 10 gives 0 damage (a non-positive amount is ignored by the damage function: **medium**).
6. The `e > B` and `r > 0.6666` tests use the same `e`; **a long breath period (60 s) therefore warns from 40 s and hurts from 60 s**.

**`OnStartedDiving`** (read): plays the scheme sound **`Diving`** on the puppet's dedicated diving sound source (a looping sound; the handle member the creation also uses: `en_hss*`) and sets `en_fMovingSoundVolume` to that sound's volume (to 1.0 when the sound could not be played); then plays **`DiveIn`** on a free sound source (the mouth). **`OnStoppedDiving(r)`** (read): stops the sound of the diving source; plays **`DiveOut`** on a free sound source, then **one inhale sound on the puppet's "alive" sound source: `InhaleEasy` when `r < 0.2`, `InhaleMedium` when `0.2 <= r < 0.8`, `InhaleHard` when `r >= 0.8`** (the constants 0.2 and 0.8; the comparisons are "less than"). The scheme sound names are resolved through the puppet model's sound scheme (`GetPuppetModel`, `samPlaySchemeSound`).

## What the engine does

The player: `ss2_game::fluids::Breath` in the player's step (T07-018). Puppets (T09-410): the same clock in `GameplayWorld::step_puppet_breath`, for every living puppet whose legged body record has a breath period, whatever its moving abilities (the dive test of section 2 asks for no pose). The damage goes through the ordinary damage rule with no attacker. The looped `Diving` sound is the app's (`ss2-app` `puppet_loops`, while the dive lasts), and the two effects are queued at the view origin (`CombatFx::PuppetWater`). **Data:** of the 124 puppet records with a model in the retail files only the cut-scene player's model (`Player/Player.ep`) has these sounds and the bubbles effect (and none a `Drown` effect), so under water an enemy is silent and shows nothing, as its schemes say.

**Buoyancy (T09-411).** The movement step (`LerpToDesiredVelocityAndLook`, read, medium) sets the mechanism's buoyancy multiplier only when the pose goes into, out of or between the water poses, and only a puppet with `MA_SWIM` ever gets one (a flier never does): a puppet without it has no water pose and no changed lift, so it stays on the bed and drowns. A swim or dive puppet moves in three dimensions (`MovingIn3DArea`). The engine: a living swimmer in a water pose is held by the player's lift (`ss2_physics::controller::buoyancy_lift`) instead of the floor probe (`ss2_game::ground::Immersion`): it floats about half under and walks ashore where the bed rises. A puppet on its way drives in three dimensions (`ground::water_drive`): a diver straight at its goal (the marker it is sent to, or the foe's feet), a swimmer over the ground at the flat part of its speed until the goal is more than 30 degrees below, then straight at it. So a diver whose foe is level or lower stays under and can drown after its breath. **Stand-ins:** the swim pose is kept while a floating body touches the water; a diver with nowhere to go swims straight up (the original's, neutrally buoyant, hangs); the original's re-weighing of the 3D direction by the puppet's front is not ported; the goal of a route is the foe, not the route's next point.

**The body's turn and the lying capsule (T07-076, `LerpToDesiredVelocityAndLook`, read, medium).** The step sets the root body's rotation from the heading alone, with pitch and bank zero; the look's pitch and bank go to the spine adjuster, which turns drawn bones. The `Swimming` mechanism's lying capsule is rigid on that body, so it **does not follow the look's pitch**, in a dive neither. The engine does the same.

**Where the water is.** A fluid hull's box stands at its entity's world placement. The hull saves two placements: `CAspect.4`, relative to the parent record, and `CAspect.7`, in the world. All 23 retail fluids (all 58 levels scanned) have `CAspect.7` equal to the entity's placement, parent included; `CAspect.4` differs from it only for the three with a parent. A fluid's record holds a box, a density, a damping, an identifier (`empty` in all) and one switch (set in 7), and no damage member: a hurting area is a separate `CEnvironmentDamagerEntity`, and none of the 23 such boxes (in `6_3` and `6_4`) overlaps a fluid.

## Invariants

1. `pbp_fKeepBreathPeriod` is 5.0 in 84 files and 60.0 in 2; none is 0 or less (script).
2. Drowning damage needs `e > B`: **no puppet is hurt before its breath period has passed**; at `B = 5 s` the first hit is at `e = 6 s` (the step that crosses it).
3. The three inhale sounds partition the held fraction `[0, 1]` into `[0, 0.2)`, `[0.2, 0.8)`, `[0.8, 1]`.
4. All periodic events fire at most once per step.

## Open questions

1. ~~The fluid's drag~~ answered (section 1a, T07-067).
2. **Run-time check** of the periods (3 s bubbles, 2 s warning, 1 s damage), the 0.99 threshold and the damage per second on the running original: **T01-270** (with T01-146).
3. The contents of the sound and effect schemes named here (`Diving`, `DiveIn`, `DiveOut`, `Inhale*`, `UnderWaterBubbles`, `Drown`): T01-057 (schemes) and the audio specs.
4. The co-op scaling of `GetNominalHealth` (`puppet-entity-classes.md` section 7): T01-140.

## Test vectors

From `tools/re/legged_diving_verify.py`, step 1/30 s, breath period 5 s, a puppet that goes under water at `e = 0` and stays:

- **Bubbles** at e = 3, 6, 9, 12 s. **Warning** (`r > 0.6666`, i.e. `e > 3.333`): at e = 4, 6, 8, 10, 12 s. **Drowning damage** at e = 6, 7, 8, 9, 10, 11, 12 s: at nominal health 100 -> **10 per hit** (dead at e = 15 s from 100 health if never healed: ten hits); 96 -> 9; 5000 (a boss) -> 500; 9 -> 0.
- **Player** (breath 60 s, health 100): warning from e = 40.0 s (the first even second at or above 39.996 is 40), damage from e = 61 s, 10 per second.
- **Inhale choice:** held fraction 0.0 -> `InhaleEasy`; 0.19 -> `InhaleEasy`; 0.2 -> `InhaleMedium`; 0.79 -> `InhaleMedium`; 0.8 -> `InhaleHard`; 1.0 -> `InhaleHard`. Surfacing after 1.5 s with `B` = 5 s: `r` = 0.3 -> `InhaleMedium`; after 4.5 s: 0.9 -> `InhaleHard`; after 0.5 s: 0.1 -> `InhaleEasy` (the exact boundaries 1.0 s and 4.0 s are float-rounding cases: not asserted).
- **Dip content:** `PP_STAND` -> 0; `PP_SWIM` -> 2; `PP_DIVE` -> 2; `PP_FLY` -> 1.
- **Thresholds:** ratios `f0 = 0.98`, `f = 0.995` start the dive; `f0 = 0.995`, `f = 0.99` (not below 0.99) do **not** end it; `f = 0.989` does.
