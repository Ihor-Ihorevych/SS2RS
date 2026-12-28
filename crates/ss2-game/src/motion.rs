//! A puppet's movement record and the multipliers of its movement step (roadmap T09-088; the
//! turning half is T09-097): which of its environment records a puppet moves by, how fast it
//! walks, and how the band's velocity adjuster and the mover's speed multiplier combine.
//!
//! Specs: `docs/re/brain-movement.md` sections 2.1, 2.3 and 3.4, `puppet-record-members.md`
//! section 8, `puppet-legged-classes.md`, `puppet-vehicle-classes.md`. **Read in the decompiled
//! game code** (no spec covers the movement step yet, T01-141/T01-142 are open): the legged
//! puppet's environment-record choice and dip content, `GetCurrentVelocityMultiplier`,
//! `GetCurrentNominalVelocity`, the legged `GetDeclaredNominalVelocity` and the aircraft's.
//!
//! ## The medium (`brain-movement.md` section 2.1)
//!
//! The band lookup asks the puppet for its medium. A legged puppet answers from its pose and the
//! pose from its moving abilities: **`MA_FLY` set means the fly pose** (the movement step makes it
//! so unconditionally), and the fly pose is the air medium **and** the air environment record
//! (speed and turn rates); the swim and dive poses are water (T09-098): a puppet whose abilities
//! include `MA_SWIM` and that is more than half under a fluid of density 1000 or more swims, and
//! more than 0.99 under dives ([`FluidContact`]; the numbers are the original's, the fluid
//! contact is the engine's own measure of the hull in the level's water, T07-065). The water
//! medium looks its bands up in the water list and moves by the water record. The water's lift
//! holds it in those poses, and a puppet on its way drives up and down too (T09-411,
//! [`crate::ground::water_drive`]). **Stand-in:** a diver with nowhere to go swims up; none of the
//! 381 shipped bands is a water band, so a
//! swimmer in water has no band to engage by (as the data says it has in the original). Every
//! other pose is land. An aircraft is always air. Everything else is land. The abilities are the
//! `.ep`'s own, changed by whatever `CBAChangeMovingAbilities` did ([`crate::action_run::AbilityMask`]).
//! In the retail data this agrees with the earlier stand-in ("a state with only air bands is air")
//! for every one of the 178 distinct placed (parameter file, behaviour, state) triples, and now it
//! is the puppet that decides: Dragon, ZumZum, Harpy, flying Kleer and the jet-pack soldier walk
//! on their air record's speed, as the cut-down `.cb` bands (air bands only) imply.
//!
//! ## The speed
//!
//! A legged puppet's nominal speed is `SpeedMin + (SpeedMax - SpeedMin) x en_fRnd` of its current
//! environment record; an aircraft's is `app_fMaxFrontVel`. What a mover steps by is that times
//! `GetCurrentVelocityMultiplier`, **the product of five factors**: the band's
//! `ava_fSpeedMultiplier` (`en_ava`), the mover's `mc_fSpeedMultiplier` (`en_fMoverMultiplier`,
//! 1 when there is no mover), the puppet's own `en_fSpeedMultiplier` (1: only a local move or a
//! patrol sets it), the floor's (`sm_fMovementSpeedMultiplier` of the physical material stood on,
//! `crate::entities` `material_glue`; applied apart from these) and the
//! **difficulty's `dif_fEnemySpeedMultiplier`**, which applies to a puppet whose behaviour is
//! evil-aligned (`cb_baAligment` 1) and whose `.ep` does not set `ma_bSameVelocityAllDifficulties`.
//! (`enemy-runtime-behavior.md` found no reader of that difficulty member; this is it.) The earlier
//! "provisional product" of the two band-side multipliers was right as far as it went.
//!
//! The other four members of the band's velocity adjuster: acceleration and deceleration scale
//! the motion joint's force (`GetCurrentAcceleration`/`Deceleration` = `en_ava` x the puppet's own
//! multiplier x the record's number). The walk's inertia (`crate::inertia`), the flights and the
//! rolling ball use them; the puppet's own multiplier is the patrol's
//! ([`Motion::patrol_thrust`], else 1). All 381 bands carry 1 for both, and for the two rotation
//! multipliers. The rotation multipliers scale the turn rates ([`crate::facing`]).

