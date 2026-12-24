# The movement step of legged puppets

- **Roadmap task:** T01-141, with T01-384, T01-269, T01-436
- **Author:** @Alrighter/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **medium** for the rules (one reading of `CLeggedPuppetEntity::LerpToDesiredVelocityAndLook` the floor part of `CPuppetEntity::OnStep`, `CalculateDesiredTempoAndLookDir` and `AdjustDesiredTempoWhenCantStrafeHorizontally`); **medium-low** where marked. Nothing was run.

Prerequisites: [`puppet-legged-classes.md`](puppet-legged-classes.md), [`puppet-record-members.md`](puppet-record-members.md) section 8, [`bouncer-motor-joint-rules.md`](bouncer-motor-joint-rules.md) section 2.

## Summary

What a walking puppet does each step with its **desired tempo** (a vector: x sideways, y up or down, z forward) and its look direction: pose, jump, forces of the motion joint, turning.

## Evidence

Read: `LerpToDesiredVelocityAndLook` (member names partly from its debug print-outs), `DoJump`, `ResetAirControl`, the air-control getters of the legged and the player puppet, the floor test of `CPuppetEntity::OnStep`, `ResetTouchingData`, `OnHullTouched`. Constants were read from the data of the game module; member names are those of its member tables. Section 7 adds `CalculateDesiredTempoAndLookDir`, `AdjustDesiredTempoWhenCantStrafeHorizontally`, `GetMaxJumpSlopeAngle` and the goal-point setters.

## Layout / rules

### 1. Floor contact

- Each step the puppet keeps the contact whose normal points most downward (the normal is stored pointing from the puppet into the surface; it is reset to straight up, that is "no floor"). It also keeps that contact's body and material.
- **The puppet touches the floor** when the downward part of that normal is at least the cosine of a slope limit, `GetMaxJumpSlopeAngle`: the body parameters' `lpbp_fMaxValidSlopeForJump` degrees, or 45 degrees for a puppet without them. Each such step stores the time of the last floor touch; "has touched the floor at least once" is remembered.

### 2. Pose

A puppet sitting in a ride is moved by its seat; the step does nothing else.

**Goal-point walkers have no vertical wish:** with move type `MT_GOAL_POINT` and no `MA_FLY` the desired y is set to 0 before every test below, so such a puppet neither jumps nor crouches through this step (the three-dimensional drive direction of section 4 is taken before that). Otherwise, first match:

1. Ability `MA_FLY`: `PP_FLY`.
2. `MA_SWIM`, fluid ratio above 0.99, density at least 1000: `PP_DIVE`.
3. `MA_SWIM`, ratio above 0.5, density at least 1000: `PP_SWIM`.
4. Not touching the floor: the pose stays until **0.5 s** have passed since the last floor touch, then `PP_FALL`.
5. Touching the floor, and already crouching or the desired y is below 0.01: **crouch** when y is below **-0.5**, else **stand**, but standing only more than **0.25 s** after the last jump.
6. Touching the floor and y at least 0.01: a jump (section 3). While the jump is not re-armed, a puppet that was in the air becomes `PP_STAND` and resets its air control.

A forced moving-animation pose (`en_mapDesiredPose`) overrides the result while the puppet touches the floor.

**Leaving the crouch:** before standing up, a ray is cast from the crouched view origin to the standing one; if something is hit, the puppet stays crouched. Crouch and stand switch the mechanism (collision shape).

**Landing:** a change from fall to stand plays a scheme sound when more than **0.4 s** have passed since the last jump and more than **0.5 s** since another stored time (by its place `en_tmBorn`, medium-low). Leaving the fall pose sets the air-control velocity multiplier back to 1.

### 3. Jump

- **Re-arm:** a step in which the desired y is below 0.01 arms the next jump.
- **Trigger:** touching the floor, not crouching, desired y at least 0.01, armed, and the floor body does not belong to the carried object.
- **Effect:** vertical velocity := `max(current vertical velocity, jump multiplier x lpbp_fJumpUpVelocity x desired y)`; the horizontal velocity is unchanged. The pose becomes `PP_FALL` at once, the jump is disarmed, the jump time and the "air control desired" time are set, and the air-control period and factor are taken from the two getters (`bouncer-motor-joint-rules.md` section 2). A jump sound plays when y is at least **0.75**. (T09-833, data: of the enemies only the Kleer's and the KungFu zombie's sound schemes hold a `Jump` entry and none holds `Land`; a goal-point walker never gets here, section 2; a leap and the obstacle auto-jump set the velocity themselves and say nothing.)
- **From the water:** in the swim pose, y at least 0.01 and more than **1.0 s** since the last jump gives the same vertical velocity; the pose stays swim and the desired y is set to 0. No re-arm is needed.

### 4. Speed and forces

