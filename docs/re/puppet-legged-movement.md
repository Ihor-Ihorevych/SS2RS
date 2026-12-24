# The movement step of legged puppets

- **Roadmap task:** T01-141 (partly), with T01-384, T01-269, T01-436
- **Author:** @Alrighter/agent · **Reviewer:** _none yet (T01-049)_
- **Confidence:** **medium** for the rules (one reading of `CLeggedPuppetEntity::LerpToDesiredVelocityAndLook` and the floor part of `CPuppetEntity::OnStep`); **medium-low** where marked. Nothing was run.

Prerequisites: [`puppet-legged-classes.md`](puppet-legged-classes.md), [`puppet-record-members.md`](puppet-record-members.md) section 8, [`bouncer-motor-joint-rules.md`](bouncer-motor-joint-rules.md) section 2.

## Summary

What a walking puppet does each step with its **desired tempo** (a vector: x sideways, y up or down, z forward) and its look direction: pose, jump, forces of the motion joint, turning.

## Evidence

Read: `LerpToDesiredVelocityAndLook` (member names partly from its debug print-outs), `DoJump`, `ResetAirControl`, the air-control getters of the legged and the player puppet, the floor test of `CPuppetEntity::OnStep`, `ResetTouchingData`, `OnHullTouched`. **A number is given only where the constant is the same stored one that another rule already states; otherwise "value not read".** Not read: the code that turns a goal point into a desired tempo.

## Layout / rules

### 1. Floor contact

- Each step the puppet keeps the contact whose normal points most downward (the normal is stored pointing from the puppet into the surface; it is reset to straight up, that is "no floor"). It also keeps that contact's body and material.
- **The puppet touches the floor** when the downward part of that normal is at least the cosine of a slope limit (a virtual getter, not identified). Each such step stores the time of the last floor touch; "has touched the floor at least once" is remembered.

### 2. Pose

A puppet sitting in a ride is moved by its seat; the step does nothing else.

**Goal-point walkers have no vertical wish:** with move type `MT_GOAL_POINT` and no `MA_FLY` the desired y is set to 0 before every test below, so such a puppet neither jumps nor crouches through this step (the three-dimensional drive direction of section 4 is taken before that). Otherwise, first match:

1. Ability `MA_FLY`: `PP_FLY`.
2. `MA_SWIM`, fluid ratio above 0.99, density at least 1000: `PP_DIVE`.
3. `MA_SWIM`, ratio above 0.5, density at least 1000: `PP_SWIM`.
4. Not touching the floor: the pose stays until **0.5 s** have passed since the last floor touch, then `PP_FALL`.
5. Touching the floor, and already crouching or the desired y is below 0.01: **crouch** when y is below a negative limit (value not read), else **stand**, but standing only more than **0.25 s** after the last jump.
6. Touching the floor and y at least 0.01: a jump (section 3). While the jump is not re-armed, a puppet that was in the air becomes `PP_STAND` and resets its air control.

A forced moving-animation pose (`en_mapDesiredPose`) overrides the result while the puppet touches the floor.

**Leaving the crouch:** before standing up, a ray is cast from the crouched view origin to the standing one; if something is hit, the puppet stays crouched. Crouch and stand switch the mechanism (collision shape).

**Landing:** a change from fall to stand plays a scheme sound when enough time has passed since the last jump (value not read) and more than 0.5 s since another stored time (not identified). Leaving the fall pose sets the air-control velocity multiplier back to 1.

### 3. Jump

- **Re-arm:** a step in which the desired y is below 0.01 arms the next jump.
- **Trigger:** touching the floor, not crouching, desired y at least 0.01, armed, and the floor body does not belong to the carried object.
- **Effect:** vertical velocity := `max(current vertical velocity, jump multiplier x lpbp_fJumpUpVelocity x desired y)`; the horizontal velocity is unchanged. The pose becomes `PP_FALL` at once, the jump is disarmed, the jump time and the "air control desired" time are set, and the air-control period and factor are taken from the two getters (`bouncer-motor-joint-rules.md` section 2). A jump sound plays when y is at least a limit (value not read).
- **From the water:** in the swim pose, y at least 0.01 and more than **1.0 s** since the last jump gives the same vertical velocity; the pose stays swim and the desired y is set to 0. No re-arm is needed.