use ss2_format_cb::{Medium, VelocityAdjuster};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_vfs::Vfs;

use crate::level_files;

/// `MA_WALK`.
pub const MA_WALK: u32 = 1;
/// `MA_FLY`: the puppet is in the fly pose.
pub const MA_FLY: u32 = 2;
/// `MA_SWIM`.
pub const MA_SWIM: u32 = 4;
/// `MA_CANSTRAFEH`.
pub const MA_CAN_STRAFE_H: u32 = 8;
/// `MA_CANMOVEBACKWARD`.
pub const MA_CAN_MOVE_BACKWARD: u32 = 32;

/// A pair of record members `Min`/`Max` (`CLPEnvironmentParams::GetInstanceMoveSpeed` and the
/// rotation limit of the legged movement step both read `Min + (Max - Min) x en_fRnd`).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Range {
    /// The minimum.
    pub min: f32,
    /// The maximum.
    pub max: f32,
}

impl Range {
    /// `(max - min) x t + min`.
    #[must_use]
    pub fn blend(self, t: f32) -> f32 {
        (self.max - self.min) * t + self.min
    }
}

impl Environment {
    /// The turn rate in radians per second ([`crate::facing`]): the record's rotation range
    /// blended by the puppet's `en_fRnd` `rnd`, times the band's rotation multiplier from
    /// `en_ava` (moving or standing as `thrusting` says); a patrol multiplies it by its own
    /// (`crate::patrol::PatrolState::turn_multiplier`). 3e38 in the data (4 records) means no
    /// limit.
    #[must_use]
    pub fn turn_rate(&self, thrusting: bool, rnd: f32, ava: &VelocityAdjuster) -> f32 {
        let (range, multiplier) = if thrusting {
            (self.moving_rotation, ava.moving_rotation)
        } else {
            (self.standing_rotation, ava.standing_rotation)
        };
        (range.blend(rnd) * multiplier).to_radians()
    }
}

/// One of a legged puppet's three environment records (`SPuppetEnvironmentParams`): land, air,
/// water, or the aircraft's single flight record.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Environment {
    /// `pep_fAcceleration` (the motion joint's force per unit of mass).
    pub acceleration: f32,
    /// `pep_fDecceleration`.
    pub deceleration: f32,
    /// `pep_fSpeedMin`/`pep_fSpeedMax`: the per-puppet range of the nominal speed.
    pub speed: Range,
    /// `pep_fMovingRotationMin`/`Max`: turn rate in degrees per second while the puppet pushes
    /// forward ([`crate::facing`]).
    pub moving_rotation: Range,
    /// `pep_fStandingRotationMin`/`Max`: the same while it does not.
    pub standing_rotation: Range,
    /// The speed below which the movement counts as a walk ([`crate::moving_anim`]), metres per
    /// second.
    pub slow_limit: f32,
}

/// The movement model of a puppet's `.ep` class (module docs: "The medium").
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Model {
    /// A walker (`SLeggedPuppetParams`, `SGenericLeggedPuppetParams`): three environment records.
    #[default]
    Legged,
    /// An aircraft (`SAircraftPuppetParams`): always air.
    Aircraft,
}

