//! A **provisional** walking controller (slice of T07-005 for the playable MVP; RFC 0013).
//!
//! The numbers in [`WalkConfig::PROVISIONAL`] are the original's stored single-player movement
//! constants where `docs/re/player-movement-constants.md` (T01-410) has them, and guesses where it does not
//! (each field says which). They are not measurements of the running game: those come from T01-024, and this
//! controller is then replaced or retuned. The original's air control is modelled as its code reads (T07-086, "Air
//! control" below); its separate movement formula is not.
//!
//! The body is one capsule standing along +Y from `radius` to `height - radius` above the feet (T07-047;
//! it was three stacked spheres, which left gaps a thin ledge could slip into), swept against the static
//! world of a [`SpatialQuery`]. [`Walker::step`] is a pure function of
//! (state, input, world, dt): it runs fixed substeps of [`SUBSTEP`] seconds and carries the
//! remainder to the next call, so frame rate does not change the path. No clock, no hash maps.
//!
//! **Steps and ledges** (T09-289). The original moves the player as a rigid body: it has no step-up
//! and no snap down a ledge (`ma_fStepUpHeight2` and `ma_fStepDownHeight` are the path service's).
//! What its round bottom cannot ride over is climbed by the **auto-jump**
//! (`CLeggedPuppetEntity::AutoJump`, read in the decompiled game code; the same rules as the
//! puppets' in `ss2_game::ground`): on the ground, the move keys towards a face met, not crouched,
//! the jump key not held and a second after the last jump, rays go up as high as the full jump,
//! `jump^2 / 2g`, forward 1.5 times as far as the face, and down again; the body jumps with the
//! speed that reaches the top found times 1.1, at most the full jump (nothing found: the full
//! jump). Walking off a ledge is a fall. **Stand-ins** for the solver's rolling over edges: a low
//! riser is walked up ([`WalkConfig::step_height`]) and a shallow drop followed down
//! ([`WalkConfig::step_down`]), with the eye trailing the body ([`EYE_STEP_TIME`]).
//!
//! **Slopes** (T07-085). Ground is any surface up to 60 degrees ([`WalkConfig::max_slope_cos`], the
//! stored jump slope: the original's contact handler gives a face to the auto-jump only when it is
//! steeper than that, so a shallower one is ground its rigid body climbs by itself). The walker's
//! move follows the ground it stands on, so that it keeps its ground speed up and down a hill
//! (horizontally, as a velocity motor holds the wished velocity); the climb costs the slope's share
//! of gravity out of the acceleration (`g tan(slope)` against the measured 47, so a slope past 57
//! degrees is climbed only slowly). Before T07-085 the move was horizontal and was clipped against
//! the slope every substep: past 15 degrees the walker crept (1 m/s on 30 degrees), and the face
//! between 45 and 60 degrees was a wall that was neither climbed nor jumped. **Stand-in**: the
//! solver's friction and force limit are not modelled; the 60 degrees and the cost are derived from
//! the numbers, not measured on the running original.
//!
//! **Air control** (T07-086). The original's motion joint has **no force in the air** (a body that is
//! not touching the floor neither steers nor brakes) except while a window is open: the feet left the
//! floor, or the body jumped, less than [`WalkConfig::air_control_period`] (0.5 s) ago, **and** it
//! pushed (a move key down) in the air more than [`AIR_PUSH_LEAST`] (0.2 s) after it left the floor.
//! A jump counts as a push at the take-off, so a jump steers from 0.2 s on at the earliest, and a
//! body that walks off a ledge or falls for longer than the window cannot be steered at all. Inside
//! the window the force limits are the stored land numbers times the factor 0.5
//! ([`WalkConfig::air_accel`], [`WalkConfig::air_brake`]), through the same motion-joint model as the
//! water's (`motor_towards`). A body that has no floor to count from (in the water, or before its first
//! landing) has the window only after a jump. **Stand-in**: the rates (the stored numbers one for
//! one, not measured).
//! A config with `air_control_period` zero (a driven ride's) steers in the air the whole time.
//!
//! **The window's own numbers** (T07-089). The window has three numbers: period, factor (times the
//! land force limits) and a multiplier of the wished speed while the body steers
//! ([`AirControl`]). An ordinary body has 0.5 s, 0.5 and 1. A jump from the ground while the
//! "serious jump" power-up is on ([`WalkInput::air_power_up`]: 5 s, 0.5, 2.2) takes its period and
//! factor for that flight, and while the power-up is on the wished speed in the open window is
//! multiplied by its 2.2 (read every step). A launch pad's throw ([`Walker::launch`]) hands the
//! body the pad's three (`10000` s is the whole flight, a factor of 0 is no steering at all, 0 s no
//! window). The jump's and the pad's numbers last until the body lands (or enters water), and a
//! walk off a ledge uses the ordinary ones. **Not modelled**: the world info's per-level
//! override of the ordinary period and factor.
//!
//! **A jump needs a fresh key press** (T07-088): the original arms the next jump only once the jump wish
//! has been let go since the last one, so holding the key gives one jump, not a hop on every landing.
//! The latch re-arms on any frame without the wish and is spent by a jump from the ground; the water
//! jump and the auto-jump keep their own gaps and do not touch it.
//!
//! **T09-007** adds four things on top of T07-030's walk/jump: **crouch** (the capsule shrinks to
//! [`WalkConfig::crouch_height`] while [`WalkInput::crouch`] is held and the eyes drop to
//! [`WalkConfig::crouch_eye_height`], `docs/re/player-movement-constants.md`'s stored 0.7, data,
//! high; standing back up is refused — stays crouched — while a short upward probe finds no room,
//! since no walkable-slope-style constant for "how far up must be clear" exists in the data either);
//! **sprint** ([`WalkInput::sprint`], ×[`WalkConfig::sprint_multiplier`] on the ground speed,
//! mirroring `ss2_game::player_view`'s own sprint factor, gated off while crouched exactly as
//! `docs/re/player-movement-constants.md`'s `GetSpeedMultiplier` reading describes — real
//! single-player defaults this off at the game-rule level, `sgp_bEnableSprinting` = 0,
//! `docs/re/console-config.md`, which this crate has no game-rules layer to gate on yet); a
//! **footstep event stream** ([`Walker::footsteps`], distance-accumulated while grounded and
//! moving, so cadence scales with speed and nothing fires while airborne; the distances are those
//! of the original's move animations, [`crate::stride`], T06-047); and a **fall-height measurement**
//! ([`Walker::landed_fall_height`], the drop from the airborne peak to the landing) for
//! `ss2_game::fall_damage`'s hook — `docs/re/puppet-damage.md` found no fall-damage formula to
//! reproduce, so that hook always returns `None`.
//!
//! ## Water (T07-018)
//!
//! When [`WalkInput::fluid`] names the water over the feet, the body measures every substep how
//! much of it is under the surface ([`FluidColumn::ratio`], over the player's hull of
//! [`WalkConfig::fluid_height`]) and takes the original's **poses** from that fraction (the
//! legged movement step, read in the decompiled game code; `docs/re/puppet-legged-diving.md`
//! section 1): **diving** over [`DIVE_RATIO`], **swimming** over [`SWIM_RATIO`], in a fluid at
//! least as dense as [`SWIM_DENSITY`] and for a body that can swim; under that it walks (wades) as
//! on land, at the land speed. Off the ground it keeps a water pose for [`POSE_HOLD`] after the
//! water last held it, so a body bobbing at the swimming line does not flicker out of it.
//!
//! In a water pose the body moves at the water record's speed ([`WalkConfig::swim_speed`])
//! along the look: swimming, the look's pitch counts only once it is more than 30 degrees down
//! (looking down dives); diving it always counts. [`WalkInput::rise`] (the jump and crouch keys)
//! moves up and down along the look's up. Swimming, an upward wish is not a swim: it is a **jump**
//! out of the water at the land jump speed, at most once a second ([`SWIM_JUMP_GAP`]); a downward
//! one dives. **Buoyancy** follows the original's per-pose body density (the mechanism's buoyancy
//! multiplier: 500 swimming, 1000 diving, against the 1200 it was made for): a swimmer floats with
//! half of the body under (the surface at the hull's middle, the eyes 0.4 m over it), a diver
//! neither sinks nor rises. Coming up from a dive into the swimming pose stops the body, as the
//! original's mechanism swap does. **The motion joint (T07-075, code, high).** The original drives
//! the body with a velocity motor along the wished direction whose force limits are the water
//! record's acceleration (50, pushing along the wish) and deceleration (10, braking), and two side
//! rows that bring any speed across the wish to nothing within the deceleration's limit
//! (`motor_towards`). So speed builds along the wish at 50 per second, but an overshoot, a drift
//! across the wish (the old heading after a turn) and the whole speed with no wish fade at only 10
//! per second; the top speed stays the record's 6. That the solver realises the limits one for
//! one is a **stand-in** (the land record's 75 and 45 were measured as about 47 and 57 on land,
//! with the ground in contact, so the factor between force and rate there is not 1; none was
//! measured in the water). Also a stand-in: the float is damped by a drag of [`WATER_DRAG`] per
//! second that is not in the data. The original's fluid contact takes `exp(-k x step)` of every
//! body's speed (`ss2_game::fluids::damping_over`, T07-095; 0.85 per second in common water); the
//! player keeps the stand-in, since how its motion joint and that factor add up over a swimmer's
//! bobbing was not measured. A blocked swimmer steps up onto a
//! ledge, so a bank up to [`WalkConfig::swim_step_height`] over the swimmer's feet is climbed
//! (**stand-in**).
//!
//! **The swimmer's hull (T07-066).** In the water poses the original swaps the player's
//! mechanism for its `Swimming` template (data, high): the upright capsule and a second one
//! turned to lie along the heading, as long and as wide as the upright one, its middle at half
//! the height over the feet. The body therefore stops a half body length (about 1 m) off a wall
//! or bank it meets, not a radius; the body's cast sweeps the lying part as a row of spheres. The
//! bank climb then carries the body that far on in one go (**stand-in**), and the original's
//! **auto-jump**, which the code does not bar in the water poses, jumps a swimmer out at a ledge
//! the climb cannot take (move keys held, the jump key not, once a second). The lying capsule
//! does not follow the look's pitch, as the original turns the body by its heading alone (the
//! pitch bends the drawn spine only).
//!
//! The eye follows the pose: [`WalkConfig::swim_eye_height`] and
//! [`WalkConfig::dive_eye_height`] in the water, and every change of the eye's height, crouching
//! included, is a straight blend over [`EYE_BLEND`] (the player's view-origin interpolator).
//!
//! ```
//! use ss2_core::math::{Vec2, Vec3};
//! use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
//! use ss2_physics::query::{PhysMaterialId, QueryWorld};
//! use ss2_physics::spatial::TriMesh;
//!
//! // A floor: two triangles at y = 0.
//! let v = [Vec3::new(-9.0, 0.0, -9.0), Vec3::new(9.0, 0.0, -9.0),
//!          Vec3::new(9.0, 0.0, 9.0), Vec3::new(-9.0, 0.0, 9.0)];
//! let mut world = QueryWorld::new();
//! world.set_static(TriMesh::new(&v, &[0, 2, 1, 0, 3, 2]).unwrap(), vec![PhysMaterialId(0); 2]).unwrap();
//!
//! let cfg = WalkConfig::PROVISIONAL;
//! let mut walker = Walker::new(Vec3::new(0.0, 1.0, 0.0));
//! let input = WalkInput { wish: Vec2::new(0.0, 1.0), ..WalkInput::default() };
//! for _ in 0..60 {
//!     walker.step(&world, &cfg, Vec3::new(0.0, -30.0, 0.0), &input, 1.0 / 60.0);
//! }
//! assert!(walker.grounded && walker.position.z < -3.0);
//! ```

use ss2_core::math::{Vec2, Vec3};