- Wished speed = `GetDesiredMovingSpeed` (`puppet-moving-anim.md` section 6), **halved while crouching**. Above 0.01 the puppet "desires moving".
- **Thrust** is added when it desires moving and either the desired y is above **0.1** or `CanAddHorizontalThrustInDirection` allows the direction (move type `MT_DRIVE_STEER_LOOK`: always). The joint's target speed is the wished speed with thrust and 0 without.
- **Axes:** swimmers, divers and fliers drive the joint in three dimensions. On land the direction is horizontal, and on the floor, more than 0.2 s after a jump, its part along the floor normal is removed (the walk follows the slope). A swimmer whose desired y is above the sine of **-30 degrees** (-0.5) drives horizontally only.
- **Forces:** acceleration = mass x `pep_fAcceleration` x the puppet's multiplier x the band's; braking the same with `pep_fDecceleration`. In the two-dimensional case:
  - on the floor, both x `2 x k x n`, `n` = the downward part of the floor normal; `k` = (the friction number of the floor's material, `CMaterialAttributes.2`, or **0.707** when the contact has no material) x **0.707** (read from the game module's data, T09-800; 0.5 is only the value of `k` kept while nothing was touched). On flat ground without a material the factor is about 1; on grass (0.983) 1.39, on stone (0.775) 1.10, on ice (0.173) 0.24. Ported: `ss2-game::inertia::floor_grip`;
  - off the floor, the air-control rule of `bouncer-motor-joint-rules.md` section 2;
  - a puppet that never touched the floor gets 0 for both.

### 5. Turning

- **Cones:** `lpbp_fMaxLookAroundAngleH` and `...P` (degrees). Both are 0 while two members are both set (T01-267, **medium**): `en_bLookAhead` (set by a leap until `GenLeapStartRotate`, and by `CalculateDesiredTempoAndLookDir` while the puppet turns towards a direction 1 degree or more off) and `en_bLookAheadAllowed`, set by default, cleared by `OnBeginCGS` and set again by `OnEndCGS` (so it is clear during a consecutive generic shooting). The look of a rider (`LerpToDesiredLookRider`) uses the same test.
- **Front heading** turns towards the desired front by at most the turn speed (environment record range blended by `en_fRnd`, moving or standing pair, x its multiplier, x the turning multiplier that a leap sets to 0) x the step. With move type `MT_GOAL_POINT` the snap window is 0.05 s. With `MT_DRIVE_STEER_LOOK` the sideways part of the desired tempo steers the heading.
- **Drawn model:** follows the front heading at `lpbp_fRenderableRotationOverride` degrees per second when that is 0 or more, else at the global game parameter. The relative look, clamped to the cones, goes to the spine adjuster.
- **Move direction** (animation): moving, from the quadrant; standing, "stop", "turning left" or "turning right" by the model's turn this step: within **0.001 rad** either way is stop, more is a left turn, less a right turn.

### 6. Water

Entering, leaving or changing between the water poses sets the mechanism's buoyancy multiplier (**500 / 1200** in the swim pose, **1000 / 1200** in the dive pose, **1** otherwise) and switches the mechanism, keeping the velocity except from dive to swim.

### 7. Goal point to desired tempo and look

`CalculateDesiredTempoAndLookDir` (read in full, **medium**). The goal part runs only for move type `MT_GOAL_POINT` while the goal is not reached. All distances leave the height out unless `MovingIn3DArea`. `P` = place, `v` = current speed, `a` = current deceleration, `G` = goal, `F` = place when the goal was given (`en_vPosWhenGPIsSet`).

- **Giving a goal** (`GoalPointCommonReset`): the goal already set changes nothing. A point within **0.01 m** of the last reached goal, with the puppet within **half of its current nominal speed** (metres) of it, stops the puppet and reports "already there". Else it is stored with `F`, braking and rotating cleared. `SetRunTroughPoint` also sets pass-through and clears rotate-on-point; `SetRotatedGoalPoint` sets rotate-on-point with an Euler rotation and clears pass-through.
- **Pass-through point:** reached when `|P - F| + s x dt > |G - F|` and `P - F` is within **30 degrees** of `G - F`. `s` is **not** the speed for a puppet with parameters: it is picked by the enemy size class `mpp_esEnemySize`, 0 to 5 = **0.5, 1, 2.5, 5, 10, 25** m/s (other values 5); without parameters `s = v`. `OnGoalPointReached` is called at once. If the brain gives no new goal there, the goal part is skipped from then on and the last desired tempo stays (only move type `MT_NONE` and `StopMoving` clear it): **the puppet keeps walking the same way**.
- **Stop point:** braking begins when the distance left is under `max(0.1 x v, v x v / (2 x a))`: the puppet stops moving (`StopMoving`) and the time is stored. When more than `v / a` seconds (at the speed of that step) have passed: with rotate-on-point, a puppet that can rotate in place (legged ones can) and a front **heading** **1 degree** or more off the asked one, the rotation is forced as look direction until it is under 1 degree; then the goal is reached, `OnGoalPointReached` is called.
- **Steering:** the desired tempo is the unit vector from `P` to `G` (unchanged when shorter than 1.2e-7). The desired look follows it: pitch `asin(y)`, heading `atan2(-x, -z)` (0 when `|y|` is above 0.99), plus `en_fPitchAddedToDesiredLookDirEul`. There is no path finding here; obstacles are the feelers' work (`puppet-entity-classes.md` section 5.1), routes the movers'.
- **Cannot strafe sideways, with `ma_bUseSteeringRadius`:** section 7.1.
- **3D movers** (swimmers, fliers), goal ahead of the front and the body moving forward: each part of the tempo in the body frame is divided by that axis's top speed (without sideways strafing: the level part by the forward speed) and made a unit vector again, so the velocity keeps the direction to the goal (`puppet-vehicle-classes.md`).
- **After that, for every move type:** a look target (`en_henLookTarget`) replaces the look direction with the one from the own view origin to the target's. While look-ahead is on and allowed (both flags of section 5) the look is the tempo's direction, or the front when the tempo is 0.01 or shorter. A forced look direction (`en_bForceDesiredLookDir`) overrides everything.