/// What the movement step reads of a puppet's `.ep` (T09-088, T09-097).
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Motion {
    /// The movement model.
    pub model: Model,
    /// The land, air and water records (`lpp_pepLand`, `lpp_pepAir`, `lpp_pepWater`, in the order
    /// the file stores them); an aircraft has only its air record.
    pub environments: [Option<Environment>; 3],
    /// `ma_maMovingAbilities` as the file stores it.
    pub abilities: u32,
    /// `ma_fAllowedHorAngleForMovingForward`, degrees: how far from its wanted direction a puppet
    /// may face and still walk ([`crate::facing`]).
    pub allowed_angle: f32,
    /// `ma_bSameVelocityAllDifficulties`.
    pub same_velocity_all_difficulties: bool,
    /// `lpbp_fMaxLookAroundAngleH`, degrees: how far the foe may be from the body's heading
    /// before a standing puppet turns its body ([`crate::facing`]); 0 for an aircraft.
    pub look_cone: f32,
    /// `ma_fStepUpHeight2`: the highest step the puppet climbs, metres (the navigation mover's
    /// step limit, [`crate::navigation`]).
    pub step_up: f32,
    /// `ma_fStepDownHeight`: the farthest drop it takes, metres.
    pub step_down: f32,
    /// `ma_fAllowedFallHeight`: the fall that costs nothing, metres (10,000 where the record
    /// puts no limit); with the step-down height it bounds the ledge a puppet walks off
    /// ([`crate::ground`]).
    pub fall_height: f32,
    /// `lpbp_fJumpUpVelocity`: the vertical speed of a full jump, metres per second (10, 11 or 15
    /// in the retail files; [`DEFAULT_JUMP_SPEED`] for a puppet that is not legged). What a puppet
    /// climbs is what this jump reaches ([`crate::ground`], T09-134).
    pub jump_speed: f32,
    /// `lpbp_fMaxValidSlopeForJump`, degrees: the steepest surface a jump starts from or lands on
    /// (60 or 70 in the retail files).
    pub jump_slope: f32,
    /// `ma_fPatrolingAccelMultiplier` and `ma_fPatrolingDeccelMultiplier`: what the brain's own
    /// patrol multiplies the acceleration and deceleration by (`None`: 1 and 1).
    pub patrol_thrust: Option<(f32, f32)>,
    /// The speed that says how far ahead a point it runs through counts
    /// ([`crate::goal_point`]), from `mpp_esEnemySize`, metres per second.
    pub pass_speed: f32,
    /// `ma_fInitialSteerRadius` of a puppet that slows down for a goal inside its steering circle
    /// (`ma_bUseSteeringRadius` and `ma_bSlowDownWhenGPIsInSteerR`), metres; 0 for every other.
    pub steer_radius: f32,
    /// `ma_fHorAngleForMaxSteering`, radians, of one that measures that radius anew while it
    /// turns at this limit (`ma_bAdjustSteeringRadius`); `None` for every other.
    pub steer_limit: Option<f32>,
    /// `ma_fHorAngleForMaxSteering` of an aircraft, radians: below it the turn slows
    /// ([`crate::facing::Turning::step_eased`]); 0 for every other (T09-858).
    #[serde(default)]
    pub turn_ease: f32,
}

/// The speeds of the enemy size classes 0 to 5 for a point that is run through; another value
/// counts as 5. The class of a record that stores none is 1.
const PASS_SPEEDS: [f32; 6] = [0.5, 1.0, 2.5, 5.0, 10.0, 25.0];

/// `lpbp_fJumpUpVelocity` of a puppet without a legged body record (the human enemies' value:
/// the player's jumps in the shipped demos leave the ground at 9.6 to 10 m/s).
pub const DEFAULT_JUMP_SPEED: f32 = 10.0;
/// `lpbp_fMaxValidSlopeForJump` of a puppet without a legged body record, degrees.
pub const DEFAULT_JUMP_SLOPE: f32 = 60.0;

fn slot(medium: Medium) -> usize {
    match medium {
        Medium::Land => 0,
        Medium::Air => 1,
        Medium::Water => 2,
    }
}

/// The fraction of a puppet's body under water above which it is in the dive pose
/// (`PP_DIVE`; also the line the breath and the dive's sounds use).
pub const DIVE_FROM: f32 = 0.99;
/// The fraction under water above which a puppet that may swim is in the swim pose (`PP_SWIM`).
pub const SWIM_FROM: f32 = 0.5;
/// The least density a fluid has to have to carry a swimming puppet, kilograms per cubic metre
/// (the campaign's water is 1000; a puppet in thinner stuff walks on).
pub const SWIM_MIN_DENSITY: f32 = 1000.0;

/// Which pose a legged puppet is in while it is in water.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterPose {
    /// Over half under: the swim pose.
    Swim,
    /// Under all but a hundredth: the dive pose.
    Dive,
}

/// How a legged puppet's body touches a fluid (`en_fFluidRatio` and `en_fFluidDensity`, written
/// by the physics each step; here by `GameplayWorld::step_fluid_contacts`).
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct FluidContact {
    /// The fraction of the body under the fluid, 0 to 1.
    pub ratio: f32,
    /// The fluid's density; 0 with no fluid.
    pub density: f32,
    /// The puppet floats: the water holds it off the floor ([`crate::ground::Footing::Floating`]).
    pub afloat: bool,
}