pub use crate::fluid::FluidColumn;
use crate::geometry::Ray;
use crate::query::{ColliderId, Hit, PhysMaterialId, QueryFilter, Shape, SpatialQuery};
use crate::spatial::Layers;

/// Over this fraction of the body in the water, it dives (the legged movement step, T07-018).
pub const DIVE_RATIO: f32 = 0.99;
/// Over this fraction, it swims.
pub const SWIM_RATIO: f32 = 0.5;
/// The least density of a fluid that can be swum in.
pub const SWIM_DENSITY: f32 = 1000.0;
/// How long off the ground a body keeps its water pose after the water last held it, seconds.
pub const POSE_HOLD: f32 = 0.5;
/// The least time between two jumps out of the water (and since a jump on land), seconds.
pub const SWIM_JUMP_GAP: f32 = 1.0;
/// Swimming, the look's pitch moves the body only once it is lower than this, radians (-30°).
pub const SWIM_FLAT_PITCH: f32 = -std::f32::consts::FRAC_PI_6;
/// The least upward wish that is a jump out of the water.
const UP_WISH: f32 = 0.01;
/// The body's density in the swimming pose: the buoyancy multiplier's 500 (of the 1200 the
/// mechanism was made for).
const SWIM_BODY_DENSITY: f32 = 500.0;
/// The body's density in the diving pose: 1000.
const DIVE_BODY_DENSITY: f32 = 1000.0;
/// **Stand-in**: how fast the water damps the floating player's vertical speed, per second of
/// full submersion (not the fluid's own factor, see the module docs).
pub const WATER_DRAG: f32 = 12.0;
/// The vertical acceleration (upward positive, metres per second squared) of a body in a water
/// pose: gravity of magnitude `gravity` against the lift of a fluid of `density` with the fraction
/// `ratio` of the body under it. The body's own density is the pose's (500 swimming, 1000 diving),
/// so a swimmer floats half under in water and a diver wholly under it neither sinks nor rises.
/// The player and a swimming puppet share it (the original sets the same buoyancy multiplier).
#[must_use]
pub fn buoyancy_lift(gravity: f32, ratio: f32, density: f32, diving: bool) -> f32 {
    let body = if diving {
        DIVE_BODY_DENSITY
    } else {
        SWIM_BODY_DENSITY
    };
    gravity * (ratio * density / body - 1.0)
}

/// How long the eye takes to move to the height of a new pose, seconds.
pub const EYE_BLEND: f32 = 0.1;

/// What the water makes of the body (T07-018, module docs "Water").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum WaterPose {
    /// Not in the water, or only wading: walking.
    #[default]
    Land,
    /// Swimming at the surface.
    Swim,
    /// All under.
    Dive,
}

/// The auto-jump looks for the top it lands on this many times as far as the face it met.
const AUTO_JUMP_LOOK_AHEAD: f32 = 1.5;
/// The auto-jump's speed is the one that reaches the top found, times this.
const AUTO_JUMP_OVERSHOOT: f32 = 1.1;
/// A top less than this above the feet is not jumped onto, metres; also the least the keys must
/// point towards the face (a cosine).
const AUTO_JUMP_LEAST: f32 = 0.01;
/// Seconds after any jump before the next auto-jump.
pub const AUTO_JUMP_GAP: f32 = 1.0;
/// An auto-jump of at least this share of the full jump is one the player is heard to make.
pub const LOUD_AUTO_JUMP: f32 = 0.75;
/// **Stand-in**: the auto-jump's rays start this far over the feet, and the ray down ends this far
/// under them, metres.
const AUTO_JUMP_RAY_LIFT: f32 = 0.02;
/// **Stand-in**: how long the eye takes to follow a step up or down (the time constant), seconds.
pub const EYE_STEP_TIME: f32 = 0.08;
/// The least sudden rise or drop of the feet in one substep that the eye trails, metres; less is a
/// slope.
const EYE_STEP_LEAST: f32 = 0.07;
/// The furthest the eye trails the body, metres.
const EYE_STEP_MOST: f32 = 0.7;

/// The air control's window opens only when the body has pushed in the air more than this long
/// after it left the floor, seconds (T07-086; so a jump steers from 0.2 s on, at the earliest).
pub const AIR_PUSH_LEAST: f32 = 0.2;
/// An air time that counts from no landing at all (in the water, or a body that has not yet
/// stood), seconds (T07-086).
const AIR_STALE: f32 = 1.0e3;
/// The air-control factor that [`WalkConfig::air_accel`] and [`WalkConfig::air_brake`] already
/// contain (T07-089): the stored land numbers (75 and 45) times this default 0.5. A window with
/// another factor scales both limits by `factor / AIR_CONTROL_FACTOR`.
pub const AIR_CONTROL_FACTOR: f32 = 0.5;
/// The crouch pose scales the wished speed by this (T07-087; the original's own half).
pub const CROUCH_SPEED_FACTOR: f32 = 0.5;

/// The three numbers of an air-control window (T07-089): how long it stays open, how strong the
/// steering force is inside it, and by how much the wished speed is multiplied while it steers.
/// The "serious jump" power-up carries its own (5 s, 0.5, 2.2) and a launch pad hands its own to
/// whatever it throws (`10000` seconds is "the whole flight", a factor of 0 means no steering).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct AirControl {
    /// Seconds after the take-off, or after the feet left the floor, that the window is open.
    pub period: f32,
    /// Times the land force limits ([`AIR_CONTROL_FACTOR`] is the ordinary body's).
    pub factor: f32,
    /// Times the wished speed while the body steers in the air.
    pub velocity_multiplier: f32,
}

impl Default for AirControl {
    /// The ordinary window of a body (0.5 s, [`AIR_CONTROL_FACTOR`], speed times 1): what a launch
    /// pad that says nothing hands over, and what a saved pad without the numbers keeps.
    fn default() -> Self {
        Self {
            period: 0.5,
            factor: AIR_CONTROL_FACTOR,
            velocity_multiplier: 1.0,
        }
    }
}

impl AirControl {
    /// The same numbers with anything that is not a number or is negative made harmless: a stray
    /// multiplier counts as 1, a stray period or factor as 0 (no window, no force).
    #[must_use]
    pub fn sanitised(self) -> Self {
        let non_negative = |v: f32, stray: f32| if v.is_finite() && v >= 0.0 { v } else { stray };
        Self {
            period: non_negative(self.period, 0.0),
            factor: non_negative(self.factor, 0.0),
            velocity_multiplier: non_negative(self.velocity_multiplier, 1.0),
        }
    }
}

/// A level's own numbers for the ordinary air-control window (T07-090): the world-info record's
/// "air control time" and "air control factor" overrides. The original's player getters read them
/// before their defaults (after the "serious jump" power-up, which keeps its own numbers): a
/// number that is not negative replaces the ordinary 0.5 s period or 0.5 factor of a jump and of
/// a fall off a ledge. A launch pad's throw and the power-up's window do not read it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AirControlOverride {
    /// Replaces [`WalkConfig::air_control_period`], seconds; `None`: the level does not set it.
    pub period: Option<f32>,
    /// Replaces [`AIR_CONTROL_FACTOR`]; `None`: the level does not set it.
    pub factor: Option<f32>,
}

impl AirControlOverride {
    /// The override a record's two numbers give: a number that is not finite or is negative
    /// (the data's "-1", not set) is no override.
    #[must_use]
    pub fn from_record(period: f32, factor: f32) -> Self {
        let set = |v: f32| (v.is_finite() && v >= 0.0).then_some(v);
        Self {
            period: set(period),
            factor: set(factor),
        }
    }
}

/// Length of one internal step, seconds.
pub const SUBSTEP: f32 = 1.0 / 120.0;
/// A contact normal this level is the ground's own: it is not looked at again.
const LEVEL_GROUND_CONTACT: f32 = 0.9999;
/// A contact normal leaning less than this (cosine, 45 degrees) is ground without a look at the
/// surface under it (T07-085: the rim of a ledge leans more).
const RIM_COS: f32 = 0.707;
/// A ground whose normal is steeper than this is tilted (cosine; under a tenth of a degree
/// off the level), and the walker's move follows it ([`Walker::tilted_ground`]).
const LEVEL_GROUND: f32 = 0.999_998;
/// The least share of the ground acceleration left on a steep climb, so that a slope the body can
/// stand on (60 degrees) is still climbed, slowly.
const CLIMB_LEAST: f32 = 0.1;
/// The most time [`Walker::lead_after`] carries the drawn feet on beyond the last substep: a tick of the co-op game (1/60 s), a
/// substep over.
pub const LEAD_LONGEST: f32 = 1.0 / 60.0 + SUBSTEP;
/// The longest frame [`Walker::step`] simulates; longer frames are cut to this.
pub const MAX_FRAME: f32 = 0.1;
/// The radius of [`floor_beside`]'s sphere, as a share of the body's.
const FLOOR_PROBE_SHARE: f32 = 0.7;
/// How far under the feet [`floor_beside`] looks, metres: [`SKIN`]s and a 45 degree slope's share.
const FLOOR_PROBE_REACH: f32 = 0.08;
/// A steep contact this low over the feet is an edge the body's round end rides over, metres.
const LOW_EDGE: f32 = 0.25;
/// How far the body keeps from surfaces, metres.
const SKIN: f32 = 0.01;
/// An overlap shallower than this (metres) is rounding at a resting contact, not penetration.
const TOUCH: f32 = 1e-4;
/// The deepest a moving part may be in a body that stands still to push it aside, metres: a part at 20 m/s comes 0.17 m in a
/// substep.
const ASIDE_MOST: f32 = 0.25;
/// How much of its way out of such a part must be sideways (the cosine to the level).
const ASIDE_LEAST: f32 = 0.5;
/// Slide iterations per move.
const MAX_SLIDES: usize = 4;
/// How deep into a surface the swimmer's lying capsule may be pressed and still be stopped by it
/// rather than left to find its own way out, metres (T07-066).
const LYING_TOUCH: f32 = 0.05;
/// How far past its lying capsule's reach a swimmer's climb onto a bank carries the body,
/// metres (stand-in, T07-066).
const LYING_CLIMB_EXTRA: f32 = 0.1;
/// How many footstep events [`Walker::step`] keeps per call; far more than one frame (even the
/// longest, [`MAX_FRAME`]) can produce at a sane stride and speed, so this is a safety cap, not a
/// tuned limit.
const MAX_FOOTSTEPS_PER_STEP: usize = 16;

