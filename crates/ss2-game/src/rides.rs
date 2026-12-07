//! What a ride is (roadmap T09-162): the seats of a puppet parameter file, how the ride moves and
//! shoots when the player sits in it, and the player's choice of a seat. Data and arithmetic only;
//! [`crate::entities::GameplayWorld`] keeps who sits where and [`crate::play::PlaySession`]
//! drives.
//!
//! Specs: `docs/re/puppet-carry-rides.md` (seats, flags, `FindBestSeat`),
//! `docs/re/brain-rides.md` (registration), `docs/re/vehicles.md` (the movement records) and
//! `docs/re/camera-tables.md` (the ride cameras).
//!
//! **Stand-ins.** A hovercraft and a rolling ball move as a walker with the record's speeds,
//! accelerations and jump speed: no spring suspension, lean or rolling mass. A turret's gun turns
//! at the record's speed without its acceleration. The entering and exiting animation sequences
//! are not played: boarding and leaving are immediate. Aircraft cannot be flown (roadmap).

use ss2_core::math::{Mat4, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_format_mdl::Model;
use ss2_vfs::{Vfs, VfsPath};

use crate::enemy_attacks::{self, ShootBlast};
use crate::model_attach::AttachmentRig;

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

/// One seat of a ride (`SPuppetSeatData`).
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    /// `psd_idSeatName`.
    pub name: String,
    /// `psd_sfSeatFlags`.
    pub flags: u32,
    /// The seat's attachment in the ride's model space.
    pub at: Vec3,
    /// The enter point of the first way to the seat, in model space.
    pub enter: Option<Vec3>,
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
}

/// What moving the ride means.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RideKind {
    /// A fixed gun: it turns towards where the player looks.
    Turret {
        /// Radians per second.
        turn_rate: f32,
    },
    /// A hovercraft or a rolling ball: driven over the ground.
    Ground(Mobility),
    /// Anything else (aircraft, mounts): the player cannot steer it.
    Other,
}

/// A ride camera: `cc_fMinPitch`/`cc_fMaxPitch` and the distances behind and above the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RideCamera {
    /// Lowest look, radians.
    pub min_pitch: f32,
    /// Highest look, radians.
    pub max_pitch: f32,
    /// Metres behind.
    pub behind: f32,
    /// Metres above.
    pub above: f32,
}

impl RideCamera {
    /// The camera `Databases/Cameras.rsc` names `name` (`camera-tables.md`; a graph is taken at
    /// level look), `3rdPersonRideCamera` for any other.
    #[must_use]
    pub fn named(name: &str) -> Self {
        let (min, max, behind, above) = match name {
            "HoverFighterCamera" | "HoverFighterCameraPyramid" => (-45.0, 45.0, 5.0, 0.5),
            "RollingBallCamera" => (-45.0, 40.0, 6.57, 2.3),
            "TurretsCamera" => (-30.0, 45.0, 4.68, 2.066),
            "FlyingSaucer" => (-45.0, 45.0, 5.72, 0.5),
            "HelicopterCamera" => (-45.0, 45.0, 23.0, 8.5),
            _ => (-30.0, 35.0, 5.85, 1.646_f32),
        };
        Self {
            min_pitch: f32::to_radians(min),
            max_pitch: f32::to_radians(max),
            behind,
            above,
        }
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

fn mobility(root: &ParamObject) -> Option<Mobility> {
    if let Some(forward) = number(root, "hpp_fMaxVelForward") {
        return Some(Mobility {
            forward,
            backward: number(root, "hpp_fMaxVelBackward").unwrap_or(forward),
            side: number(root, "hpp_fMaxVelSide").unwrap_or(forward),
            accel: number(root, "hpp_fFrontAcceleration").unwrap_or(30.0),
            decel: number(root, "hpp_fFrontDecceleration").unwrap_or(15.0),
            jump: number(root, "hpp_fMaxJumpVelocity").unwrap_or(0.0),
        });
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
    let seats = seat_data
        .iter()
        .map(|seat| Seat {
            name: text(seat, "psd_idSeatName"),
            flags: flags_of(seat, "psd_sfSeatFlags"),
            at: place(&text(seat, "psd_idSeatAttachment")).unwrap_or(Vec3::Y),
            enter: contained(object(seat, "psd_csoWaysToSeat"))
                .next()
                .and_then(|way| place(&text(way, "wts_idEnterPointAttachment"))),
        })
        .collect();
    let kind = if let Some(turn_rate) = crate::turret::turn_rate_of(root) {
        RideKind::Turret { turn_rate }
    } else {
        mobility(root).map_or(RideKind::Other, RideKind::Ground)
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

/// `local` of a ride's model in the world.
#[must_use]
pub fn ride_point(world_from_model: Mat4, local: Vec3) -> Vec3 {
    world_from_model.transform_point3(local)
}

#[cfg(test)]
#[path = "rides_tests.rs"]
mod tests;