impl FluidContact {
    /// The pose this contact puts a puppet that **may swim** (`MA_SWIM`) in, if any: more than
    /// [`DIVE_FROM`] under dives, more than [`SWIM_FROM`] swims, and the fluid must be at least
    /// [`SWIM_MIN_DENSITY`] thick (`CLeggedPuppetEntity`'s movement step).
    ///
    /// A floating one keeps swimming as long as it touches the water: it floats at
    /// [`SWIM_FROM`] under, the very threshold. **Stand-in** for the original, which keeps the
    /// pose for a moment after the water last held the body.
    #[must_use]
    pub fn pose(self) -> Option<WaterPose> {
        if self.density < SWIM_MIN_DENSITY {
            None
        } else if self.ratio > DIVE_FROM {
            Some(WaterPose::Dive)
        } else if self.ratio > SWIM_FROM || (self.afloat && self.ratio > 0.0) {
            Some(WaterPose::Swim)
        } else {
            None
        }
    }
}

impl Motion {
    /// The medium a puppet with the moving abilities `abilities` is in while out of the water
    /// (module docs).
    #[must_use]
    pub fn medium(&self, abilities: u32) -> Medium {
        self.medium_in(abilities, FluidContact::default())
    }

    /// The water pose of a legged puppet with `abilities` touching a fluid as `contact` does:
    /// none for one that flies (the fly pose wins) or may not swim, none for an aircraft.
    #[must_use]
    pub fn water_pose(&self, abilities: u32, contact: FluidContact) -> Option<WaterPose> {
        if self.model == Model::Legged && abilities & MA_FLY == 0 && abilities & MA_SWIM != 0 {
            contact.pose()
        } else {
            None
        }
    }

    /// The medium the puppet is in touching a fluid as `contact` does: the water for the swim and
    /// dive poses ([`Self::water_pose`]), else as [`Self::medium`] says.
    #[must_use]
    pub fn medium_in(&self, abilities: u32, contact: FluidContact) -> Medium {
        match self.model {
            Model::Aircraft => Medium::Air,
            Model::Legged if abilities & MA_FLY != 0 => Medium::Air,
            Model::Legged if self.water_pose(abilities, contact).is_some() => Medium::Water,
            Model::Legged => Medium::Land,
        }
    }

    /// The environment record the puppet moves by in `medium`.
    #[must_use]
    pub fn environment(&self, medium: Medium) -> Option<&Environment> {
        self.environments[slot(medium)].as_ref()
    }

    /// `GetDeclaredNominalVelocity` for the puppet whose `en_fRnd` is `rnd`, in `medium`.
    #[must_use]
    pub fn nominal_speed(&self, medium: Medium, rnd: f32) -> Option<f32> {
        self.environment(medium).map(|e| e.speed.blend(rnd))
    }