/// The walker's size and feel. Units: metres, seconds, radians.
///
/// The default is the player's own ([`Self::PROVISIONAL`]), not zeros: a field that a saved game
/// lacks (one a later build added) takes it, and a zero air-control period would turn the window
/// off, so a player loaded from an older save steered in the air the whole time.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct WalkConfig {
    /// Radius of the body's capsule.
    pub radius: f32,
    /// Height from feet to the top of the head.
    pub height: f32,
    /// Height of the eyes above the feet.
    pub eye_height: f32,
    /// The riser a walker is lifted up without a jump (module docs "Steps and ledges").
    pub step_height: f32,
    /// The deepest drop the feet follow down without falling.
    pub step_down: f32,
    /// The riser a swimmer is lifted up onto a bank.
    pub swim_step_height: f32,
    /// Whether the body jumps by itself onto what is in its way (the original's `gpp_bAutoJumpSP`
    /// is on, `...DM` off).
    pub auto_jump: bool,
    /// Cosine of the steepest surface the auto-jump lands on, and of the flattest face it jumps at
    /// (`lpbp_fMaxValidSlopeForJump`, 60 degrees).
    pub jump_slope_cos: f32,
    /// Cosine of the steepest slope that counts as ground (60 degrees, the jump's: T07-085).
    pub max_slope_cos: f32,
    /// Running speed on the ground.
    pub speed: f32,
    /// How fast the ground speed approaches the wished velocity.
    pub accel: f32,
    /// How fast the ground speed drops with no input.
    pub friction: f32,
    /// How fast the speed approaches the wished velocity in the air. With
    /// [`Self::air_control_period`] over zero it applies only inside the air-control window
    /// (T07-086); with none it applies the whole time the body is airborne.
    pub air_accel: f32,
    /// How fast the speed drops in the air with no wish, inside the air-control window (T07-086;
    /// not read while [`Self::air_control_period`] is zero: that walker does not brake in the air).
    pub air_brake: f32,
    /// How long after leaving the floor, or after a jump, the body may steer and brake in the
    /// air, seconds (T07-086: the legged puppet's air-control time, 0.5). Outside that window the
    /// original's motion joint has no force at all. Zero or less turns the window off: the body
    /// steers in the air the whole time ([`Self::air_accel`]), as a driven ride does.
    pub air_control_period: f32,
    /// Upward speed at the start of a jump.
    pub jump_speed: f32,
    /// Height from feet to the top of the head while crouched (T09-007).
    pub crouch_height: f32,
    /// Height of the eyes above the feet while crouched (T09-007).
    pub crouch_eye_height: f32,
    /// Ground speed multiplier while sprinting (T09-007; gated off while crouched).
    pub sprint_multiplier: f32,
    /// Whether the body can swim (`MA_SWIM` of its moving abilities, T07-018); one that cannot
    /// walks along the bottom of any water.
    pub can_swim: bool,
    /// How tall the body the water measures is (T07-018): the player's hull, not the walker's
    /// slightly shorter collision body.
    pub fluid_height: f32,
    /// Height of the eyes above the feet while swimming (T07-018).
    pub swim_eye_height: f32,
    /// Height of the eyes above the feet while diving (T07-018).
    pub dive_eye_height: f32,
    /// Speed while swimming or diving (T07-018).
    pub swim_speed: f32,
    /// How fast the speed approaches the wished velocity in the water (T07-018).
    pub swim_accel: f32,
    /// How fast the speed drops in the water with no wish (T07-018).
    pub swim_decel: f32,
}

impl Default for WalkConfig {
    fn default() -> Self {
        Self::PROVISIONAL
    }
}

impl WalkConfig {
    /// The pose that a fluid of `density` holds this body in with the fraction `ratio` of it under (T07-018); `None`
    /// where it walks.
    #[must_use]
    pub fn held_pose(&self, ratio: f32, density: f32) -> Option<WaterPose> {
        let swims = self.can_swim && density >= SWIM_DENSITY;
        if swims && ratio > DIVE_RATIO {
            Some(WaterPose::Dive)
        } else if swims && ratio > SWIM_RATIO {
            Some(WaterPose::Swim)
        } else {
            None
        }
    }

    /// The single-player player's stored constants (T01-410, `docs/re/player-movement-constants.md`; confidence as
    /// that page gives it) with guesses where it has none; **not** measurements of the running game (T01-024).
    pub const PROVISIONAL: Self = Self {
        // The player's own hull: the capsule of its mechanism file (data, high: 1 m across and
        // 2.2 m tall on the feet) times its stretch of 0.9, which the original applies to every
        // primitive hull of a puppet's mechanism (code, high; `ss2_game::player_hull`).
        radius: 0.45,
        height: 1.98,
        // The stored standing view height 1.95 (data, high) times the same stretch: the original
        // multiplies the pose's view origin by it (code, high).
        eye_height: 1.755,
        // **Stand-in**: what the body's round end rolls over (the original has no step-up, see the
        // module docs); with the edge the slide rides over, risers to about half a metre are walked.
        step_height: 0.2,
        // **Stand-in**: stairs and slopes are walked down, a deeper drop is a fall.
        step_down: 0.45,
        // **Stand-in**: the bank a swimmer climbs.
        swim_step_height: 2.0,
        // On in single player (data, high: `gpp_bAutoJumpSP` 1).
        auto_jump: true,
        // The stored jump slope of 60 degrees (data, high).
        jump_slope_cos: 0.5,
        // The same 60 degrees as the jump's (T07-085). No separate walkable-slope constant is stored
        // anywhere, and the original's contact handler hands a face to the auto-jump only when it is
        // steeper than the jump slope: a face shallower than that is ground the rigid body is left to
        // climb, and a walker that called 45 to 60 degrees a wall (the old guess, 45) could neither
        // climb nor jump it, the "invisible wall" on a grassy hillside. A velocity motor of the
        // measured strength (47 against a gravity of 30) still climbs up to atan(47 / 30) = 57
        // degrees and one of the stored 75 up to 68, so 60 sits in the middle of what the body can do.
        max_slope_cos: 0.5,
        // Stored nominal ground speed, one for all directions (high).
        speed: 7.5,
        // Measured on the running original (T01-432, medium): a linear ramp of about 47 units/s^2, full speed in
        // about 0.16 s, on a hardwood floor (T04-146): the stored `pep_fAcceleration` (75) times that floor's
        // grip of 0.632. [`WalkInput::floor_grip`] scales it for other floors.
        accel: 47.0,
        // Measured (T01-432, medium): about 55 to 60 units/s^2, a stop in about 0.14 s, on the same hardwood
        // floor. **Doubt** (T04-146): the stored 45 times its grip is 28.5, and the measured 55 is a turn
        // (drive and brake at once).
        friction: 57.0,
        // T07-086: in the air the motion joint has no force except inside the air-control window,
        // where its two limits are the stored land numbers (75 and 45) times the air-control
        // factor 0.5 (code, medium; `docs/re/bouncer-motor-joint-rules.md` section 2). The ground's
        // measured 47 and 57 (T01-432) include the ground's own friction, which a body in the air
        // does not meet, so the stored numbers are taken one for one (a **stand-in**: not
        // measured in the air).
        air_accel: 37.5,
        air_brake: 22.5,
        air_control_period: 0.5,
        // Stored jump speed (high).
        jump_speed: 10.0,
        // The `Crouch` template of the same file (1.5, data, high), stretched.
        crouch_height: 1.35,
        // Stored crouch view height 0.7 (high; `pbp_fViewHeightCrouch`,
        // `docs/re/player-movement-constants.md`), stretched.
        crouch_eye_height: 0.63,
        // `GetSpeedMultiplier`'s sprint factor (code, medium; `docs/re/player-movement-constants.md`),
        // the same value `ss2_game::player_view::SPRINT_MULTIPLIER` uses for the cosmetic bob.
        sprint_multiplier: 1.5,
        // `MA_SWIM` is set in the player's moving abilities (data, high: 45 = walk, swim, ...).
        can_swim: true,
        // The player's hull, `Player.mch`'s `Default` and `Swimming` capsules (data, high),
        // stretched.
        fluid_height: 1.98,
        // Stored swim and dive view heights 1.5 and 1.1 (high; `pbp_fViewHeightSwim`/`Dive`),
        // stretched.
        swim_eye_height: 1.35,
        dive_eye_height: 0.99,
        // The water environment record (data, high): nominal speed 6, acceleration 50,
        // deceleration 10; the last two drive a joint force in the original and are rates here
        // (module docs "Water").
        swim_speed: 6.0,
        swim_accel: 50.0,
        swim_decel: 10.0,
    };
}

/// What the player asks for this frame.
///
/// [`Self::default`] is a hand-written `impl`, not derived: `speed_multiplier`/`jump_multiplier`
/// (T09-049) default to **1.0**, not `f32`'s own zero, so every existing caller that builds a
/// `WalkInput` with `..WalkInput::default()` (this crate's own tests, this module's own doctest)
/// keeps moving/jumping at its usual rate without naming either field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WalkInput {
    /// Wished direction relative to the heading: `x` right, `y` forward; longer than 1 is cut.
    pub wish: Vec2,
    /// Heading in radians around +Y; 0 looks down -Z.
    pub yaw: f32,
    /// Jump if standing on ground.
    pub jump: bool,
    /// Crouch (T09-007): held, the body shrinks to [`WalkConfig::crouch_height`]; released, it
    /// stands back up only once there is room overhead.
    pub crouch: bool,
    /// Sprint (T09-007): `×`[`WalkConfig::sprint_multiplier`] on the ground speed, ignored while
    /// crouched (`docs/re/player-movement-constants.md`'s `GetSpeedMultiplier` reading).
    pub sprint: bool,
    /// The sprint counts in the water too (T09-896): it makes a swimmer and a diver faster along the two level axes.
    pub sprint_in_water: bool,
    /// Extra ground-speed multiplier on top of sprint (T09-049, `ss2_game::power_ups`'s own
    /// "serious speed" `SPEED_MULTIPLIER`): the caller resolves whether the power-up is active
    /// and for how much longer; this field is just the resulting number, 1.0 doing nothing. Not
    /// gated off while crouched (no spec rule says the power-up should be, unlike sprint); the
    /// crouch halves the product (T07-087).
    pub speed_multiplier: f32,
    /// What [`WalkConfig::accel`] and [`WalkConfig::friction`] are multiplied by on the floor stood
    /// on (T04-146: its friction over that of the floor the two were measured on), 1.0 doing
    /// nothing. Not read in the air or in the water. A number that is not finite or is negative
    /// counts as 1.
    pub floor_grip: f32,
    /// Extra multiplier on [`WalkConfig::jump_speed`] (T09-049, `ss2_game::power_ups`'s own
    /// "serious jump" `JUMP_SPEED_MULTIPLIER`), 1.0 doing nothing. The original's own "serious
    /// jump" power-up also substitutes the air-control window's three numbers
    /// ([`Self::air_power_up`]); this one is the jump speed alone.
    pub jump_multiplier: f32,
    /// The "serious jump" power-up's air-control numbers while it is active, `None` when it is
    /// not (T07-089). A jump from the ground while it is on opens its window instead of the
    /// ordinary one (period and factor, kept until the landing), and while it is on the wished
    /// speed in the air window is multiplied by its velocity multiplier.
    pub air_power_up: Option<AirControl>,
    /// The level's override of the ordinary air-control window (T07-090); nothing by default. Only
    /// a walker with an air-control period of its own ([`WalkConfig::air_control_period`] over
    /// zero) reads it, and only for the ordinary window, not for one a pad or the power-up gave.
    pub air_level: AirControlOverride,
    /// The look's pitch in radians, positive up (T07-018): in the water the body swims along it
    /// (module docs "Water"); on land it is not read.
    pub pitch: f32,
    /// Up (+1) or down (-1) in the water, from -1 to 1 (T07-018: the jump and crouch keys); on
    /// land it is not read.
    pub rise: f32,
    /// The water over the feet, if any (T07-018).
    pub fluid: Option<FluidColumn>,
}

impl Default for WalkInput {
    /// Module docs: every field zero/false/no-op except the two multipliers, which default to
    /// 1.0.
    fn default() -> Self {
        Self {
            wish: Vec2::ZERO,
            yaw: 0.0,
            jump: false,
            crouch: false,
            sprint: false,
            sprint_in_water: false,
            speed_multiplier: 1.0,
            floor_grip: 1.0,
            jump_multiplier: 1.0,
            air_power_up: None,
            air_level: AirControlOverride::default(),
            pitch: 0.0,
            rise: 0.0,
            fluid: None,
        }
    }
}

/// A footstep that happened during one [`Walker::step`] call (T09-007), for audio later — no
/// sound is played here. Fired by distance travelled while grounded, not by animation (the
/// original's own mechanism, `OnAnimEventStep`, needs an animation system this crate does not
/// have yet).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FootstepEvent {
    /// The walker's feet at the moment of the step.
    pub position: Vec3,
    /// The material of the ground walked on (`docs/re/puppet-legged-classes.md`'s
    /// `OnAnimEventStep` spawns its effect "for the floor material under it"; this is the same
    /// idea, read from the ground probe instead of an animation attachment).
    pub material: PhysMaterialId,
    /// The walker's horizontal speed at the moment of the step, metres per second.
    pub speed: f32,
    /// How much of the body was in the water at the step (T07-018), 0 to 1.
    pub fluid_ratio: f32,
    /// The height of that water's surface, when there was water over the feet.
    pub fluid_surface: Option<f32>,
}