### 4. Speed and forces

- Wished speed = `GetDesiredMovingSpeed` (`puppet-moving-anim.md` section 6), **halved while crouching**. Above 0.01 the puppet "desires moving".
- **Thrust** is added when it desires moving and either the desired y is above a limit (value not read) or `CanAddHorizontalThrustInDirection` allows the direction (move type `MT_DRIVE_STEER_LOOK`: always). The joint's target speed is the wished speed with thrust and 0 without.
- **Axes:** swimmers, divers and fliers drive the joint in three dimensions. On land the direction is horizontal, and on the floor, more than 0.2 s after a jump, its part along the floor normal is removed (the walk follows the slope). A swimmer whose desired y is above the sine of a stored angle (value not read) drives horizontally only.
- **Forces:** acceleration = mass x `pep_fAcceleration` x the puppet's multiplier x the band's; braking the same with `pep_fDecceleration`. In the two-dimensional case:
  - on the floor, both x `2 x k x n`, `n` = the downward part of the floor normal; `k` = (the friction number of the floor's material, `CMaterialAttributes.2`, or **0.707** when the contact has no material) x **0.707** (read from the game module's data, T09-800; 0.5 is only the value of `k` kept while nothing was touched). On flat ground without a material the factor is about 1; on grass (0.983) 1.39, on stone (0.775) 1.10, on ice (0.173) 0.24. Ported: `ss2-game::inertia::floor_grip`;
  - off the floor, the air-control rule of `bouncer-motor-joint-rules.md` section 2;
  - a puppet that never touched the floor gets 0 for both.

### 5. Turning

- **Cones:** `lpbp_fMaxLookAroundAngleH` and `...P` (degrees). Both are 0 while two members are both set (T01-267, **medium**): the "no turning" flag (set by a leap until `GenLeapStartRotate`, and by `CalculateDesiredTempoAndLookDir` while the puppet turns towards a direction 1 degree or more off) and a second one that is set by default, cleared by `OnBeginCGS` and set again by `OnEndCGS` (so it is clear during a consecutive generic shooting). The look of a rider (`LerpToDesiredLookRider`) uses the same test.
- **Front heading** turns towards the desired front by at most the turn speed (environment record range blended by `en_fRnd`, moving or standing pair, x its multiplier, x the turning multiplier that a leap sets to 0) x the step. With move type `MT_GOAL_POINT` the snap window is 0.05 s. With `MT_DRIVE_STEER_LOOK` the sideways part of the desired tempo steers the heading.
- **Drawn model:** follows the front heading at `lpbp_fRenderableRotationOverride` degrees per second when that is 0 or more, else at the global game parameter. The relative look, clamped to the cones, goes to the spine adjuster.
- **Move direction** (animation): moving, from the quadrant; standing, "stop", "turning left" or "turning right" by the size and sign of the model's turn this step (limits not read).

### 6. Water

Entering, leaving or changing between the water poses sets the mechanism's buoyancy multiplier (one stored factor times: a swim value, a dive value equal to the density limit 1000, or a third value for the rest; only the 1000 was identified) and switches the mechanism, keeping the velocity except from dive to swim.

## Invariants

- In two-dimensional movement there are no forces in the air without air control (fliers, swimmers and divers skip that rule). A crouching puppet cannot jump from the ground.

## Open questions

1. **Goal point to desired tempo** (steering, feelers, run-through points, when `OnGoalPointReached` fires): not in this function (T01-141).
2. **The constants** marked "value not read", the slope getter and the second cone-closing member.

## Test vectors

- Floor factor with `k` = 0.6 and `n` = 0.8: `2 x 0.6 x 0.8` = 0.96.
- Desired (0, 1, 0), jump velocity 10, multiplier 1, current vy -2: new vy 10. Current vy 12: stays 12.
- Walking off a ledge: still `PP_STAND` after 0.4 s, `PP_FALL` after 0.5 s.