    /// Read the movement record from a parameter file's root; `None` for a class that does not
    /// walk or fly by its own record (turrets, the player, ...).
    #[must_use]
    pub fn from_params(params: &EntityParams) -> Option<Self> {
        let root = &params.root;
        let class = params.class_chain.first().map_or("", String::as_str);
        let moving = root
            .members
            .iter()
            .filter_map(|m| m.value.as_object())
            .find(|o| o.class == "SMovingAbilities");
        let step_up = moving
            .and_then(|m| float(m, "SMovingAbilities", "ma_fStepUpHeight2"))
            .unwrap_or(crate::navigation::DEFAULT_STEP_UP);
        let step_down = moving
            .and_then(|m| float(m, "SMovingAbilities", "ma_fStepDownHeight"))
            .unwrap_or(crate::navigation::DEFAULT_STEP_DOWN);
        let fall_height = moving
            .and_then(|m| float(m, "SMovingAbilities", "ma_fAllowedFallHeight"))
            .unwrap_or(crate::ground::DEFAULT_FALL_HEIGHT);
        let (abilities, allowed_angle, same) = moving.map_or((0, 180.0, false), |m| {
            (
                match m.get("SMovingAbilities", "ma_maMovingAbilities") {
                    Some(ParamValue::Enum { value, .. }) => *value,
                    Some(v) => v.as_i64().map_or(0, |i| i as u32),
                    None => 0,
                },
                float(m, "SMovingAbilities", "ma_fAllowedHorAngleForMovingForward")
                    .unwrap_or(180.0),
                m.get("SMovingAbilities", "ma_bSameVelocityAllDifficulties")
                    .and_then(ParamValue::as_i64)
                    .is_some_and(|v| v != 0),
            )
        });
        let (model, environments) = match class {
            "SLeggedPuppetParams" | "SGenericLeggedPuppetParams" => {
                let mut records = root
                    .members
                    .iter()
                    .filter_map(|m| m.value.as_object())
                    .filter(|o| o.class == "SPuppetEnvironmentParams")
                    .map(environment_of);
                let land = records.next()?;
                (Model::Legged, [land, records.next()?, records.next()?])
            }
            "SAircraftPuppetParams" => {
                let front = float(root, "SAircraftPuppetParams", "app_fMaxFrontVel")?;
                let turn = float(root, "SAircraftPuppetParams", "app_fAngVelH")?;
                let flight = Environment {
                    acceleration: float(root, "SAircraftPuppetParams", "app_fFrontAcceleration")
                        .unwrap_or(1.0),
                    deceleration: float(root, "SAircraftPuppetParams", "app_fFrontDeceleration")
                        .unwrap_or(1.0),
                    speed: Range {
                        min: front,
                        max: front,
                    },
                    moving_rotation: Range {
                        min: turn,
                        max: turn,
                    },
                    standing_rotation: Range {
                        min: turn,
                        max: turn,
                    },
                    slow_limit: crate::moving_anim::DEFAULT_SLOW_LIMIT,
                };
                (Model::Aircraft, [None, Some(flight), None])
            }
            // T09-858: a hover craft that steers itself (the enemy `Levitator`) walks on the land
            // record the walkers' rules use: its top speed ahead, its front jets' acceleration, and
            // its heading motor's rate (`hpp_fMaxHVelocity`) for turning. It stays the walker
            // model so that a saved game keeps one set of model names.
            "SHovercraftPuppetParams" => {
                let front = float(root, "SHovercraftPuppetParams", "hpp_fMaxVelForward")?;
                let turn = float(root, "SHovercraftPuppetParams", "hpp_fMaxHVelocity")?;
                let jets = float(root, "SHovercraftPuppetParams", "hpp_fFrontAcceleration");
                let hover = Environment {
                    acceleration: jets.unwrap_or(1.0),
                    deceleration: float(root, "SHovercraftPuppetParams", "hpp_fFrontDecceleration")
                        .or(jets)
                        .unwrap_or(1.0),
                    speed: Range {
                        min: front,
                        max: front,
                    },
                    moving_rotation: Range {
                        min: turn,
                        max: turn,
                    },
                    standing_rotation: Range {
                        min: turn,
                        max: turn,
                    },
                    slow_limit: crate::moving_anim::DEFAULT_SLOW_LIMIT,
                };
                (Model::Legged, [Some(hover), None, None])
            }
            _ => return None,
        };
        let body = root
            .members
            .iter()
            .filter_map(|m| m.value.as_object())
            .find(|o| o.class == "SLeggedPuppetBodyParams" || o.class == "SPuppetBodyParams");
        let legged_body = |name: &str| body.and_then(|b| float(b, "SLeggedPuppetBodyParams", name));
        let look_cone = legged_body("lpbp_fMaxLookAroundAngleH").unwrap_or(0.0);
        let jump_speed = legged_body("lpbp_fJumpUpVelocity").unwrap_or(DEFAULT_JUMP_SPEED);
        let jump_slope = legged_body("lpbp_fMaxValidSlopeForJump").unwrap_or(DEFAULT_JUMP_SLOPE);
        let patrol_thrust = moving.map(|m| {
            let get = |name| float(m, "SMovingAbilities", name).unwrap_or(1.0);
            (
                get("ma_fPatrolingAccelMultiplier"),
                get("ma_fPatrolingDeccelMultiplier"),
            )
        });
        let size = enemy_size_of(root);
        let pass_speed = *PASS_SPEEDS.get(size as usize).unwrap_or(&5.0);
        let on = |name: &str| {
            moving
                .and_then(|m| m.get("SMovingAbilities", name))
                .and_then(ParamValue::as_i64)
                .is_some_and(|v| v != 0)
        };
        let steer_radius = if on("ma_bUseSteeringRadius") && on("ma_bSlowDownWhenGPIsInSteerR") {
            moving
                .and_then(|m| float(m, "SMovingAbilities", "ma_fInitialSteerRadius"))
                .unwrap_or(10.0)
        } else {
            0.0
        };
        let steer_limit = (steer_radius > 0.0 && on("ma_bAdjustSteeringRadius")).then(|| {
            moving
                .and_then(|m| float(m, "SMovingAbilities", "ma_fHorAngleForMaxSteering"))
                .unwrap_or(45.0)
                .to_radians()
        });
        // The original eases aircraft, hover craft and wheeled vehicles so, not walkers or turrets.
        let turn_ease = if model == Model::Aircraft || class == "SHovercraftPuppetParams" {
            moving
                .and_then(|m| float(m, "SMovingAbilities", "ma_fHorAngleForMaxSteering"))
                .unwrap_or(0.0)
                .to_radians()
        } else {
            0.0
        };
        Some(Self {
            model,
            turn_ease,
            pass_speed,
            steer_radius,
            steer_limit,
            environments,
            abilities,
            allowed_angle,
            same_velocity_all_difficulties: same,
            look_cone,
            step_up,
            step_down,
            fall_height,
            jump_speed,
            jump_slope,
            patrol_thrust,
        })
    }