/// The longest move of the ground under a walker that still carries it in one step, metres
/// (T07-056); a bigger jump of a platform (it restarted its path) leaves the walker where it is.
pub const MAX_CARRY: f32 = 3.0;
/// Ground that goes faster than this did not move but was put somewhere else (a path that starts over): a body
/// that leaves it takes nothing along (T07-100), metres per second.
pub const FASTEST_GROUND: f32 = 60.0;

/// A walking body.
#[derive(Default, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Walker {
    /// Feet position.
    pub position: Vec3,
    /// Velocity, metres per second.
    pub velocity: Vec3,
    /// Standing on walkable ground.
    pub grounded: bool,
    /// Time not yet simulated (less than one substep).
    carry: f32,
    /// How far the last substep moved the feet (T03-107), for [`Self::lead`]; not saved.
    #[serde(skip)]
    moved: Vec3,
    /// Crouched (T09-007): the body is [`WalkConfig::crouch_height`] tall and the eyes are at
    /// [`WalkConfig::crouch_eye_height`] instead of the standing values.
    crouched: bool,
    /// The material of the ground last stood on (T09-007; for [`FootstepEvent::material`]).
    ground_material: PhysMaterialId,
    /// The moving collider stood on, as of the last substep (T07-056); `None` on the static
    /// world or in the air.
    ground_collider: Option<ColliderId>,
    /// The normal of the ground under the feet as of the last substep (T07-085), unit; zero when
    /// in the air or in the water and in a saved walker of before it (it then counts as flat).
    ground_normal: Vec3,
    /// Distance accumulated towards the next footstep while grounded and moving, metres
    /// (T09-007).
    footstep_phase: crate::stride::Feet,
    /// This call's footstep events (T09-007); cleared at the start of every [`Walker::step`].
    footsteps: Vec<FootstepEvent>,
    /// The highest point reached since last leaving the ground, if currently airborne
    /// (T09-007; for [`Walker::landed_fall_height`]).
    air_peak_y: Option<f32>,
    /// How far the walker fell before landing this call, if it landed this call (T09-007);
    /// cleared at the start of every [`Walker::step`].
    landed_fall_height: Option<f32>,
    /// What the water makes of the body (T07-018).
    pose: WaterPose,
    /// How much of the body is in the water, 0 to 1, and that water's density (T07-018).
    fluid_ratio: f32,
    fluid_density: f32,
    /// Seconds since the water last held the body in a water pose (T07-018, [`POSE_HOLD`]).
    water_hold: f32,
    /// Seconds since the last jump, on land or out of the water (T07-018, [`SWIM_JUMP_GAP`]).
    since_jump: f32,
    /// Seconds since the feet last touched the floor (T07-086); 0 while grounded, and a large
    /// number in the water or before the first landing (nothing to count the window from).
    air_time: f32,
    /// How long after leaving the floor the body last pushed in the air, seconds (T07-086); 0
    /// when it has not (a jump counts as a push at the take-off). The air control needs it over
    /// [`AIR_PUSH_LEAST`].
    air_push: f32,
    /// The air-control window a jump with the "serious jump" power-up or a launch pad handed this
    /// body (T07-089), kept until it lands; `None`: the ordinary window
    /// ([`WalkConfig::air_control_period`], [`AIR_CONTROL_FACTOR`], multiplier 1).
    air_control: Option<AirControl>,
    /// The eye's blend between the heights of two poses (T07-018, [`EYE_BLEND`]): the height
    /// it comes from, the one it goes to (none before the first step) and how long it has gone.
    eye_from: f32,
    eye_to: Option<f32>,
    eye_blend: f32,
    /// A jump out of the water happened during the last [`Walker::step`] (T07-018).
    jumped_from_water: bool,
    /// The share of the full jump of an auto-jump during the last [`Walker::step`].
    auto_jumped: Option<f32>,
    /// Whether the next jump on the ground is armed (T07-088): set by a frame without the jump
    /// wish, spent by a jump from the ground. Holding the key gives one jump, not a hop on every
    /// landing. A walker loaded from an older save starts unarmed until the key is first let go.
    jump_armed: bool,
    /// A jump wish of a frame in which no substep ran (T03-107: above 120 frames a second a frame is shorter than a substep),
    /// kept for the next frame's substep; not saved.
    #[serde(skip)]
    jump_pending: bool,
    /// The velocity of the moving ground the feet are on (T07-100, [`Self::set_ground_velocity`]). While the body
    /// stands, [`Self::velocity`] is relative to it; the body takes it along when it leaves that ground.
    ground_velocity: Vec3,
    /// The body came down from the air in the last step: its velocity is still the world's, not yet relative to
    /// the ground it stands on now.
    landed: bool,
    /// How far above (+) or below (-) its place the eye still is after a step, metres.
    eye_step: f32,
    /// While a swimmer or diver is moved: the horizontal direction its lying capsule points in
    /// (T07-066). Transient, set and cleared inside one substep: never saved.
    #[serde(skip)]
    lying: Option<Vec3>,
}

impl Walker {
    /// Throw the body at `velocity` with the air-control window of a launch pad (T07-089; the
    /// original's `DoJump`): the window opens now for `air.period` seconds with force `air.factor`
    /// and wished speed times `air.velocity_multiplier`, until the body lands. A pad's window
    /// counts as a push at the moment of the throw, so a body thrown after it has been airborne
    /// longer than [`AIR_PUSH_LEAST`] steers at once; one thrown from the floor, from `air_time`
    /// 0, steers once its keys have been down that long.
    pub fn launch(&mut self, velocity: Vec3, air: AirControl) {
        self.velocity = velocity;
        self.ground_velocity = Vec3::ZERO;
        self.grounded = false;
        self.air_control = Some(air.sanitised());
        self.since_jump = 0.0;
        self.air_push = self.air_time;
    }

    /// Whether [`Self::launch`] threw the body less than `seconds` ago and it has not landed since.
    #[must_use]
    pub fn launched_within(&self, seconds: f32) -> bool {
        self.air_control.is_some() && self.since_jump < seconds
    }

    /// A walker standing still at `position` (feet), not yet on ground.
    pub fn new(position: Vec3) -> Self {
        Self {
            position,
            velocity: Vec3::ZERO,
            grounded: false,
            carry: 0.0,
            moved: Vec3::ZERO,
            crouched: false,
            ground_material: PhysMaterialId::default(),
            ground_collider: None,
            ground_normal: Vec3::ZERO,
            footstep_phase: Default::default(),
            footsteps: Vec::new(),
            air_peak_y: None,
            landed_fall_height: None,
            pose: WaterPose::Land,
            fluid_ratio: 0.0,
            fluid_density: 0.0,
            water_hold: POSE_HOLD,
            since_jump: SWIM_JUMP_GAP,
            air_time: AIR_STALE,
            air_push: 0.0,
            air_control: None,
            eye_from: 0.0,
            eye_to: None,
            eye_blend: EYE_BLEND,
            jumped_from_water: false,
            auto_jumped: None,
            jump_armed: true,
            jump_pending: false,
            ground_velocity: Vec3::ZERO,
            landed: false,
            eye_step: 0.0,
            lying: None,
        }
    }

    /// How far on the feet are by now, beyond where the last substep left them (T03-107): the body moves in substeps of
    /// [`SUBSTEP`], and a frame ends somewhere between two of them. A picture drawn at [`Self::position`] stands still on a
    /// frame that ran no substep and jumps on the next, which shows as judder whenever the frame rate is not a multiple of 120
    /// (144, 75, a real 60 with a frame now and then late). This is that part of the way, from the last substep's own move
    /// (so a wall or a slope that stopped it makes none), at most the one substep's it has run into. For drawing only: nothing in
    /// the game reads it.
    #[must_use]
    pub fn lead(&self) -> Vec3 {
        self.lead_after(0.0)
    }

    /// [`Self::lead`] for a frame that ends `extra` seconds after the time this walker has been stepped to, as in a co-op game, where
    /// the game is stepped in ticks of 1/60 s and a frame is part way into the next one. At most [`LEAD_LONGEST`] is carried on.
    #[must_use]
    pub fn lead_after(&self, extra: f32) -> Vec3 {
        let seconds = (self.carry + extra.max(0.0)).min(LEAD_LONGEST);
        let part = seconds / SUBSTEP;
        if part <= 0.0 || !self.moved.is_finite() {
            return Vec3::ZERO;
        }
        let mut by = self.moved * part;
        // On the ground a rise steeper than a slope you can walk is a step up, which the eye's own blend smooths: not carried on.
        let flat = Vec3::new(by.x, 0.0, by.z).length();
        if self.grounded && by.y.abs() > flat {
            by.y = 0.0;
        }
        by
    }

    /// Where the eyes are: [`WalkConfig::eye_height`], [`WalkConfig::crouch_eye_height`] while
    /// [`Walker::crouched`], and the swim and dive heights in the water (T07-018), blended over
    /// [`EYE_BLEND`] after a change.
    pub fn eye(&self, cfg: &WalkConfig) -> Vec3 {
        let h = self.blended_eye().unwrap_or_else(|| self.pose_eye(cfg));
        self.position + Vec3::Y * (h + self.eye_step)
    }

    /// The eye's height above the feet while it is on its way to the height of a new pose.
    fn blended_eye(&self) -> Option<f32> {
        let to = self.eye_to.filter(|_| self.eye_blend < EYE_BLEND)?;
        let t = (self.eye_blend / EYE_BLEND).clamp(0.0, 1.0);
        Some(self.eye_from + (to - self.eye_from) * t)
    }

    /// The eye's height above the feet in the current pose, unblended.
    fn pose_eye(&self, cfg: &WalkConfig) -> f32 {
        match self.pose {
            WaterPose::Swim => cfg.swim_eye_height,
            WaterPose::Dive => cfg.dive_eye_height,
            WaterPose::Land if self.crouched => cfg.crouch_eye_height,
            WaterPose::Land => cfg.eye_height,
        }
    }

    /// What the water makes of the body (T07-018).
    pub fn pose(&self) -> WaterPose {
        self.pose
    }

    /// How much of the body is in the water, from 0 to 1 (T07-018).
    pub fn fluid_ratio(&self) -> f32 {
        self.fluid_ratio
    }

    /// The density of the water the body is in (0 out of it; T07-018).
    pub fn fluid_density(&self) -> f32 {
        self.fluid_density
    }

    /// Whether the body jumped out of the water during the last [`Walker::step`] (T07-018).
    pub fn jumped_from_water(&self) -> bool {
        self.jumped_from_water
    }

    /// The share of the full jump (0 to 1) of an auto-jump during the last [`Walker::step`].
    pub fn auto_jumped(&self) -> Option<f32> {
        self.auto_jumped
    }

    /// The normal of the tilted ground the walker stands on (T07-085); `None` on level ground, in
    /// the air and after a save of before the normal was kept.
    fn tilted_ground(&self) -> Option<Vec3> {
        let n = self.ground_normal;
        (self.grounded && n.y > 0.0 && n.y < LEVEL_GROUND).then_some(n)
    }

    /// How much of the ground acceleration the climb costs, metres per second squared: the
    /// slope's share of gravity along the way up, seen on the horizontal speed, `g tan(slope)`
    /// times how much of the wish points uphill (T07-085). Past 57 degrees with the measured
    /// acceleration (47) it eats it all, which is where the original's velocity motor stops
    /// winning against gravity too.
    fn climb_drag(&self, target: Vec3, gravity: Vec3) -> f32 {
        let (Some(n), Some(wish)) = (self.tilted_ground(), target.try_normalize()) else {
            return 0.0;
        };
        let Some(uphill) = Vec3::new(-n.x, 0.0, -n.z).try_normalize() else {
            return 0.0;
        };
        let tan = (1.0 - n.y * n.y).max(0.0).sqrt() / n.y;
        gravity.length() * tan * wish.dot(uphill).max(0.0)
    }

