//! What a ride is (roadmap T09-162): the seats of a puppet parameter file, how the ride moves and
//! shoots when the player sits in it, and the player's choice of a seat. Data and arithmetic only;
//! [`crate::entities::GameplayWorld`] keeps who sits where and [`crate::play::PlaySession`]
//! drives.
//!
//! Specs: `docs/re/puppet-carry-rides.md` (seats, flags, `FindBestSeat`),
//! `docs/re/brain-rides.md` (registration), `docs/re/vehicles.md` (the movement records) and
//! `docs/re/camera-tables.md` (the ride cameras).
//!
//! T09-169: a seat also says how its rider sits (the seat's sitting and moving clips, played by
//! the rider's model) and how he gets on and off (the first way's entering and exiting sequences,
//! [`RideAnim`]); a turret's gun speeds up and slows down at its record's gun acceleration
//! ([`crate::turret::spin_step`]).
//!
//! **Stand-ins.** A hovercraft, a rolling ball and a ridden walker (the dinosaurs) move as a
//! walker with the record's speeds, accelerations and jump speed: no spring suspension, lean or
//! rolling mass. Only the first way to a seat is used, and a sequence's ride clips are not played
//! (no shipped sequence has one). Aircraft cannot be flown (roadmap).

use ss2_core::math::{Mat4, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_format_mdl::Model;
use ss2_vfs::{Vfs, VfsPath};

use crate::enemy_attacks::{self, ShootBlast};
use crate::model_attach::AttachmentRig;
use crate::motion::Motion;

/// `SF_WAY_POINT_SEAT`: not a seat to sit on.
pub const SEAT_WAY_POINT: u32 = 2;
/// `SF_RIDER_DIES_WITH_RIDE`.
pub const SEAT_RIDER_DIES: u32 = 8;
/// `SF_PLAYER_CANT_SEAT`.
pub const SEAT_NO_PLAYER: u32 = 16;
/// `SF_PLAYER_CAN_BE_DAMAGED`: without it the player in the seat is invulnerable.
pub const SEAT_PLAYER_DAMAGED: u32 = 32;
/// `SF_PLAYER_CANT_EXIT`.
pub const SEAT_NO_EXIT: u32 = 128;

/// `ggp_fAllowedPlayerDistanceFromSeat`.
pub const SEAT_REACH: f32 = 8.0;

/// One step of a seat's entering or exiting sequence (`SRideAndRiderAnim`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RideAnim {
    /// `rra_idRiderAnim`: the clip the rider plays (empty: none).
    pub rider: String,
    /// `rra_idRideAnim`: the clip the ride plays (empty: none).
    pub ride: String,
    /// `rra_bLerpRiderPlacement`: the rider is moved between the enter point and the seat as the
    /// clip plays.
    pub lerp: bool,
    /// `rra_bPlayReversed`: the rider's clip plays from its end to its start.
    pub reversed: bool,
}

/// One seat of a ride (`SPuppetSeatData`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seat {
    /// `psd_idSeatName`.
    pub name: String,
    /// `psd_sfSeatFlags`.
    pub flags: u32,
    /// The seat's attachment in the ride's model space.
    pub at: Vec3,
    /// The enter point of the first way to the seat, in model space.
    pub enter: Option<Vec3>,
    /// `psd_idSeatAttachment`: the ride model's attachment the rider sits on.
    pub attachment: String,
    /// `psd_idSittingAnim`: the clip the rider loops while the ride stands (empty: none).
    pub sitting: String,
    /// `psd_idRiderAnimRideMoving`: the clip the rider loops while the ride moves (empty: the
    /// sitting clip goes on).
    pub moving: String,
    /// The first way's entering sequence (`wts_csoEnteringAnimSequence`).
    pub entering: Vec<RideAnim>,
    /// The first way's exiting sequence (`wts_csoExitingAnimSequence`).
    pub exiting: Vec<RideAnim>,
}

impl Seat {
    /// The clip its rider loops: the moving clip while the ride moves (when the seat has one),
    /// else the sitting clip; `None` when the seat names neither.
    #[must_use]
    pub fn rider_clip(&self, ride_moving: bool) -> Option<&str> {
        if ride_moving && !self.moving.is_empty() {
            return Some(&self.moving);
        }
        (!self.sitting.is_empty()).then_some(self.sitting.as_str())
    }
}