    /// Read the movement record of the parameter file at `path`.
    #[must_use]
    pub fn read(vfs: &dyn Vfs, path: &str) -> Option<Self> {
        Self::from_params(&*level_files::params(vfs, path).ok()?)
    }
}

/// `mpp_esEnemySize` of a parameter file's root: 0 to 5, and 1 when the file does not store it.
fn enemy_size_of(root: &ParamObject) -> u32 {
    root.members
        .iter()
        .filter_map(|m| m.value.as_object())
        .find(|o| o.class == "CMiscPupeptParams")
        .and_then(|o| match o.get("CMiscPupeptParams", "8") {
            Some(ParamValue::Enum { value, .. }) => Some(*value),
            Some(v) => v.as_i64().map(|i| i as u32),
            None => None,
        })
        .unwrap_or(1)
}

/// The size class of the parameter file at `path`, whatever its puppet's class (a rolling ball has
/// one too, though no [`Motion`]); `None` when it cannot be read.
#[must_use]
pub fn read_enemy_size(vfs: &dyn Vfs, path: &str) -> Option<u8> {
    let params = level_files::params(vfs, path).ok()?;
    Some(u8::try_from(enemy_size_of(&params.root)).unwrap_or(u8::MAX))
}

fn float(o: &ParamObject, owner: &str, name: &str) -> Option<f32> {
    o.get(owner, name)
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
}

fn environment_of(o: &ParamObject) -> Option<Environment> {
    let f = |name: &str| float(o, "SPuppetEnvironmentParams", name);
    Some(Environment {
        acceleration: f("1")?,
        deceleration: f("2")?,
        speed: Range {
            min: f("3")?,
            max: f("4")?,
        },
        moving_rotation: Range {
            min: f("5")?,
            max: f("6")?,
        },
        standing_rotation: Range {
            min: f("pep_fStandingRotationMin")?,
            max: f("pep_fStandingRotationMax")?,
        },
        slow_limit: f("7").unwrap_or(crate::moving_anim::DEFAULT_SLOW_LIMIT),
    })
}

/// The factors of `GetCurrentVelocityMultiplier` that are the puppet's own, not the band's: the
/// difficulty's enemy speed (module docs) and `en_fSpeedMultiplier` (1: nothing sets it here).
/// `evil` is the behaviour's alignment being `BA_EVIL`; a puppet without a behaviour has none and
/// is never scaled by the difficulty.
#[must_use]
pub fn puppet_speed_multiplier(motion: Option<&Motion>, evil: bool, difficulty: f32) -> f32 {
    let same = motion.is_some_and(|m| m.same_velocity_all_difficulties);
    if evil && !same { difficulty } else { 1.0 }
}

/// The band-side factor of `GetCurrentVelocityMultiplier`: `en_ava`'s speed multiplier times the
/// mover's `mc_fSpeedMultiplier` (`mover` is 1 when there is no mover).
#[must_use]
pub fn band_speed_multiplier(ava: &VelocityAdjuster, mover: f32) -> f32 {
    ava.speed * mover
}

#[cfg(test)]
#[path = "motion_tests.rs"]
pub(crate) mod tests;