    /// The feet rose by `rise` at once (a step): the eye stays where it was and follows.
    fn trail_eye(&mut self, rise: f32) {
        if rise.abs() > EYE_STEP_LEAST {
            self.eye_step = (self.eye_step - rise).clamp(-EYE_STEP_MOST, EYE_STEP_MOST);
        }
    }

    /// Stand as another machine's walker does (T08-173): crouched or not, in the `pose` its water gives it. For a body
    /// that is only shown here, never stepped.
    pub fn show_as(&mut self, crouched: bool, pose: WaterPose) {
        self.crouched = crouched;
        self.pose = pose;
    }

    /// Crouched (T09-007): the body is shorter and the eyes are lower; set by
    /// [`WalkInput::crouch`], but standing back up is refused while there is no room overhead.
    pub fn crouched(&self) -> bool {
        self.crouched
    }

    /// This call's footstep events (T09-007), for audio later; empty on a call that produced
    /// none (not moving, not grounded, or no stride crossed yet).
    pub fn footsteps(&self) -> &[FootstepEvent] {
        &self.footsteps
    }

    /// How far the walker fell before landing, if it landed during this call to
    /// [`Walker::step`] (T09-007); `None` on every other call. `ss2_game::fall_damage` is the
    /// hook this measurement feeds, once a fall-damage formula exists (T01-436) — it does not
    /// today.
    pub fn landed_fall_height(&self) -> Option<f32> {
        self.landed_fall_height
    }

    /// The moving collider the walker stood on after the last [`Walker::step`], if it stood on
    /// one (T07-056): a lift's platform, a door. `None` on the static world or in the air.
    pub fn ground_collider(&self) -> Option<ColliderId> {
        self.ground_collider
    }

    /// Carry the walker along with the moving ground it stands on, which moved by `delta` since
    /// the last step (T07-056). The rise or fall goes with the ground at once (the feet stay on
    /// it); the sideways move is a walk-like slide, so a platform cannot carry the body through
    /// a wall. Velocity is left alone, as in the original, where the body keeps its own motion
    /// and the ground's comes on top. Nothing happens when not grounded, for a non-finite
    /// `delta`, or one longer than [`MAX_CARRY`] (a platform that jumped back, not one that moved).
    pub fn ride(&mut self, world: &dyn SpatialQuery, cfg: &WalkConfig, delta: Vec3) {
        if !self.grounded
            || !delta.is_finite()
            || delta.length_squared() > MAX_CARRY * MAX_CARRY
            || delta == Vec3::ZERO
        {
            return;
        }
        let height = if self.crouched {
            cfg.crouch_height
        } else {
            cfg.height
        };
        // A rising ground lifts the body only as far as there is room over its head (T07-069):
        // a lift that meets a ceiling does not carry the walker through it. The ground has come
        // up into the feet by then, so the walker is squeezed, and the walk's own push-out
        // settles that; the original has no crush damage of its own in the game code (what
        // hurts is a killer volume the level parents to the mover).
        let rise = if delta.y > 0.0 {
            self.room_to_rise(world, delta.y, height)
        } else {
            delta.y
        };
        self.position.y += rise;
        let sideways = Vec3::new(delta.x, 0.0, delta.z);
        if sideways != Vec3::ZERO {
            self.slide(world, cfg, sideways, height, true);
        }
    }

    /// How far of `rise` the body can be lifted by ground that has already come up into its feet: a ray up the
    /// body's axis from just over the risen ground finds the ceiling, and the feet go no higher than the body
    /// fits under it.
    fn room_to_rise(&self, world: &dyn SpatialQuery, rise: f32, height: f32) -> f32 {
        let from = self.position + Vec3::Y * (rise + SKIN);
        Ray::new(from, Vec3::Y)
            .and_then(|ray| world.raycast(&ray, height + rise, &walk_filter()))
            .map_or(rise, |hit| {
                (from.y + hit.distance - height - self.position.y).clamp(0.0, rise)
            })
    }

    /// Say how fast the ground under the feet moves, before every step (T07-100); zero on ground that stands
    /// still. In the original a body's velocity is the world's, so one that jumps or walks off a platform goes on
    /// with it; here [`Self::velocity`] is relative to the ground while the body stands, so the ground's is
    /// added when the feet leave it (at the end of [`Self::step`], or here when something else threw the body
    /// up) and taken off when they come down on moving ground. More than [`FASTEST_GROUND`] counts as none.
    pub fn set_ground_velocity(&mut self, velocity: Vec3) {
        if !self.grounded {
            self.take_along(false);
            return;
        }
        let known =
            velocity.is_finite() && velocity.length_squared() <= FASTEST_GROUND * FASTEST_GROUND;
        self.ground_velocity = if known { velocity } else { Vec3::ZERO };
        if std::mem::take(&mut self.landed) {
            self.velocity.x -= self.ground_velocity.x;
            self.velocity.z -= self.ground_velocity.z;
        }
    }

    /// The feet have left the ground: its velocity goes into the body's. A jump's own speed up replaces the
    /// ground's unless that is faster, as in the original (`jumped`); whatever else lifted the body adds to it.
    fn take_along(&mut self, jumped: bool) {
        let ground = std::mem::take(&mut self.ground_velocity);
        self.landed = false;
        self.velocity.x += ground.x;
        self.velocity.z += ground.z;
        self.velocity.y = if jumped {
            self.velocity.y.max(ground.y)
        } else {
            self.velocity.y + ground.y
        };
    }

    /// The floor between `above` over the feet and `below` under them, and how high feet that stand on it are. Felt
    /// with a thin foot, not a ray: the floors of lifts are planks with gaps between them (T07-100).
    fn floor_near(
        &self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        above: f32,
        below: f32,
    ) -> Option<(Hit, f32)> {
        let foot = cfg.radius * FLOOR_PROBE_SHARE;
        let from = self.position + Vec3::Y * (above + SKIN);
        let down = Vec3::NEG_Y * (above + below);
        let hit = cast_sphere(world, from + Vec3::Y * foot, foot, down)
            .filter(|hit| hit.normal.y > cfg.max_slope_cos)?;
        let feet = from.y - hit.distance + SKIN;
        Some((hit, feet))
    }

    /// A body that was put somewhere and is said to stand there ([`Self::grounded`]) finds what it stands on, within
    /// `reach` over and under its feet, so that a floor that moves carries it from the first step on (T07-100).
    /// Its velocity stays. Whether there is a floor.
    pub fn find_floor(&mut self, world: &dyn SpatialQuery, cfg: &WalkConfig, reach: f32) -> bool {
        let Some((hit, feet)) = self
            .floor_near(world, cfg, reach, reach + 2.0 * SKIN)
            .filter(|(hit, _)| self.grounded && !hit.started_overlapping)
        else {
            return false;
        };
        self.position.y = feet;
        self.ground_collider = hit.collider;
        self.ground_material = hit.material;
        self.ground_normal = hit.normal;
        true
    }

    /// The ground a body in the air left has risen by `rise` since the last step (T07-100): when that brings it up
    /// under the feet, the body stands on it again instead of sinking into it (a jump on a lift that goes up as fast
    /// as he jumps). `is_ground` knows its colliders. Whether it did.
    pub fn picked_up(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        rise: f32,
        is_ground: impl Fn(ColliderId) -> bool,
    ) -> bool {
        if self.grounded || self.pose != WaterPose::Land || !(rise > 0.0 && rise <= MAX_CARRY) {
            return false;
        }
        let Some((hit, feet)) = self
            .floor_near(world, cfg, rise, 2.0 * SKIN)
            .filter(|(hit, _)| hit.collider.is_some_and(is_ground))
        else {
            return false;
        };
        let height = if self.crouched {
            cfg.crouch_height
        } else {
            cfg.height
        };
        let up = feet - self.position.y;
        if up > 0.0 {
            self.position.y += self.room_to_rise(world, up, height);
        }
        self.grounded = true;
        self.landed = true;
        self.velocity.y = 0.0;
        self.ground_collider = hit.collider;
        self.ground_material = hit.material;
        self.ground_normal = hit.normal;
        self.air_control = None;
        self.air_peak_y = None;
        true
    }