/// How a vehicle moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mobility {
    /// Top speed forward, metres per second.
    pub forward: f32,
    /// Top speed backward.
    pub backward: f32,
    /// Top speed sideways.
    pub side: f32,
    /// Acceleration.
    pub accel: f32,
    /// Deceleration with no input.
    pub decel: f32,
    /// Upward speed of a jump.
    pub jump: f32,
    /// How fast it turns to the way the player looks, radians per second.
    pub turn: f32,
}

/// How fast a hovercraft or a rolling ball turns to the way the player looks, radians per second
/// (`hpp_fMaxHVelocity` of the hover fighter, 150 degrees a second).
pub const VEHICLE_TURN: f32 = 150.0 * std::f32::consts::PI / 180.0;

/// What moving the ride means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RideKind {
    /// A fixed gun: it turns towards where the player looks.
    Turret {
        /// The gun's top turning speed, radians per second.
        turn_rate: f32,
        /// How fast the gun's turning speeds up and slows down, radians per second squared
        /// (`tpp_fGunAcceleration`, `tpp_fGunDecceleration`); infinite: at once.
        accel: f32,
        /// See `accel`.
        decel: f32,
    },
    /// A hovercraft, a rolling ball or a ridden walker (the dinosaurs): driven over the ground.
    Ground(Mobility),
    /// Anything else (aircraft, mounts): the player cannot steer it.
    Other,
}

/// A ride camera of `Databases/Cameras.rsc` (`docs/re/camera-tables.md`): the pitch range
/// (`cc_fMinPitch`/`cc_fMaxPitch`) and the distances behind and above the target as graphs over
/// the pitch, points of (pitch in degrees, metres) joined by straight lines and held flat past
/// the ends (a constant graph has one point).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideCamera {
    /// Lowest look, radians.
    pub min_pitch: f32,
    /// Highest look, radians.
    pub max_pitch: f32,
    /// Metres behind the target, over the pitch.
    pub behind: &'static [(f32, f32)],
    /// Metres above the ride, over the pitch.
    pub above: &'static [(f32, f32)],
}

/// The value of the graph `points` at `x`.
fn sample(points: &[(f32, f32)], x: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return 0.0;
    };
    if x <= first.0 {
        return first.1;
    }
    if x >= last.0 {
        return last.1;
    }
    for pair in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            let t = if x1 > x0 { (x - x0) / (x1 - x0) } else { 1.0 };
            return y0 + (y1 - y0) * t;
        }
    }
    last.1
}

impl RideCamera {
    /// The camera `Databases/Cameras.rsc` names `name` (`camera-tables.md`), `3rdPersonRideCamera`
    /// for any other ride camera. The player's own third-person cameras (`3rdPersonCamera`,
    /// `3rdPersonCamera_Close`) are here too ([`crate::third_person`]).
    #[must_use]
    pub fn named(name: &str) -> Self {
        type Graph = &'static [(f32, f32)];
        let (min, max, behind, above): (f32, f32, Graph, Graph) = match name {
            "HoverFighterCamera" => (-45.0, 45.0, &[(0.0, 5.0)], &[(0.0, 0.5)]),
            "HoverFighterCameraPyramid" => (
                -45.0,
                45.0,
                &[(0.0, 5.0), (34.9429, 4.63678)],
                &[(0.0, 0.5), (35.0426, 1.44661)],
            ),
            "RollingBallCamera" => (-45.0, 40.0, &[(0.0, 6.57)], &[(0.0, 2.3)]),
            "TurretsCamera" => (-30.0, 45.0, &[(0.0, 4.68)], &[(0.0, 2.066), (30.0, 2.3)]),
            "FlyingSaucer" => (-45.0, 45.0, &[(0.0, 5.72)], &[(0.0, 0.5)]),
            "HelicopterCamera" => (
                -45.0,
                45.0,
                &[(-2.09512, 23.0493), (84.1715, 22.2993)],
                &[(-0.92751, 8.50837), (88.0909, 8.10282)],
            ),
            "Dino_M_Camera" => (-30.0, 30.0, &[(0.0, 7.0)], &[(0.0, 3.0)]),
            "Dino_S_Camera" => (-30.0, 30.0, &[(0.0, 6.21001)], &[(0.0, 3.096)]),
            // T09-222: the two cameras of a puppet seen in the third person.
            "3rdPersonCamera" => (
                -90.0,
                70.0,
                &[
                    (-90.0, 0.0),
                    (-45.0, 0.05),
                    (-30.0, 0.4),
                    (-15.0, 0.8),
                    (0.118_676, 1.026_98),
                    (15.0, 0.8),
                    (30.0, 0.4),
                    (45.0, 0.05),
                    (90.0, 0.0),
                ],
                &[(-90.0, 1.5), (-0.016_205, 1.870_33), (90.0, 1.5)],
            ),
            "3rdPersonCamera_Close" => (-90.0, 70.0, &[(0.0, 4.0)], &[(0.0, 1.424)]),
            _ => (-30.0, 35.0, &[(0.0, 5.85)], &[(0.0, 1.646)]),
        };
        Self {
            min_pitch: min.to_radians(),
            max_pitch: max.to_radians(),
            behind,
            above,
        }
    }