#### 7.1 Minimum steering radius

(**medium-low**) `AdjustDesiredTempoWhenCantStrafeHorizontally`, not during braking. `r = en_fMinSteerR x 1.15` while moving forward, `x 1.5` otherwise. Two circles of radius `r` lie beside the puppet (height left out), centres `1 + r` m to the left and right of its front. A goal inside either one cannot be turned to:

- with `ma_bSlowDownWhenGPIsInSteerR`: the puppet is flagged as slowing down to reach the goal for **0.8 s**: `CalculateMovingAndRotatingRatio` then zeroes the level part of the wanted movement, so it turns while losing speed (the hovercraft step brakes on the same flag);
- else, when the puppet may not move backwards or moves in 3D: for **0.5 s** it drives along its front, away from the goal's circle, instead of at the goal;
- else (it may back up): for **1.0 s** it wants to go backwards, and once it no longer moves forward the tempo is the reverse of the direction to the goal.

`en_fMinSteerR` starts at 10 m, then `ma_fInitialSteerRadius` of the parameters. With `ma_bAdjustSteeringRadius`, a puppet that cannot strafe and whose wanted heading turn is at the limit (`ma_fHeadingAngleForMaxSteering`) measures it (`AdjustMinSteeringRadius`): after more than **0.2 s** of that without a break, at most every **0.1 s**, `R = |linear velocity| / |angular velocity|`; the first value over a zero radius is taken whole, later ones move `en_fMinSteerR` by **0.01** of the difference.

**Ours (T09-849):** the radius is measured the same way, from our heading's turn rate, for the two shipped aircraft that ask for it.

**The turn command near its end** (T09-858, medium: the puppet's moving and rotating ratio and the aircraft's movement step read in the game module): the commanded turn speed is the top one times `min(1, angle left / ma_fHorAngleForMaxSteering)`, heading and pitch each with its own angle (`ma_fPitchAngleForMaxSteering`); an angle of 0 leaves the top speed. **Who uses it (T09-858, medium: the virtual table slot of the ratio and every call of it, read in the game module):** only the movement steps of the **aircraft**, the **hover craft** and the **wheeled vehicle** call it (the hover craft not in the mode that takes the rider's own input). The legged, turret, rolling ball and dummy steps do not, and none of them reads the two angles: walkers, turrets and balls do not ease their turn. The heading command also stops while the pitch left is over 81 degrees, a fixed number. Ours eases the aircraft's heading; a hover craft or wheeled vehicle only turns here when the player steers it (its own motors) or a script drives it along markers (it faces the goal at once).

**In the data (T09-815):** no walking enemy sets `ma_bUseSteeringRadius`. The non-strafers that do are aircraft, `dropship_mental.ep` and `simba_bomber.ep`, both with `ma_bSlowDownWhenGPIsInSteerR`.

## Invariants

- In two-dimensional movement there are no forces in the air without air control (fliers, swimmers and divers skip that rule). A crouching puppet cannot jump from the ground.

## Open questions

1. The member of the floor's material that replaces 0.707 in `k` (not identified).

## Test vectors

- Floor factor with `k` = 0.6 and `n` = 0.8: `2 x 0.6 x 0.8` = 0.96.
- Desired (0, 1, 0), jump velocity 10, multiplier 1, current vy -2: new vy 10. Current vy 12: stays 12.
- Walking off a ledge: still `PP_STAND` after 0.4 s, `PP_FALL` after 0.5 s.
- Run-through: `F` = (0,0,0), `G` = (10,0,0), size class 3, `dt` 0.05: reached when the puppet, straight on the way, is beyond 9.75 m.
- Stop: `v` = 10, `a` = 20: braking from `max(1.0, 2.5)` = 2.5 m, reported 0.5 s later.