    /// Advance by `dt` seconds. A non-finite or non-positive `dt` does nothing; more than
    /// [`MAX_FRAME`] counts as [`MAX_FRAME`].
    pub fn step(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        gravity: Vec3,
        input: &WalkInput,
        dt: f32,
    ) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.footsteps.clear();
        self.landed_fall_height = None;
        self.jumped_from_water = false;
        self.auto_jumped = None;
        self.landed = false;
        self.carry += dt.min(MAX_FRAME);
        // The jump press is taken once per frame, by the first substep that stands on ground, and
        // only when the key has been let go since the last jump (T07-088: the original re-arms the
        // jump on a frame without the wish, in the air and in the water as well, and spends it on
        // a jump from the ground).
        if !input.jump {
            self.jump_armed = true;
        }
        // T03-107: a press that came in a frame with no substep in it is taken by the next frame's first (a tap of 8 ms at 500
        // frames a second was lost three times in four).
        let mut jump = input.jump || self.jump_pending;
        // Not a held key that already jumped (armed again only by letting go): that would hop once more as it is let go.
        self.jump_pending = jump && self.jump_armed && self.carry < SUBSTEP;
        let elapsed = (self.carry / SUBSTEP).floor() * SUBSTEP;
        while self.carry >= SUBSTEP {
            self.carry -= SUBSTEP;
            let from = self.position;
            self.substep(world, cfg, gravity, input, &mut jump);
            self.moved = self.position - from;
        }
        // The ground's own move of this frame was made before the step ([`Self::ride`]), so what it gives the body
        // counts from here.
        if !self.grounded {
            self.take_along(self.since_jump < elapsed);
        }
        // The eye moves to the height of the pose it ended in (T07-018).
        let target = self.pose_eye(cfg);
        match self.eye_to {
            Some(to) if to != target => {
                // From where it is: a crouch let go at once had the view drop all the way first (T07-104).
                self.eye_from = self.blended_eye().unwrap_or(to);
                self.eye_to = Some(target);
                self.eye_blend = 0.0;
            }
            Some(_) => self.eye_blend = (self.eye_blend + elapsed).min(EYE_BLEND),
            None => {
                self.eye_to = Some(target);
                self.eye_blend = EYE_BLEND;
            }
        }
    }

    /// The pose the water gives the body this substep (T07-018, module docs "Water").
    fn take_pose(&mut self, cfg: &WalkConfig, input: &WalkInput) {
        // Measured on the standing body, crouched or not: a crouch in waist-deep water would
        // otherwise swim, stand up and crouch again every substep.
        let (ratio, density) = input.fluid.map_or((0.0, 0.0), |c| {
            (
                c.ratio(self.position.y, cfg.radius, cfg.fluid_height),
                c.density,
            )
        });
        self.fluid_ratio = ratio;
        self.fluid_density = if ratio > 0.0 { density } else { 0.0 };
        let pose = match cfg.held_pose(ratio, density) {
            Some(pose) => {
                self.water_hold = 0.0;
                pose
            }
            None => {
                self.water_hold += SUBSTEP;
                if self.pose != WaterPose::Land && !self.grounded && self.water_hold < POSE_HOLD {
                    self.pose
                } else {
                    WaterPose::Land
                }
            }
        };
        if self.pose == WaterPose::Dive && pose == WaterPose::Swim {
            // Coming up: the swimming mechanism starts at rest.
            self.velocity = Vec3::ZERO;
        }
        if pose != WaterPose::Land {
            self.air_peak_y = None;
        }
        self.pose = pose;
    }

    fn substep(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        gravity: Vec3,
        input: &WalkInput,
        jump: &mut bool,
    ) {
        let h = SUBSTEP;
        self.since_jump += h;
        self.eye_step -= self.eye_step * (h / EYE_STEP_TIME).min(1.0);
        self.take_pose(cfg, input);
        if self.pose != WaterPose::Land {
            let (sy, cy) = if input.yaw.is_finite() {
                input.yaw.sin_cos()
            } else {
                (0.0, 1.0)
            };
            self.lying = Some(Vec3::new(-sy, 0.0, -cy));
            // A jump out of the water has no floor to count the air control from (T07-086).
            self.air_time = AIR_STALE;
            self.air_push = AIR_STALE;
            self.air_control = None;
            self.swim_substep(world, cfg, gravity, input);
            self.lying = None;
            return;
        }
        let was_grounded = self.grounded;

        // Crouch (T09-007): crouching down is always allowed; standing back up needs a short
        // upward probe to find room, since no "walkable slope"-style constant exists for it in
        // the data either (see the module docs).
        if input.crouch {
            self.crouched = true;
        } else if self.crouched {
            self.crouched = !room_to_stand(world, cfg, self.position);
        }
        let height = if self.crouched {
            cfg.crouch_height
        } else {
            cfg.height
        };

        // Horizontal velocity towards the wish; sprinting (T09-007) scales the target, gated off
        // while crouched.
        let wish = input.wish.clamp_length_max(1.0);
        let sprint_factor = if input.sprint && !self.crouched {
            cfg.sprint_multiplier
        } else {
            1.0
        };
        // T09-049: the "serious speed" power-up multiplier, on top of sprint (module docs on
        // `WalkInput::speed_multiplier`: not gated off while crouched, unlike sprint).
        let power_up_speed = if input.speed_multiplier.is_finite() && input.speed_multiplier > 0.0 {
            input.speed_multiplier
        } else {
            1.0
        };
        let (sin, cos) = input.yaw.sin_cos();
        let forward = Vec3::new(-sin, 0.0, -cos);
        let right = Vec3::new(cos, 0.0, -sin);
        // T07-087: the crouch pose halves the wished speed, on the ground and in the air window
        // alike (the original scales the motion joint's target speed, whatever else went into it).
        let crouch_factor = if self.crouched {
            CROUCH_SPEED_FACTOR
        } else {
            1.0
        };
        let target = (right * wish.x + forward * wish.y)
            * cfg.speed
            * sprint_factor
            * power_up_speed
            * crouch_factor;
        let horizontal = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        // The air control's clocks (T07-086): time since the floor, and the last push in the air.
        if self.grounded {
            self.air_time = 0.0;
            self.air_push = 0.0;
        } else {
            self.air_time += h;
            if wish != Vec2::ZERO {
                self.air_push = self.air_time;
            }
        }
        let horizontal = if self.grounded {
            let grip = if input.floor_grip.is_finite() && input.floor_grip >= 0.0 {
                input.floor_grip
            } else {
                1.0
            };
            let rate = if wish == Vec2::ZERO {
                cfg.friction * grip
            } else {
                let accel = cfg.accel * grip;
                accel
                    - self
                        .climb_drag(target, gravity)
                        .min(accel * (1.0 - CLIMB_LEAST))
            };
            move_towards(horizontal, target, rate * h)
        } else if cfg.air_control_period > 0.0 {
            // The original's motion joint has no force in the air outside its window (T07-086):
            // left the floor, or jumped, less than the period ago, and pushed in the air more than
            // AIR_PUSH_LEAST after the floor. The period and factor are the ordinary ones unless a
            // jump with the power-up or a pad's throw handed the body its own (T07-089).
            let window = self.air_control.unwrap_or(AirControl {
                period: input.air_level.period.unwrap_or(cfg.air_control_period),
                factor: input.air_level.factor.unwrap_or(AIR_CONTROL_FACTOR),
                velocity_multiplier: 1.0,
            });
            let open = self.air_time <= window.period || self.since_jump <= window.period;
            if open && self.air_push > AIR_PUSH_LEAST {
                // While the power-up is on its multiplier counts (read every step, like the
                // original's getter); else the one a pad left (1 for an ordinary body).
                let multiplier = input.air_power_up.map_or(window.velocity_multiplier, |p| {
                    p.sanitised().velocity_multiplier
                });
                let scale = window.factor / AIR_CONTROL_FACTOR;
                motor_towards(
                    horizontal,
                    target * multiplier,
                    cfg.air_accel * scale * h,
                    cfg.air_brake * scale * h,
                )
            } else {
                horizontal
            }
        } else if wish != Vec2::ZERO {
            move_towards(horizontal, target, cfg.air_accel * h)
        } else {
            horizontal
        };
        self.velocity.x = horizontal.x;
        self.velocity.z = horizontal.z;

        let mut jumped = false;
        if self.grounded && *jump && self.jump_armed {
            // T09-049: the "serious jump" power-up multiplier on the jump-up speed; its air-control
            // window (T07-089) replaces the ordinary one until the landing, and an ordinary jump
            // goes back to the ordinary one.
            let power_up_jump = if input.jump_multiplier.is_finite() && input.jump_multiplier > 0.0
            {
                input.jump_multiplier
            } else {
                1.0
            };
            self.velocity.y = cfg.jump_speed * power_up_jump;
            self.air_control = input.air_power_up.map(|p| AirControl {
                // Only the period and the factor are kept; the multiplier is read live above.
                velocity_multiplier: 1.0,
                ..p.sanitised()
            });
            self.grounded = false;
            *jump = false;
            self.jump_armed = false;
            jumped = true;
            self.since_jump = 0.0;
        }
        if self.grounded {
            self.velocity.y = 0.0;
        } else {
            self.velocity += gravity * h;
        }

        // Move, sliding along what is hit.
        let start = self.position;
        let wished = self.velocity;
        let mut delta = self.velocity * h;
        // On a tilted ground the move follows it: the same ground speed as on the level, up or down
        // (T07-085). The move was horizontal and the slide clipped it against the slope every
        // substep, so the walker kept only the cosine squared of its speed on that substep, and
        // the speed it regained was a substep's acceleration: past 15 degrees a walker crept
        // up a hill (1 m/s on 30 degrees), the stop-and-go the player felt as an invisible wall.
        if self.grounded
            && let Some(n) = self.tilted_ground()
        {
            delta.y = -(n.x * delta.x + n.z * delta.z) / n.y;
        }
        // A move pushes the body out of what it is in ([`cast_upright`]); one that stands has none.
        if self.grounded && delta.length() < 1e-6 {
            self.step_aside(world, cfg, height);
        }
        let blocked = self.slide(world, cfg, delta, height, was_grounded && !jumped);

        // A wall met while walking may be a low step: try again from higher up. What is not, the
        // original jumps.
        if was_grounded
            && !jumped
            && let Some((normal, contact)) = blocked
            && normal.y.abs() < cfg.max_slope_cos
            && !self.try_step_up(world, cfg, start, wished, h, (cfg.step_height, height))
            && cfg.auto_jump
            && normal.y < cfg.jump_slope_cos
            && !input.jump
            && !self.crouched
            && self.since_jump > AUTO_JUMP_GAP
        {
            let multiplier = if input.jump_multiplier.is_finite() && input.jump_multiplier > 0.0 {
                input.jump_multiplier
            } else {
                1.0
            };
            let full = cfg.jump_speed * multiplier;
            if let Some(share) = self.auto_jump(world, cfg, gravity, target, contact, full) {
                self.velocity = Vec3::new(wished.x, full * share, wished.z);
                self.grounded = false;
                self.since_jump = 0.0;
                self.auto_jumped = Some(share);
                jumped = true;
            }
        }

        // Find the ground under the feet; stick to it when walking down. Skipped while rising
        // out of a jump or off a ledge (there is nothing to stand on yet).
        let skip_probe = jumped || (!was_grounded && self.velocity.y > 0.0);
        let mut grounded_now = false;
        let mut ground = None;
        if !skip_probe {
            let probe = if was_grounded {
                cfg.step_down
            } else {
                2.0 * SKIN
            };
            if let Some((hit, surface)) = cast_sphere(
                world,
                self.position + Vec3::Y * cfg.radius,
                cfg.radius,
                Vec3::NEG_Y * probe,
            )
            .and_then(|hit| walkable(world, cfg, &hit).map(|n| (hit, n)))
            // Not while the move lifted the body: riding up an edge, it would be pulled back.
            .or_else(|| {
                (self.position.y <= start.y + TOUCH)
                    .then(|| floor_beside(world, cfg, self.position))
                    .flatten()
                    .map(|hit| (hit, hit.normal))
            }) {
                if !hit.started_overlapping {
                    let drop = (hit.distance - SKIN).max(0.0);
                    self.position.y -= drop;
                    if was_grounded {
                        self.trail_eye(-drop);
                    }
                }
                grounded_now = true;
                ground = hit.collider;
                self.velocity.y = 0.0;
                self.ground_material = hit.material;
                self.ground_normal = surface;
            }
        }
        self.grounded = grounded_now;
        self.ground_collider = ground;
        if !grounded_now {
            self.ground_normal = Vec3::ZERO;
        }

        // Fall-height measurement and footstep events (T09-007), from this substep's final
        // grounded state.
        if self.grounded {
            if !was_grounded {
                // Landing puts the air control back (T07-089; the original's reset on landing).
                self.air_control = None;
                // Off the ground and back on it within one step: the velocity never became the world's.
                self.landed = self.ground_velocity == Vec3::ZERO;
            }
            if !was_grounded && let Some(peak) = self.air_peak_y.take() {
                let fall = peak - self.position.y;
                if fall > 1e-3 {
                    self.landed_fall_height = Some(fall);
                }
            }
            let h_speed = Vec3::new(self.velocity.x, 0.0, self.velocity.z).length();
            let steps = self
                .footstep_phase
                .walk(self.velocity, input.yaw, self.crouched, h);
            for _ in 0..steps.min(MAX_FOOTSTEPS_PER_STEP.saturating_sub(self.footsteps.len())) {
                self.footsteps.push(FootstepEvent {
                    position: self.position,
                    material: self.ground_material,
                    speed: h_speed,
                    fluid_ratio: self.fluid_ratio,
                    fluid_surface: input.fluid.map(|c| c.surface),
                });
            }
        } else {
            self.air_peak_y = Some(
                self.air_peak_y
                    .map_or(self.position.y, |p| p.max(self.position.y)),
            );
        }
    }

    /// One substep swimming or diving (T07-018, module docs "Water").
    fn swim_substep(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        gravity: Vec3,
        input: &WalkInput,
    ) {
        let h = SUBSTEP;
        let dive = self.pose == WaterPose::Dive;
        // The crouch key dives in the water: the body stands up as soon as there is room.
        if self.crouched {
            self.crouched = !room_to_stand(world, cfg, self.position);
        }
        let height = if self.crouched {
            cfg.crouch_height
        } else {
            cfg.height
        };

        // The wished direction: the move keys and the rise along the look; swimming, the
        // look's pitch counts only well below the horizon.
        let wish = input.wish.clamp_length_max(1.0);
        let rise = if input.rise.is_finite() {
            input.rise.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let pitch = if input.pitch.is_finite() && (dive || input.pitch < SWIM_FLAT_PITCH) {
            input.pitch
        } else {
            0.0
        };
        let (sy, cy) = input.yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let forward = Vec3::new(-sy * cp, sp, -cy * cp);
        let up = Vec3::new(sy * sp, cp, cy * sp);
        let right = Vec3::new(cy, 0.0, -sy);
        let mut dir = right * wish.x + up * rise + forward * wish.y;
        let flat = Vec2::new(dir.x, dir.z).length();
        if flat > 1.0 {
            dir.x /= flat;
            dir.z /= flat;
        }
        dir.y = dir.y.clamp(-1.0, 1.0);

        // Swimming, up is a jump out of the water, once a second.
        let mut jumped = false;
        if !dive && dir.y >= UP_WISH {
            if self.since_jump > SWIM_JUMP_GAP {
                let power_up_jump =
                    if input.jump_multiplier.is_finite() && input.jump_multiplier > 0.0 {
                        input.jump_multiplier
                    } else {
                        1.0
                    };
                self.velocity.y = cfg.jump_speed * power_up_jump * dir.y;
                self.since_jump = 0.0;
                self.grounded = false;
                self.jumped_from_water = true;
                jumped = true;
            }
            dir.y = 0.0;
        }

        let power_up_speed = if input.speed_multiplier.is_finite() && input.speed_multiplier > 0.0 {
            input.speed_multiplier
        } else {
            1.0
        };
        let mut target = dir * cfg.swim_speed * power_up_speed;
        // T09-896: not up and down.
        if input.sprint && input.sprint_in_water && !self.crouched {
            target.x *= cfg.sprint_multiplier;
            target.z *= cfg.sprint_multiplier;
        }
        let (accel, decel) = (cfg.swim_accel * h, cfg.swim_decel * h);
        // Buoyancy against gravity, by the pose's body density.
        let lift = buoyancy_lift(gravity.length(), self.fluid_ratio, self.fluid_density, dive);
        if dive {
            self.velocity = motor_towards(self.velocity, target, accel, decel);
            self.velocity.y += lift * h;
        } else {
            let horizontal = motor_towards(
                Vec3::new(self.velocity.x, 0.0, self.velocity.z),
                Vec3::new(target.x, 0.0, target.z),
                accel,
                decel,
            );
            self.velocity.x = horizontal.x;
            self.velocity.z = horizontal.z;
            if target.y < 0.0 {
                self.velocity.y = move_towards(
                    Vec3::Y * self.velocity.y,
                    Vec3::Y * target.y,
                    cfg.swim_accel * h,
                )
                .y;
            } else if !jumped {
                self.velocity.y += lift * h;
                self.velocity.y -= self.velocity.y * (WATER_DRAG * self.fluid_ratio * h).min(1.0);
            }
        }
        if self.grounded && self.velocity.y < 0.0 {
            self.velocity.y = 0.0;
        }

        // Move, sliding along what is hit; a wall met may be a bank to climb onto.
        let start = self.position;
        let wished = self.velocity;
        let delta = self.velocity * h;
        let blocked = self.slide(world, cfg, delta, height, false);
        if !jumped
            && wish != Vec2::ZERO
            && let Some((normal, contact)) = blocked
            && normal.y.abs() < cfg.max_slope_cos
            && !self.try_step_up(world, cfg, start, wished, h, (cfg.swim_step_height, height))
            && !dive
            && cfg.auto_jump
            && normal.y < cfg.jump_slope_cos
            && !input.jump
            && self.since_jump > SWIM_JUMP_GAP
        {
            // A bank the swimmer cannot step onto: the original's auto-jump is not barred in the
            // water poses, so the move keys held at a ledge a jump clears jump out of the water.
            // The jump is the full one, not the share that reaches the top: the water's drag eats
            // part of it on the way up.
            let multiplier = if input.jump_multiplier.is_finite() && input.jump_multiplier > 0.0 {
                input.jump_multiplier
            } else {
                1.0
            };
            let full = cfg.jump_speed * multiplier;
            let towards = Vec3::new(dir.x, 0.0, dir.z);
            if self
                .auto_jump(world, cfg, gravity, towards, contact, full)
                .is_some()
            {
                self.velocity = Vec3::new(wished.x, full, wished.z);
                self.grounded = false;
                self.since_jump = 0.0;
                self.auto_jumped = Some(1.0);
                self.jumped_from_water = true;
            }
        }

        // On the bottom, or on a bank, unless rising.
        let mut grounded_now = false;
        let mut ground = None;
        if self.velocity.y <= 0.0
            && let Some(hit) = cast_sphere(
                world,
                self.position + Vec3::Y * cfg.radius,
                cfg.radius,
                Vec3::NEG_Y * (2.0 * SKIN),
            )
            && walkable(world, cfg, &hit).is_some()
        {
            if !hit.started_overlapping {
                self.position.y -= (hit.distance - SKIN).max(0.0);
            }
            grounded_now = true;
            ground = hit.collider;
            self.velocity.y = 0.0;
            self.ground_material = hit.material;
        }
        self.grounded = grounded_now;
        self.ground_collider = ground;
        self.ground_normal = Vec3::ZERO;
        self.footstep_phase = Default::default();
    }

    /// A door or a part of a mover came into the body that stands still: it is pushed aside by as much as it is in it, as
    /// far as the level leaves room (T07-104). Only sideways: what it stands on carries it ([`Self::ride`]), and what comes
    /// down on the head does not press the body into the floor. What it is in deeper than [`ASIDE_MOST`] did not
    /// come a step at a time; the body walks out of that by itself.
    fn step_aside(&mut self, world: &dyn SpatialQuery, cfg: &WalkConfig, height: f32) {
        let (shape, middle) = body(cfg, height);
        let moving = QueryFilter {
            statics: false,
            // What he stands on carries him, however it tilts (a swing).
            exclude: self.ground_collider,
            ..walk_filter()
        };
        let level = QueryFilter {
            dynamics: false,
            leaves: true,
            ..walk_filter()
        };
        let centre = self.position + Vec3::Y * middle;
        let inside = |at: Vec3| {
            world
                .shapecast(&shape, at, Vec3::Y * TOUCH, &moving)
                .ok()
                .flatten()
                .filter(|hit| hit.started_overlapping)
        };
        let Some(hit) = inside(centre) else {
            return;
        };
        let out = Vec3::new(hit.normal.x, 0.0, hit.normal.z);
        if out.length() < ASIDE_LEAST {
            return;
        }
        let out = out.normalize();
        // How deep the part is in the body, the query does not say: the first place clear of it is looked for in steps that
        // double, then between the last two.
        let (mut within, mut clear) = (0.0, SKIN);
        while inside(centre + out * clear).is_some() {
            if clear >= ASIDE_MOST {
                return;
            }
            within = clear;
            clear = (2.0 * clear).min(ASIDE_MOST);
        }
        while clear - within > SKIN {
            let half = (clear + within) * 0.5;
            if inside(centre + out * half).is_some() {
                within = half;
            } else {
                clear = half;
            }
        }
        let push = out * clear;
        let room = world
            .shapecast(&shape, centre, push, &level)
            .ok()
            .flatten()
            .map_or(push.length(), |wall| (wall.distance - SKIN).max(0.0));
        self.position += push.clamp_length_max(room);
    }

    /// Move by `delta`, sliding along surfaces; `height` is this substep's effective body height
    /// (standing or crouched, T09-007). Returns the normal of the last wall that blocked the
    /// move (else of the last surface) and the point met, if any.
    ///
    /// `walking`: the body moves along the ground. A face too steep to stand on, met higher than
    /// [`LOW_EDGE`], is then an upright wall, so that pushing into a rock or the side of a step
    /// never throws the body into the air (where it could neither step up nor jump); a step is
    /// [`Self::try_step_up`]'s. A lower edge (a root, a pebble, a kerb) the round end rides over.
    fn slide(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        delta: Vec3,
        height: f32,
        walking: bool,
    ) -> Option<(Vec3, Vec3)> {
        let mut delta = delta;
        let mut planes = [Vec3::ZERO; MAX_SLIDES];
        let mut last: Option<(Vec3, Vec3)> = None;
        for count in 0..MAX_SLIDES {
            let len = delta.length();
            if len < 1e-6 {
                break;
            }
            let Some(hit) = cast_body(world, cfg, &mut self.position, delta, height, self.lying)
            else {
                self.position += delta;
                break;
            };
            let dir = delta / len;
            let moved = if hit.started_overlapping {
                // Push out of what we are in, then try the rest of the move.
                self.position += hit.normal * SKIN;
                0.0
            } else {
                let travel = (hit.distance - SKIN).clamp(0.0, len);
                self.position += dir * travel;
                travel
            };
            let mut n = hit.normal;
            if walking
                && n.y > 0.0
                && n.y < cfg.max_slope_cos
                && hit.point.y - self.position.y > LOW_EDGE
            {
                n = Vec3::new(n.x, 0.0, n.z).normalize_or(n);
            }
            if last.is_none_or(|(l, _)| {
                l.y.abs() >= cfg.max_slope_cos || n.y.abs() < cfg.max_slope_cos
            }) {
                last = Some((n, hit.point));
            }
            let mut rest = clip(delta - dir * moved, n);
            self.velocity = clip(self.velocity, n);
            // In a crease: a slide along this surface that goes back into an earlier one goes
            // along their shared line only. Two triangles of one rough face are no crease.
            if let Some(&earlier) = planes[..count].iter().find(|p| rest.dot(**p) < -1e-6) {
                let crease = earlier.cross(n).normalize_or_zero();
                rest = crease * rest.dot(crease);
                self.velocity = crease * self.velocity.dot(crease);
            }
            planes[count] = n;
            delta = rest;
        }
        last
    }

    /// The speed of the original's auto-jump at a face met at `contact` while the keys point to
    /// `towards`, as a share of the full jump `full` (module docs "Steps and ledges"); `None` when
    /// there is nothing to jump onto or over.
    fn auto_jump(
        &self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        gravity: Vec3,
        towards: Vec3,
        contact: Vec3,
        full: f32,
    ) -> Option<f32> {
        let face = contact - self.position;
        let face = Vec3::new(face.x, 0.0, face.z);
        let direction = face.try_normalize()?;
        if towards.try_normalize()?.dot(direction) < AUTO_JUMP_LEAST || full <= 0.0 {
            return None;
        }
        let g = gravity.y.abs().max(1.0);
        let height = full * full / (2.0 * g);
        let filter = walk_filter();
        let cast = |from: Vec3, to: Vec3, length: f32| {
            Ray::new(from, to).and_then(|ray| world.raycast(&ray, length, &filter))
        };
        let feet = self.position + Vec3::Y * AUTO_JUMP_RAY_LIFT;
        if cast(feet, Vec3::Y, height).is_some() {
            return None;
        }
        let up = feet + Vec3::Y * height;
        let reach = face.length() * AUTO_JUMP_LOOK_AHEAD;
        if cast(up, direction, reach).is_some() {
            return None;
        }
        let over = up + direction * reach;
        let Some(hit) = cast(over, Vec3::NEG_Y, height + 2.0 * AUTO_JUMP_RAY_LIFT) else {
            return Some(1.0);
        };
        let top = (height + AUTO_JUMP_RAY_LIFT - hit.distance).clamp(0.0, height);
        if hit.normal.y < cfg.jump_slope_cos || top < AUTO_JUMP_LEAST {
            return None;
        }
        Some(((2.0 * g * top).sqrt() / full * AUTO_JUMP_OVERSHOOT).min(1.0))
    }

    /// From `start`, rise by the step height, redo the horizontal part of the substep's move
    /// (`wished`, the velocity before it was blocked, over `h` seconds) and come back down; keep
    /// the result only if it stands on walkable ground and got further, and then keep the speed
    /// too: a step is not a wall. `step` is the step height and this substep's effective body
    /// height (T09-007). Returns whether it stepped.
    fn try_step_up(
        &mut self,
        world: &dyn SpatialQuery,
        cfg: &WalkConfig,
        start: Vec3,
        wished: Vec3,
        h: f32,
        (step_height, height): (f32, f32),
    ) -> bool {
        let flat = Vec3::new(wished.x, 0.0, wished.z) * h;
        // Metres along the move, so that a slow body's steps count too.
        let along = flat.normalize_or_zero();
        // A swimmer's lying capsule keeps its upright one a body's half length (less the radius)
        // off the bank; the climb carries it that far, onto the bank, in one go (**stand-in**,
        // like the climb itself).
        let flat = if self.lying.is_some() {
            along * (flat.length() + (cfg.height * 0.5 - cfg.radius).max(0.0) + LYING_CLIMB_EXTRA)
        } else {
            flat
        };
        let progress = |p: Vec3| (p - start).dot(along);
        let blocked_at_position = self.position;
        let mut trial = self.clone();
        trial.position = start;
        let up = Vec3::Y * step_height;
        let rise = match cast_body(world, cfg, &mut trial.position, up, height, trial.lying) {
            Some(hit) if !hit.started_overlapping => (hit.distance - SKIN).max(0.0),
            Some(_) => return false,
            None => step_height,
        };
        trial.position.y += rise;
        trial.slide(world, cfg, flat, height, true);
        let feet = trial.position + Vec3::Y * cfg.radius;
        match cast_sphere(world, feet, cfg.radius, Vec3::NEG_Y * (rise + SKIN * 2.0)) {
            Some(hit) if !hit.started_overlapping && walkable(world, cfg, &hit).is_some() => {
                trial.position.y -= (hit.distance - SKIN).max(0.0);
            }
            _ => return false,
        }
        let further = progress(trial.position) > progress(blocked_at_position) + 1e-4;
        if further {
            trial.velocity = Vec3::new(wished.x, 0.0, wished.z);
            trial.trail_eye(trial.position.y - start.y);
            *self = trial;
        }
        further
    }
}