    /// How far behind the target the camera is at the pitch `pitch` (radians, up positive).
    #[must_use]
    pub fn behind_at(&self, pitch: f32) -> f32 {
        sample(self.behind, pitch.to_degrees())
    }

    /// How far above the ride the target is at the pitch `pitch` (radians, up positive).
    #[must_use]
    pub fn above_at(&self, pitch: f32) -> f32 {
        sample(self.above, pitch.to_degrees())
    }

    /// Where the camera looking along `forward` at the pitch `pitch` is put for a ride at
    /// `position` whose `op_fCameraOriginOffsetY` is `origin`, and the point it is pulled back
    /// from (the original's third-person placement, read in its decompiled game code): the target
    /// is above the ride by the graph's height and the offset, and the camera is the graph's
    /// distance back from it along the whole look, so that it rises as the player looks down.
    #[must_use]
    pub fn place(&self, position: Vec3, origin: f32, forward: Vec3, pitch: f32) -> (Vec3, Vec3) {
        let target = position + Vec3::Y * (self.above_at(pitch) + origin);
        (target, target - forward * self.behind_at(pitch))
    }
}

/// The attack of the ride the player's primary fire button starts (`sp_pfPlayerFire` 1).
#[derive(Clone, Debug, PartialEq)]
pub struct RideGun {
    /// Seconds between two shots.
    pub period: f32,
    /// The blasts, fired one per shot in turn (left barrel, right barrel).
    pub blasts: Vec<ShootBlast>,
    /// Where each blast leaves the model, in model space.
    pub barrels: Vec<Vec3>,
    /// The clip the ride plays as it shoots (`sa_idShootAnimation`; empty: none).
    pub animation: String,
}

/// Everything about one ride's parameter file.
#[derive(Clone, Debug, PartialEq)]
pub struct RideProfile {
    /// Its seats (every shipped ride has one).
    pub seats: Vec<Seat>,
    /// How it moves.
    pub kind: RideKind,
    /// The camera behind it.
    pub camera: RideCamera,
    /// `op_fCameraOriginOffsetY`.
    pub camera_origin: f32,
    /// What the player shoots with from it.
    pub gun: Option<RideGun>,
}

fn object<'a>(of: &'a ParamObject, name: &str) -> Option<&'a ParamObject> {
    of.find(name).and_then(ParamValue::as_object)
}

fn text(of: &ParamObject, name: &str) -> String {
    match of.find(name) {
        Some(ParamValue::Ident(s) | ParamValue::Text(s)) => s.clone(),
        _ => String::new(),
    }
}

fn number(of: &ParamObject, name: &str) -> Option<f32> {
    of.find(name)
        .and_then(ParamValue::as_f64)
        .map(|v| v as f32)
        .filter(|v| v.is_finite())
}

/// The entries of a `CScriptObjectContainer`.
fn contained(of: Option<&ParamObject>) -> impl Iterator<Item = &ParamObject> {
    of.and_then(|c| c.get("CScriptObjectContainer", "1"))
        .and_then(ParamValue::as_list)
        .unwrap_or(&[])
        .iter()
        .filter_map(ParamValue::as_object)
}

fn flags_of(of: &ParamObject, name: &str) -> u32 {
    match of.find(name) {
        Some(ParamValue::Enum { value, .. }) => *value,
        other => other
            .and_then(ParamValue::as_i64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0),
    }
}

fn mobility(params: &EntityParams) -> Option<Mobility> {
    let root = &params.root;
    if let Some(forward) = number(root, "hpp_fMaxVelForward") {
        return Some(Mobility {
            forward,
            backward: number(root, "hpp_fMaxVelBackward").unwrap_or(forward),
            side: number(root, "hpp_fMaxVelSide").unwrap_or(forward),
            accel: number(root, "hpp_fFrontAcceleration").unwrap_or(30.0),
            decel: number(root, "hpp_fFrontDecceleration").unwrap_or(15.0),
            jump: number(root, "hpp_fMaxJumpVelocity").unwrap_or(0.0),
            turn: VEHICLE_TURN,
        });
    }
    if let Some(walker) = walker_mobility(params) {
        return Some(walker);
    }
    let top = number(root, "rbpp_fMaxLinearVelocity")?;
    let accel = number(root, "rbpp_fLinearAccel").unwrap_or(15.0);
    Some(Mobility {
        forward: top,
        backward: top,
        side: top,
        accel,
        decel: accel,
        jump: number(root, "rbpp_fMaxJumpVelocity").unwrap_or(0.0),
        turn: VEHICLE_TURN,
    })
}

/// A walking ride (the dinosaurs): the player's keys ask it for its land record's speed, as its
/// operator, and it turns at its moving rotation speed; backwards and sideways only as its moving
/// abilities allow.
fn walker_mobility(params: &EntityParams) -> Option<Mobility> {
    let motion = Motion::from_params(params)?;
    if motion.model != crate::motion::Model::Legged {
        return None;
    }
    let land = motion.environment(ss2_format_cb::Medium::Land)?;
    let forward = land.speed.max;
    if !(forward.is_finite() && forward > 0.0) {
        return None;
    }
    let allowed = |flag: u32| {
        if motion.abilities & flag != 0 {
            forward
        } else {
            0.0
        }
    };
    Some(Mobility {
        forward,
        backward: allowed(crate::motion::MA_CAN_MOVE_BACKWARD),
        side: allowed(crate::motion::MA_CAN_STRAFE_H),
        accel: land.acceleration,
        decel: land.deceleration,
        jump: motion.jump_speed,
        turn: land.moving_rotation.max.to_radians(),
    })
}

fn gun(root: &ParamObject, rig: &AttachmentRig, vfs: &dyn Vfs) -> Option<RideGun> {
    let attacks = object(root, "pp_paPuppetAttack")?;
    let process = attacks
        .find("pa_aspShoot")
        .and_then(ParamValue::as_list)?
        .iter()
        .filter_map(ParamValue::as_object)
        .find(|p| flags_of(p, "sp_pfPlayerFire") == 1)?;
    let series = enemy_attacks::shoot_series_of(process, vfs);
    if series.blasts.is_empty() {
        return None;
    }
    let period = series
        .animations
        .iter()
        .map(|a| a.period)
        .find(|p| *p > 0.0)
        .unwrap_or(0.25);
    let animation = series
        .animations
        .first()
        .map(|a| a.id.clone())
        .unwrap_or_default();
    let barrels = series
        .blasts
        .iter()
        .map(|b| {
            rig.place_at_rest(&b.attachment)
                .map_or(Vec3::Y, |p| p.position)
        })
        .collect();
    Some(RideGun {
        period,
        blasts: series.blasts,
        barrels,
        animation,
    })
}