/// What the walking body collides with: the static world and the moving colliders on
/// [`Layers::PLATFORM`] (the movers' parts, roadmap T07-059; fixed props and closed doors), not the
/// other moving colliders (living bodies, movable props).
fn walk_filter() -> QueryFilter {
    QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    }
}

/// The body: a capsule standing along +Y from `radius` to `height - radius` above the feet
/// (never shorter than a sphere), and how far above the feet its middle is. `height` is the
/// effective body height for this call (standing or crouched, T09-007).
fn body(cfg: &WalkConfig, height: f32) -> (Shape, f32) {
    let r = cfg.radius;
    let top = (height - r).max(r);
    let shape = Shape::Capsule {
        half_height: (top - r) * 0.5,
        radius: r,
    };
    (shape, (r + top) * 0.5)
}

/// The first thing the body standing at `feet` meets when moved by `delta`, against the static
/// world; a rejected query counts as no hit. `height` is the effective body height for this call
/// (standing or crouched, T09-007).
///
/// A surface the body already touches but moves away from or along does not stop it (standing
/// on a floor does not stop a step up or a walk). Because one cast reports only the nearest
/// contact, such a surface would hide anything behind it, so the body first steps out of it, by
/// its depth plus [`SKIN`] along its normal (moving `feet`), and casts again; at most
/// [`MAX_SLIDES`] times, which bounds the push-out. An overlap it moves into comes back as a hit
/// (one shallower than [`TOUCH`] as a plain touch at distance 0).
///
/// The same goes for a surface the body only touches: the sweep reports one at distance 0 in
/// whatever direction the body goes, so that a body left exactly a radius from a wall (the end of
/// a grazing approach) could neither leave it, walk along it nor jump.
fn cast_body(
    world: &dyn SpatialQuery,
    cfg: &WalkConfig,
    feet: &mut Vec3,
    delta: Vec3,
    height: f32,
    lying: Option<Vec3>,
) -> Option<Hit> {
    let upright = cast_upright(world, cfg, feet, delta, height);
    let Some(axis) = lying else {
        return upright;
    };
    match (upright, cast_lying(world, cfg, *feet, delta, axis)) {
        (Some(a), Some(b)) if b.distance < a.distance => Some(b),
        (a, b) => a.or(b),
    }
}