/// The ride the parameter file at `path` describes; `None` when it has no seat.
#[must_use]
pub fn read_ride(vfs: &dyn Vfs, path: &str) -> Option<RideProfile> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    let root = &params.root;
    let seat_data: Vec<&ParamObject> = contained(
        root.get("SPuppetParams", "4")
            .and_then(ParamValue::as_object),
    )
    .collect();
    if seat_data.is_empty() {
        return None;
    }
    let rig = root
        .get("SPuppetParams", "2")
        .and_then(ParamValue::as_object)
        .and_then(|body| body.find("pbp_pmcModel"))
        .and_then(ParamValue::as_file)
        .and_then(|p| VfsPath::new(p).ok())
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|b| Model::from_bytes(&b).ok())
        .map_or_else(
            || AttachmentRig::with_origin_slots([]),
            |m| AttachmentRig::from_model(vfs, &m),
        );
    let place = |name: &str| rig.place_at_rest(name).map(|p| p.position);
    let sequence = |way: Option<&ParamObject>, name: &str| -> Vec<RideAnim> {
        contained(way.and_then(|w| object(w, name)))
            .map(|step| RideAnim {
                rider: text(step, "rra_idRiderAnim"),
                ride: text(step, "rra_idRideAnim"),
                lerp: number(step, "rra_bLerpRiderPlacement").is_some_and(|v| v != 0.0),
                reversed: number(step, "rra_bPlayReversed").is_some_and(|v| v != 0.0),
            })
            .collect()
    };
    let seats = seat_data
        .iter()
        .map(|seat| {
            let way = contained(object(seat, "psd_csoWaysToSeat")).next();
            let attachment = text(seat, "psd_idSeatAttachment");
            Seat {
                name: text(seat, "psd_idSeatName"),
                flags: flags_of(seat, "psd_sfSeatFlags"),
                at: place(&attachment).unwrap_or(Vec3::Y),
                enter: way.and_then(|way| place(&text(way, "wts_idEnterPointAttachment"))),
                attachment,
                sitting: text(seat, "psd_idSittingAnim"),
                moving: text(seat, "psd_idRiderAnimRideMoving"),
                entering: sequence(way, "wts_csoEnteringAnimSequence"),
                exiting: sequence(way, "wts_csoExitingAnimSequence"),
            }
        })
        .collect();
    let kind = if let Some(turn_rate) = crate::turret::turn_rate_of(root) {
        let (accel, decel) = crate::turret::gun_acceleration_of(root);
        RideKind::Turret {
            turn_rate,
            accel,
            decel,
        }
    } else {
        mobility(&params).map_or(RideKind::Other, RideKind::Ground)
    };
    let operating = object(root, "pp_opOperatingParams");
    Some(RideProfile {
        seats,
        kind,
        camera: RideCamera::named(
            &object(root, "pp_cCameras")
                .map(|c| text(c, "pp_id3rdPersonRideCamera"))
                .unwrap_or_default(),
        ),
        camera_origin: operating
            .and_then(|o| number(o, "op_fCameraOriginOffsetY"))
            .unwrap_or(0.0),
        gun: gun(root, &rig, vfs),
    })
}

/// `SPuppetHealthParams.1` of the parameter file at `path`: the health a character made from it
/// starts with.
#[must_use]
pub fn nominal_health(vfs: &dyn Vfs, path: &str) -> Option<i64> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    EntityParams::from_bytes(&bytes)
        .ok()?
        .root
        .get("SPuppetParams", "1")?
        .as_object()?
        .get("SPuppetHealthParams", "1")?
        .as_i64()
}

/// `FindBestSeat`'s score of a seat at `seat` seen from `eye` along the unit vector `forward`:
/// nearer and nearer to the aim is better (0 to 2); `None` out of [`SEAT_REACH`] or out of the
/// cone, which narrows from 80 degrees at the seat to 20 degrees at the reach.
#[must_use]
pub fn seat_score(eye: Vec3, forward: Vec3, seat: Vec3) -> Option<f32> {
    let to = seat - eye;
    let distance = to.length();
    if !distance.is_finite() || distance > SEAT_REACH {
        return None;
    }
    let t = distance / SEAT_REACH;
    let dot = to.normalize_or_zero().dot(forward);
    let cone = (80.0 - t * 60.0_f32).to_radians().cos();
    if dot <= cone {
        return None;
    }
    let aim = if dot < 1.0 {
        (dot - cone) / (1.0 - cone)
    } else {
        1.0
    };
    Some(1.0 - t + aim)
}

/// How the player sits in his ride, or gets on or off it, this frame (T09-169): what his body
/// plays and where it is, for the app to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct RiderPose {
    /// The ride.
    pub ride: ss2_sim::EntityId,
    /// The seat's index in the ride's profile.
    pub seat: usize,
    /// The clip his model plays (`None`: the seat names none).
    pub clip: Option<String>,
    /// Seconds into it.
    pub at: f32,
    /// The clip loops (sitting) rather than plays once (getting on or off).
    pub looping: bool,
    /// How far he is from the enter point onto the seat, 0 to 1 (1: sitting).
    pub on: f32,
    /// The enter point: where his feet are off the ride, and his heading there.
    pub off: (Vec3, f32),
}

/// `local` of a ride's model in the world.
#[must_use]
pub fn ride_point(world_from_model: Mat4, local: Vec3) -> Vec3 {
    world_from_model.transform_point3(local)
}

#[cfg(test)]
#[path = "rides_tests.rs"]
mod tests;