/// The swimmer's second capsule (T07-066): the player mechanism's `Swimming` template has the
/// upright capsule and one turned to lie along the body's heading, as long as the standing one
/// ([`WalkConfig::height`]) and as wide, its middle at half that height above the feet (data,
/// high, stretched). The query shapes have no turned capsule, so it is swept as a row of
/// spheres of the body's radius along its axis, closer than a radius apart (a dent under 2 cm).
/// Only what lies ahead counts: a surface it touches while moving along or away from it, or is
/// deep in, is left to the body (a swimmer wading in along a wall must not be pushed out of it,
/// nor stopped by it).
fn cast_lying(
    world: &dyn SpatialQuery,
    cfg: &WalkConfig,
    feet: Vec3,
    delta: Vec3,
    axis: Vec3,
) -> Option<Hit> {
    let filter = walk_filter();
    let middle = feet + Vec3::Y * (cfg.height * 0.5);
    let reach = (cfg.height * 0.5 - cfg.radius).max(0.0);
    let shape = Shape::Sphere { radius: cfg.radius };
    let mut nearest: Option<Hit> = None;
    for k in [-2.0, -1.0, 1.0, 2.0] {
        let at = middle + axis * (reach * 0.5 * k);
        let Some(mut hit) = world.shapecast(&shape, at, delta, &filter).ok().flatten() else {
            continue;
        };
        if hit.normal.dot(delta) >= -1e-6 {
            continue;
        }
        if hit.started_overlapping {
            // Pressed into a surface the sphere is moving further into: a shallow overlap is a
            // touch, a block; a deep one (a body that took this pose against a wall) is left to
            // the body's own way out.
            let depth = cfg.radius - (hit.point - at).length();
            if depth > LYING_TOUCH {
                continue;
            }
            hit.started_overlapping = false;
            hit.distance = 0.0;
        }
        if nearest.as_ref().is_none_or(|n| hit.distance < n.distance) {
            nearest = Some(hit);
        }
    }
    nearest
}

fn cast_upright(
    world: &dyn SpatialQuery,
    cfg: &WalkConfig,
    feet: &mut Vec3,
    delta: Vec3,
    height: f32,
) -> Option<Hit> {
    let (shape, middle) = body(cfg, height);
    let r = cfg.radius;
    let top = (height - r).max(r);
    let filter = walk_filter();
    for _ in 0..MAX_SLIDES {
        let mut hit = world
            .shapecast(&shape, *feet + Vec3::Y * middle, delta, &filter)
            .ok()
            .flatten()?;
        let leaving = hit.normal.dot(delta) >= -1e-6;
        if !hit.started_overlapping && !(leaving && hit.distance <= TOUCH) {
            return Some(hit);
        }
        // `point` is the nearest point of the surface; the nearest point of the axis is
        // straight across from it, so the depth is the radius less the distance between them.
        let axis = *feet + Vec3::Y * (hit.point.y - feet.y).clamp(r, top);
        let depth = (r - (hit.point - axis).length()).max(0.0);
        if !leaving {
            // Moving into it. Resting exactly on a surface can round to a hair inside it: that
            // is a touch at 0, not something to be pushed out of.
            if depth <= TOUCH {
                hit.started_overlapping = false;
                hit.distance = 0.0;
            }
            return Some(hit);
        }
        *feet += hit.normal * (depth + SKIN);
    }
    None
}

/// Whether a crouched body with its feet at `feet` has room to stand up: the crouched capsule is
/// moved up by the difference of the heights. As any move of the body, it first steps out of what
/// it only touches: one cast reports the nearest contact, so a wall leaned on would hide the
/// ceiling.
fn room_to_stand(world: &dyn SpatialQuery, cfg: &WalkConfig, mut feet: Vec3) -> bool {
    let needed = (cfg.height - cfg.crouch_height).max(0.0);
    needed <= 0.0
        || cast_upright(world, cfg, &mut feet, Vec3::Y * needed, cfg.crouch_height).is_none()
}

/// One sphere against the static world (the ground probes cast the capsule's bottom end); a
/// rejected query counts as no hit, and so does a surface the sphere already touches but moves
/// away from or along.
fn cast_sphere(world: &dyn SpatialQuery, center: Vec3, radius: f32, delta: Vec3) -> Option<Hit> {
    let filter = walk_filter();
    world
        .shapecast(&Shape::Sphere { radius }, center, delta, &filter)
        .ok()
        .flatten()
        .filter(|hit| !(hit.started_overlapping && hit.normal.dot(delta) >= -1e-6))
}

/// The floor right under the feet when the body's own round end cannot find it: it touches a
/// steep face or a wall first, and one cast reports only the nearest contact, so that face would
/// hide the floor and leave the body "in the air" while it stands. A thinner sphere, clear of what
/// the body leans on, looks again. The distance returned is the body's own (on a slope the two
/// spheres touch at different depths).
fn floor_beside(world: &dyn SpatialQuery, cfg: &WalkConfig, feet: Vec3) -> Option<Hit> {
    let radius = cfg.radius * FLOOR_PROBE_SHARE;
    let mut hit = cast_sphere(
        world,
        feet + Vec3::Y * radius,
        radius,
        Vec3::NEG_Y * FLOOR_PROBE_REACH,
    )?;
    if hit.started_overlapping || hit.normal.y < cfg.max_slope_cos {
        return None;
    }
    hit.distance = (hit.distance - (cfg.radius - radius) * (1.0 / hit.normal.y - 1.0)).max(0.0);
    Some(hit)
}

/// The normal of the ground a hit below the body is, or `None` when it is not ground. The
/// contact normal of a sphere resting on the rim of a ledge leans, so it only counts as ground
/// when it leans less than [`RIM_COS`] (45 degrees) or when the surface itself is ground (T07-085:
/// up to [`WalkConfig::max_slope_cos`]); the surface is found by a short ray down just past the
/// contact point, onto the ledge, and its normal is the ground's (not the rim's).
fn walkable(world: &dyn SpatialQuery, cfg: &WalkConfig, hit: &Hit) -> Option<Vec3> {
    if hit.normal.y <= 0.0 {
        return None;
    }
    if hit.normal.y >= LEVEL_GROUND_CONTACT {
        return Some(hit.normal);
    }
    let inward = -Vec3::new(hit.normal.x, 0.0, hit.normal.z).normalize_or_zero();
    let surface = Ray::new(hit.point + inward * 0.02 + Vec3::Y * 0.05, Vec3::NEG_Y)
        .and_then(|ray| world.raycast(&ray, 0.1, &walk_filter()))
        .map(|h| h.normal)
        .filter(|n| n.y >= cfg.max_slope_cos);
    if hit.normal.y >= RIM_COS {
        Some(surface.unwrap_or(hit.normal))
    } else {
        surface
    }
}

/// Remove the part of `v` that goes into a surface with normal `n`.
fn clip(v: Vec3, n: Vec3) -> Vec3 {
    v - n * v.dot(n).min(0.0)
}

/// Move `from` towards `to` by at most `max`.
/// One step of the original's motion joint (T07-075): a velocity motor along the wished direction
/// whose force may push at most `accel` (a speed per step) along it and brake at most `decel`,
/// and two side rows that bring any speed across the wish to nothing at `decel` too. So a
/// swimmer picks speed up along its wish at the water record's acceleration, but sheds an
/// overshoot and a drift sideways (a turn's old heading) at the much smaller deceleration; with
/// no wish the whole velocity is shed at `decel`.
fn motor_towards(velocity: Vec3, target: Vec3, accel: f32, decel: f32) -> Vec3 {
    let speed = target.length();
    if speed < 1e-6 {
        return move_towards(velocity, Vec3::ZERO, decel);
    }
    let axis = target / speed;
    let along = velocity.dot(axis);
    let across = velocity - axis * along;
    let along = if along < speed {
        (along + accel).min(speed)
    } else {
        (along - decel).max(speed)
    };
    axis * along + move_towards(across, Vec3::ZERO, decel)
}

fn move_towards(from: Vec3, to: Vec3, max: f32) -> Vec3 {
    let d = to - from;
    let len = d.length();
    if len <= max || len < 1e-9 {
        to
    } else {
        from + d / len * max
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
