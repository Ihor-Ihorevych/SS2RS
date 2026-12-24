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
//! T09-230: the ride camera hangs over the ride's eyes, not its feet ([`RideCamera::place`]); a
//! ride's gun fires each blast its shooting clip names, at the clip's time ([`RideGun`],
//! [`GunClock`]); the ride's HUD picture is read ([`RideProfile::icon`]).
//!
//! T09-233: the player gets into the ride whose free seat his view points nearest to, without
//! the view having to meet the ride's body (`TryFindBestRideAndSeat`,
//! [`crate::entities::GameplayWorld::ride_to_board`]). A gun whose shooting clip loops (the
//! machine gun turret's `Fire`) starts it once, at its fitted speed, and ends it with its clip for
//! the end of the shooting ([`GunPass::looping`], [`RideGun::reload`], [`GunClock::ended`]).
//!
//! T09-225: a hovercraft banks into its turns and side steps ([`Lean`]); a turret's gun tilts to
//! the way it aims, and the bone it tilts about is named here ([`GUN_BONES`],
//! [`RideProfile::gun_pivot`]). The hover fighter's run-over record is for its brain, the player's ramming is its kick
//! record ([`crate::entities::GameplayWorld::kick_from_ride`]).
//!
//! T09-245: a turret's gun tilts only as far as its model's up-down joint lets it
//! ([`RideProfile::gun_limits`], [`crate::turret_joint`]), and the seat of a turret hangs on the
//! part the gun tilts with ([`Seat::on_gun`]), so the rider tilts with it
//! ([`crate::entities::GameplayWorld::seat_point`]).
//!
//! T09-168: an aircraft is flown ([`RideKind::Air`], [`crate::ride_flight`]), and a ride's
//! secondary fire key starts its `sp_pfPlayerFire` 2 attack ([`RideProfile::secondary`]: the
//! player's helicopter has one, its machine gun; T09-225 missed it, it read only the vehicles).
//!
//! **Stand-ins.** A hovercraft, a rolling ball and a ridden walker (the dinosaurs) move as a
//! walker with the record's speeds, accelerations and jump speed: no spring suspension or
//! rolling mass (the rolling ball's shell only turns as it rolls, T09-238,
//! [`crate::entities::GameplayWorld::ball_turn`]). Only the first way to a seat is used, and a
//! sequence's ride clips are not played (no shipped sequence has one).

use ss2_core::math::{Mat4, Vec3};
use ss2_format_ep::{EntityParams, ParamObject, ParamValue};
use ss2_format_mdl::Model;
use ss2_vfs::{Vfs, VfsPath};

use crate::enemy_attacks::{self, ShootBlast};
use crate::model_attach::AttachmentRig;
use crate::model_clips::{BlastKind, ModelClips};
use crate::motion::Motion;

/// `SF_RIDER_CAN_SHOOT_OWN_WEAPON`.
pub const SEAT_OWN_WEAPON: u32 = 1;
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
/// `SF_NON_PLAYER_IS_INVOULNERABLE`: whoever but a player sits there cannot be hurt.
pub const SEAT_NON_PLAYER_INVULNERABLE: u32 = 64;
/// Ours, not a `psd_sfSeatFlags` bit: the file's `op_idOperatorSeat` names this seat, and the ride
/// drives itself only while its operator is on it.
pub const SEAT_OPERATOR: u32 = 1 << 16;

/// `ggp_fAllowedPlayerDistanceFromSeat`.
pub const SEAT_REACH: f32 = 8.0;

/// One step of a seat's entering or exiting sequence (`SRideAndRiderAnim`).
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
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
    /// The seat hangs on the part of the model the gun tilts with (T09-245: every retail
    /// turret's does), so it tilts with the gun.
    pub on_gun: bool,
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
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
    /// How fast that turning speeds up and slows down, radians per second squared: a
    /// hovercraft's `hpp_fAngAccelH` (T09-838); `None`: it turns at its full rate at once.
    #[serde(default)]
    pub turn_accel: Option<f32>,
    /// How it leans into a turn: a hovercraft only (T09-225).
    pub lean: Option<Lean>,
    /// A hovercraft's suspension, jets and jump (T09-243).
    #[serde(default)]
    pub hover: Option<crate::hover::Hover>,
    /// A walker without the strafe ability (the dinosaurs): it turns its body to where the keys
    /// send it and walks there, instead of side-stepping (T09-285).
    pub turns_to_walk: bool,
    /// How a rolling ball jumps (T09-849); `None` for every other ride.
    #[serde(default)]
    pub ball_jump: Option<crate::hover::BallJump>,
    /// The seat of a rolling ball turns to the way the keys send it and keeps turning there with
    /// none held, instead of following the look (T09-838).
    #[serde(default)]
    pub seat_follows_keys: bool,
    /// How a walking ride's body turns (T09-495); `None` for a ride that is not a walker.
    #[serde(default)]
    pub footing: Option<Footing>,
}

/// What a ridden walker's body turn needs of its record (T09-495, [`crate::facing`]): the turn
/// rate while it stands (`pep_fStandingRotationMax`), how far the look may stray before the
/// standing body follows it (`lpbp_fMaxLookAroundAngleH`), the angle inside which it may thrust
/// (`ma_fAllowedHorAngleForMovingForward`) and its moving abilities.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Footing {
    /// The turn rate while it stands, radians per second.
    pub standing_turn: f32,
    /// The look cone, radians.
    pub look_cone: f32,
    /// `ma_fAllowedHorAngleForMovingForward`, degrees.
    pub allowed_angle: f32,
    /// `ma_maMovingAbilities`.
    pub abilities: u32,
}

/// How a hovercraft banks (`hpp_fMaxLeanBanking`, `hpp_fAngAccelB`, `hpp_fMaxBVelocity`): the
/// original sets the banking joint's wanted angle to the share of its turn (and side step) times
/// the lean, and the joint's motor takes it there at the banking speed and force.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Lean {
    /// The most it banks, radians.
    pub max: f32,
    /// How fast it banks, radians per second.
    pub speed: f32,
    /// How fast the banking speeds up and slows down, radians per second squared.
    pub accel: f32,
}

impl Lean {
    /// The bank the wanted turn `turn` (-1 to 1, positive to the left) and side step `side` (-1 to
    /// 1, positive to the right) ask for, radians, positive with the right side up.
    #[must_use]
    pub fn wanted(&self, turn: f32, side: f32) -> f32 {
        (turn - side).clamp(-1.0, 1.0) * self.max
    }

    /// The bank and its speed `dt` seconds on. With `wanted`, the joint's motor takes the bank
    /// `bank` there at the banking speed and force; with `None` (no ray of the joint touches
    /// ground, T09-796) nothing holds the body, so it keeps the speed `speed` it has, until it
    /// reaches `limit` radians either way.
    #[must_use]
    pub fn step(
        &self,
        (bank, speed): (f32, f32),
        wanted: Option<f32>,
        limit: f32,
        dt: f32,
    ) -> (f32, f32) {
        let Some(wanted) = wanted else {
            let coasted = bank + speed * dt.max(0.0);
            let held = coasted.clamp(-limit, limit);
            return (held, if held == coasted { speed } else { 0.0 });
        };
        let (change, speed) = crate::turret::spin_step(
            bank,
            wanted,
            speed,
            self.speed,
            (self.accel, self.accel),
            dt,
        );
        (bank + change, speed)
    }
}

/// How fast a hovercraft turns to the way the player looks, radians per second
/// (`hpp_fMaxHVelocity` of the hover fighter, 150 degrees a second).
pub const VEHICLE_TURN: f32 = 150.0 * std::f32::consts::PI / 180.0;

/// The same for the seat of a rolling ball whose file does not say (`rbpp_fSeatRotationVelocity`).
const SEAT_TURN: f32 = std::f32::consts::TAU;

/// What moving the ride means.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
    /// An aircraft (`SAircraftPuppetParams`, T09-168): flown ([`crate::ride_flight`]).
    Air(crate::ride_flight::Flight),
    /// Anything else: the player cannot steer it.
    Other,
}

/// A ride camera of `Databases/Cameras.rsc` (`docs/re/camera-tables.md`): the pitch range
/// (`cc_fMinPitch`/`cc_fMaxPitch`) and the distances behind and above the target as graphs over
/// the pitch, points of (pitch in degrees, metres) joined by straight lines and held flat past
/// the ends (a constant graph has one point).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RideCamera {
    /// Lowest look, radians.
    pub min_pitch: f32,
    /// Highest look, radians.
    pub max_pitch: f32,
    /// Metres behind the target, over the pitch.
    #[serde(deserialize_with = "known_graph")]
    pub behind: &'static [(f32, f32)],
    /// Metres above the ride, over the pitch.
    #[serde(deserialize_with = "known_graph")]
    pub above: &'static [(f32, f32)],
}

/// Every camera [`RideCamera::named`] knows apart from the default.
const CAMERA_NAMES: [&str; 11] = [
    "HoverFighterCamera",
    "HoverFighterCameraPyramid",
    "RollingBallCamera",
    "TurretsCamera",
    "FlyingSaucer",
    "HelicopterCamera",
    "Dino_M_Camera",
    "Dino_S_Camera",
    "3rdPersonCamera",
    "3rdPersonCamera_Close",
    "3rdPersonRideCamera",
];

/// A saved graph read back as the table's own.
fn known_graph<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<&'static [(f32, f32)], D::Error> {
    let saved = <Vec<(f32, f32)> as serde::Deserialize>::deserialize(deserializer)?;
    CAMERA_NAMES
        .into_iter()
        .map(RideCamera::named)
        .flat_map(|c| [c.behind, c.above])
        .find(|graph| **graph == *saved)
        .ok_or_else(|| serde::de::Error::custom("a camera graph that is not in the table"))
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

    /// Where the camera looking along `forward` at the pitch `pitch` is put for a puppet whose
    /// eyes are at `eye` and whose `op_fCameraOriginOffsetY` is `origin`, and the point it is
    /// pulled back from (the original's third-person placement, read in its decompiled game
    /// code): the target is above the puppet's **eyes** (`GetViewOrigin`: `pbp_vViewOrigin` times
    /// the puppet's stretch above its placement, [`crate::entities::PuppetRuntime::eye_point`]) by
    /// the graph's height and the offset, neither stretched, and the camera is the graph's
    /// distance back from it along the whole look, so that it rises as the player looks down.
    /// The same placement serves a ride (the ride's eyes) and the player seen in the third person
    /// (his own).
    #[must_use]
    pub fn place(&self, eye: Vec3, origin: f32, forward: Vec3, pitch: f32) -> (Vec3, Vec3) {
        let target = eye + Vec3::Y * (self.above_at(pitch) + origin);
        (target, target - forward * self.behind_at(pitch))
    }
}

/// The attack of the ride the player's primary fire button starts (`sp_pfPlayerFire` 1).
///
/// A shot is one pass of a shooting clip ([`GunPass`]; a ride with several clips plays them in
/// turn, the hover fighter's `Fire_Left` and `Fire_Right`), and its blasts leave at the clip's
/// own shoot events (`OnAnimEventShootingBlast`, read in the decompiled game code), each blast as
/// often as the clip names it: the machine gun turret's `Fire` clip fires `Blast01` and
/// `Blast02` in every pass, so it fires two bullets each 0.2 s.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RideGun {
    /// The blasts of the attack.
    pub blasts: Vec<ShootBlast>,
    /// Where each blast leaves the model at rest, in model space.
    pub barrels: Vec<Vec3>,
    /// The shooting clips, played in turn, one a shot (at least one).
    pub passes: Vec<GunPass>,
    /// `sp_idReloadAnimation`: the clip the ride plays once when the player stops shooting
    /// (empty: none). The machine gun turret's `Unprepare` sounds the gun's rattle dying away.
    pub reload: String,
    /// `sp_fWaitAfterShooting`: how long after a series of shots ends before the next may start.
    #[serde(default)]
    pub wait_after: f32,
}

/// One shot of a ride's gun: a pass of a shooting clip (`SShootAnimation`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GunPass {
    /// The clip the ride plays (`sa_idShootAnimation`; empty: none).
    pub animation: String,
    /// Seconds until the next shot (`sa_fShootPeriod`; the clip's speed is scaled to it when
    /// `sa_bScaleAnimationSpeed` is set).
    pub period: f32,
    /// How fast the clip plays: its own length over the period when scaled, else 1 (T09-233:
    /// its picture and its sounds go at this speed, not only its blasts).
    pub speed: f32,
    /// `sa_bLoopShootAnimation`: the clip is started once, at the first shot, and loops until
    /// the shooting stops (`docs/re/puppet-attacks.md` section 4, `PlayCGSAnim` and
    /// `UnprepareCGS`); else it is played once a shot.
    pub looping: bool,
    /// Its blasts, by time into the shot. Empty when the clip could not be read: then the shot
    /// fires one blast at its start, the blasts in turn (a stand-in).
    pub events: Vec<RideShot>,
}

/// One blast of a ride's shot.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RideShot {
    /// Seconds into the shot.
    pub at: f32,
    /// Which of [`RideGun::blasts`].
    pub blast: usize,
    /// Where it leaves the model, in model space (the barrel's attachment as the clip has it
    /// then).
    pub barrel: Vec3,
}

impl RideGun {
    /// The clip of shot number `shot`.
    #[must_use]
    pub fn pass(&self, shot: usize) -> Option<&GunPass> {
        self.passes.get(shot % self.passes.len().max(1))
    }

    /// The blasts of shot number `shot` that leave between `from` (included) and `to` (not)
    /// seconds into it.
    #[must_use]
    pub fn due(&self, shot: usize, from: f32, to: f32) -> Vec<RideShot> {
        let within = |at: f32| from <= at && at < to;
        let Some(pass) = self.pass(shot) else {
            return Vec::new();
        };
        if pass.events.is_empty() {
            let n = self.blasts.len();
            return if n > 0 && within(0.0) {
                let blast = shot % n;
                vec![RideShot {
                    at: 0.0,
                    blast,
                    barrel: self.barrels.get(blast).copied().unwrap_or(Vec3::Y),
                }]
            } else {
                Vec::new()
            };
        }
        pass.events
            .iter()
            .filter(|e| within(e.at))
            .copied()
            .collect()
    }
}

/// The fire button on a ride's gun: a new shot each pass's period while the button is held, and
/// the blasts of the shot under way as their time comes. A shot once started plays out when the
/// button is let go (a stand-in: whether the original cuts the clip short was not read).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GunClock {
    /// Seconds until the next shot may start (at most one step below 0).
    cooldown: f32,
    /// The shot under way: its number and the seconds into it.
    shot: Option<(usize, f32)>,
    /// Shots started.
    shots: usize,
    /// A series of shots is under way: the button was held since the last end of one.
    series: bool,
    /// The button was let go during the series: no further shot belongs to it.
    let_go: bool,
}

impl GunClock {
    /// One step of `dt` seconds with the button `fire` held (and the gun free to fire): the number
    /// of the shot that started now, if one did (the ride then plays its clip), and the blasts
    /// that leave.
    pub fn step(&mut self, gun: &RideGun, fire: bool, dt: f32) -> (Option<usize>, Vec<RideShot>) {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.cooldown = (self.cooldown - dt).max(-dt);
        let mut started = None;
        self.let_go |= self.series && !fire;
        if fire
            && !self.let_go
            && self.cooldown <= 0.0
            && let Some(pass) = gun.pass(self.shots)
        {
            self.cooldown += pass.period.max(1e-3);
            self.shot = Some((self.shots, 0.0));
            started = Some(self.shots);
            self.shots += 1;
            self.series = true;
        }
        let Some((shot, into)) = self.shot else {
            return (started, Vec::new());
        };
        let due = gun.due(shot, into, into + dt);
        self.shot = Some((shot, into + dt));
        (started, due)
    }

    /// Whether the shooting ended at this step, with the button `fire` let go and the last shot's
    /// period over (T09-233: the ride's looping shooting clip ends and its clip for the end of the
    /// shooting plays, `UnprepareCGS`). Once a series; no new one starts for `wait_after` seconds
    /// ([`RideGun::wait_after`]).
    pub fn ended(&mut self, fire: bool, wait_after: f32) -> bool {
        let ended = self.series && (self.let_go || !fire) && self.cooldown <= 0.0;
        if ended {
            self.series = false;
            self.let_go = false;
            self.cooldown += wait_after.max(0.0);
        }
        ended
    }
}

/// Everything about one ride's parameter file.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RideProfile {
    /// Its seats (every shipped ride has one).
    pub seats: Vec<Seat>,
    /// How it moves.
    pub kind: RideKind,
    /// The camera behind it.
    pub camera: RideCamera,
    /// `op_fCameraOriginOffsetY`.
    pub camera_origin: f32,
    /// What the player shoots with from it: the primary fire key's attack (`sp_pfPlayerFire` 1).
    pub gun: Option<RideGun>,
    /// The secondary fire key's attack (`sp_pfPlayerFire` 2; T09-168: the player's helicopter's
    /// machine gun, its rockets being the primary).
    pub secondary: Option<RideGun>,
    /// `mpp_ptxRideIcon`: the picture of the vehicle HUD element while the player rides it (the
    /// texture's path; `None`: the element's own, `vehicles_ATV`).
    pub icon: Option<String>,
    /// `mpp_ptxRideAmmoIcon`: the picture of the vehicle ammunition HUD element while the player rides it and its
    /// shot count is not -1 (T09-246; the texture's path; `None`: the element shows the count alone).
    pub ammo_icon: Option<String>,
    /// A turret's gun pivot in model space, the bone its gun tilts about (T09-225; `None`: no
    /// such bone, or not a turret).
    pub gun_pivot: Option<Vec3>,
    /// How far the gun tilts, down (negative) and up, radians: its model's up-down joint's limits
    /// (T09-245, [`crate::turret_joint::pitch_limits`]); `None` when they are not read
    /// ([`crate::turret::PITCH_RANGE`] holds).
    pub gun_limits: Option<(f32, f32)>,
    /// The file has a shooting attack (`pa_aspShoot` is not empty): what gives a rider who
    /// cannot fire his own weapon his auto-aim (T09-240).
    #[serde(default)]
    pub shooting: bool,
}

/// The bones a turret's gun tilts on, the first the model has: the up-down joint of the cannon
/// (`GunUD`), else the gun (`Gun`) the other turrets' guns hang on.
pub const GUN_BONES: [&str; 2] = ["GunUD", "Gun"];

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

/// The top speed a rolling ball's parameter file declares (`rbpp_fMaxLinearVelocity`), metres a
/// second, whether or not it has a seat; `None` for a file of anything else.
#[must_use]
pub fn rolling_top_speed(params: &EntityParams) -> Option<f32> {
    number(&params.root, "rbpp_fMaxLinearVelocity").filter(|top| *top > 0.0)
}

/// How fast it picks that speed up (`rbpp_fLinearAccel`), metres a second squared.
#[must_use]
pub(crate) fn rolling_acceleration(params: &EntityParams) -> f32 {
    number(&params.root, "rbpp_fLinearAccel").unwrap_or(15.0)
}

/// How a rolling ball takes a push (T09-297): the damage a burst of hits must add up to
/// (`rbpp_slAccumulatedImpulseNonBraking`) for the push to move it, and the seconds its motor then
/// rests (`rbpp_fNonBrakingPeriodAfterImpulse`).
#[must_use]
pub(crate) fn rolling_push_rule(params: &EntityParams) -> (i32, f32) {
    (
        number(&params.root, "rbpp_slAccumulatedImpulseNonBraking")
            .map_or(DEFAULT_PUSH_DAMAGE, |v| v as i32),
        number(&params.root, "rbpp_fNonBrakingPeriodAfterImpulse").unwrap_or(DEFAULT_PUSH_REST),
    )
}

/// The enemy ball's rule, for a file that does not say.
const DEFAULT_PUSH_DAMAGE: i32 = 70;
const DEFAULT_PUSH_REST: f32 = 0.25;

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
            turn_accel: number(root, "hpp_fAngAccelH").map(f32::to_radians),
            lean: lean_of(root),
            hover: hover_of(root),
            turns_to_walk: false,
            ball_jump: None,
            seat_follows_keys: false,
            footing: None,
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
        // The seat on the ball turns at its own speed (T09-837).
        turn: number(root, "rbpp_fSeatRotationVelocity").map_or(SEAT_TURN, f32::to_radians),
        turn_accel: None,
        lean: None,
        hover: None,
        turns_to_walk: false,
        ball_jump: Some(ball_jump_of(&params.root)),
        seat_follows_keys: true,
        footing: None,
    })
}

/// The jump of a rolling ball's parameter file.
fn ball_jump_of(root: &ParamObject) -> crate::hover::BallJump {
    let most = number(root, "rbpp_fMaxJumpVelocity").unwrap_or(0.0);
    crate::hover::BallJump {
        jump: (number(root, "rbpp_fMinJumpVelocity").unwrap_or(most), most),
        slope_cos: number(root, "rbpp_fMaxValidSlopeForJump")
            .unwrap_or(60.0)
            .to_radians()
            .cos(),
    }
}

/// The suspension, jets and jump of a hovercraft's parameter file; `None` when it names no spring.
fn hover_of(root: &ParamObject) -> Option<crate::hover::Hover> {
    let spring = number(root, "hpp_fSpringCoef").filter(|v| *v > 0.0)?;
    let jump_max = number(root, "hpp_fMaxJumpVelocity").unwrap_or(0.0);
    Some(crate::hover::Hover {
        spring,
        damping: number(root, "hpp_fDampingCoef").unwrap_or(0.0).max(0.0),
        min_jump_period: number(root, "hpp_fMinJumpingPeriod").unwrap_or(0.5),
        jump_slope_cos: number(root, "hpp_fMaxValidSlopeForJump")
            .unwrap_or(70.0)
            .to_radians()
            .cos(),
        jump: (
            number(root, "hpp_fMinJumpVelocity")
                .unwrap_or(jump_max)
                .min(jump_max),
            jump_max,
        ),
        side: (
            number(root, "hpp_fSideAcceleration")
                .unwrap_or_else(|| number(root, "hpp_fFrontAcceleration").unwrap_or(30.0)),
            number(root, "hpp_fSideDecceleration")
                .unwrap_or_else(|| number(root, "hpp_fFrontDecceleration").unwrap_or(15.0)),
        ),
        // Read from the model in `read_ride`.
        joint: None,
    })
}

/// The banking of a hovercraft's parameter file; `None` when it names no lean.
fn lean_of(root: &ParamObject) -> Option<Lean> {
    let max = number(root, "hpp_fMaxLeanBanking")?.to_radians();
    (max > 0.0).then(|| Lean {
        max,
        speed: number(root, "hpp_fMaxBVelocity").map_or(f32::INFINITY, f32::to_radians),
        accel: number(root, "hpp_fAngAccelB").map_or(f32::INFINITY, f32::to_radians),
    })
}

/// A walking ride (the dinosaurs): the player's keys ask it for its land record's speed, as its
/// operator, and it turns at its moving rotation speed; backwards and sideways only as its moving
/// abilities allow. One that may not side-step turns to the way the keys point and walks it.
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
        turn_accel: None,
        lean: None,
        hover: None,
        turns_to_walk: motion.abilities & crate::motion::MA_CAN_STRAFE_H == 0,
        ball_jump: None,
        seat_follows_keys: false,
        footing: Some(Footing {
            standing_turn: land.standing_rotation.max.to_radians(),
            look_cone: motion.look_cone.to_radians(),
            allowed_angle: motion.allowed_angle,
            abilities: motion.abilities,
        }),
    })
}

/// The seconds between two shots of a ride gun whose clip gives none (a stand-in).
const DEFAULT_SHOT_PERIOD: f32 = 0.25;

/// The attack the fire key `fire` (`sp_pfPlayerFire`: 1 primary, 2 secondary) starts.
fn gun(
    root: &ParamObject,
    rig: &AttachmentRig,
    model: Option<&str>,
    vfs: &dyn Vfs,
    fire: u32,
) -> Option<RideGun> {
    let attacks = object(root, "pp_paPuppetAttack")?;
    let process = attacks
        .find("pa_aspShoot")
        .and_then(ParamValue::as_list)?
        .iter()
        .filter_map(ParamValue::as_object)
        .find(|p| flags_of(p, "sp_pfPlayerFire") == fire)?;
    let series = enemy_attacks::shoot_series_of(process, vfs);
    if series.blasts.is_empty() {
        return None;
    }
    let barrels: Vec<Vec3> = series
        .blasts
        .iter()
        .map(|b| {
            rig.place_at_rest(&b.attachment)
                .map_or(Vec3::Y, |p| p.position)
        })
        .collect();
    let clips = model.and_then(|m| ModelClips::load(vfs, m).ok());
    let mut passes: Vec<GunPass> = series
        .animations
        .iter()
        .map(|a| {
            let clip = clips
                .as_ref()
                .filter(|_| !a.id.is_empty())
                .and_then(|c| c.clip_info(&a.id).map(|(c, _)| c.clone()));
            // A pass lasts its period, else the clip's own length.
            let period = if a.period > 0.0 {
                a.period
            } else {
                clip.as_ref()
                    .map_or(DEFAULT_SHOT_PERIOD, |c| c.seconds)
                    .max(1e-3)
            };
            // The speed that makes one pass of the clip last the period.
            let speed = match &clip {
                Some(clip) if a.scale_speed && a.period > 0.0 && clip.seconds > 0.0 => {
                    clip.seconds / a.period
                }
                _ => 1.0,
            };
            let events = clip.map_or_else(Vec::new, |clip| {
                clip.blasts
                    .iter()
                    .filter(|e| e.kind == BlastKind::Shoot)
                    .filter_map(|e| {
                        let blast = series.blasts.iter().position(|b| b.id == e.id)?;
                        Some(RideShot {
                            at: e.seconds / speed,
                            blast,
                            barrel: e
                                .place(&series.blasts[blast].attachment)
                                .map_or(barrels[blast], |p| p.position),
                        })
                    })
                    .collect()
            });
            GunPass {
                animation: a.id.clone(),
                period,
                speed,
                looping: a.looping,
                events,
            }
        })
        .collect();
    if passes.is_empty() {
        passes.push(GunPass {
            animation: String::new(),
            period: DEFAULT_SHOT_PERIOD,
            speed: 1.0,
            looping: false,
            events: Vec::new(),
        });
    }
    let wait_after = process
        .find("sp_fWaitAfterShooting")
        .and_then(ParamValue::as_f64)
        .map_or(0.0, |w| w as f32);
    Some(RideGun {
        wait_after,
        blasts: series.blasts,
        barrels,
        passes,
        reload: series.reload,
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
    let model_path = root
        .get("SPuppetParams", "2")
        .and_then(ParamValue::as_object)
        .and_then(|body| body.find("pbp_pmcModel"))
        .and_then(ParamValue::as_file);
    let rig = model_path
        .and_then(|p| VfsPath::new(p).ok())
        .and_then(|p| vfs.read(&p).ok())
        .and_then(|b| Model::from_bytes(&b).ok())
        .map_or_else(
            || AttachmentRig::with_origin_slots([]),
            |m| AttachmentRig::from_model(vfs, &m),
        );
    let place = |name: &str| rig.place_at_rest(name).map(|p| p.position);
    let gun_bone = GUN_BONES
        .iter()
        .copied()
        .find(|bone| rig.bone_point(bone).is_some());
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
    let operator = object(root, "pp_opOperatingParams")
        .map(|o| text(o, "op_idOperatorSeat"))
        .filter(|id| !crate::enemy_attacks::is_unset_id(id));
    let seats = seat_data
        .iter()
        .map(|seat| {
            let way = contained(object(seat, "psd_csoWaysToSeat")).next();
            let attachment = text(seat, "psd_idSeatAttachment");
            let on_gun = gun_bone.is_some_and(|gun| rig.hangs_on(&attachment, gun));
            Seat {
                name: text(seat, "psd_idSeatName"),
                // A seat operated from another one leaves its rider his weapons as the flag does
                // (`CanFireFromOwnWeapons`, `puppet-carry-rides.md` 3.4).
                flags: flags_of(seat, "psd_sfSeatFlags")
                    | if crate::enemy_attacks::is_unset_id(&text(seat, "psd_idOperatedFromSeat")) {
                        0
                    } else {
                        SEAT_OWN_WEAPON
                    }
                    | if operator.as_deref() == Some(text(seat, "psd_idSeatName").as_str()) {
                        SEAT_OPERATOR
                    } else {
                        0
                    },
                at: place(&attachment).unwrap_or(Vec3::Y),
                enter: way.and_then(|way| place(&text(way, "wts_idEnterPointAttachment"))),
                attachment,
                sitting: text(seat, "psd_idSittingAnim"),
                moving: text(seat, "psd_idRiderAnimRideMoving"),
                entering: sequence(way, "wts_csoEnteringAnimSequence"),
                exiting: sequence(way, "wts_csoExitingAnimSequence"),
                on_gun,
            }
        })
        .collect();
    let kind = if let Some(flight) = crate::ride_flight::Flight::read(root) {
        RideKind::Air(flight)
    } else if let Some(turn_rate) = crate::turret::turn_rate_of(root) {
        let (accel, decel) = crate::turret::gun_acceleration_of(root);
        RideKind::Turret {
            turn_rate,
            accel,
            decel,
        }
    } else {
        mobility(&params).map_or(RideKind::Other, RideKind::Ground)
    };
    // T09-435: a hovercraft's spring is the model's hover joint (its rays' lengths and offsets).
    let kind = match kind {
        RideKind::Ground(mut mobility) if mobility.hover.is_some() => {
            let read = |file: &str| vfs.read(&VfsPath::new(file).ok()?).ok();
            let joint = crate::model_clips::puppet_model_path(vfs, path)
                .and_then(|model| read(&model))
                .and_then(|bytes| crate::hover_joint::Joint::from_model(&bytes, &read));
            if let Some(hover) = mobility.hover.as_mut() {
                hover.joint = joint;
            }
            RideKind::Ground(mobility)
        }
        other => other,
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
        gun: gun(root, &rig, model_path, vfs, 1),
        secondary: gun(root, &rig, model_path, vfs, 2),
        icon: object(root, "pp_mppMiscPuppetParams")
            .and_then(|m| m.find("mpp_ptxRideIcon"))
            .and_then(ParamValue::as_file)
            .map(str::to_string),
        ammo_icon: object(root, "pp_mppMiscPuppetParams")
            .and_then(|m| m.find("mpp_ptxRideAmmoIcon"))
            .and_then(ParamValue::as_file)
            .map(str::to_string),
        gun_pivot: matches!(kind, RideKind::Turret { .. })
            .then(|| GUN_BONES.iter().find_map(|b| rig.bone_point(b)))
            .flatten(),
        shooting: object(root, "pp_paPuppetAttack")
            .and_then(|a| a.find("pa_aspShoot"))
            .and_then(ParamValue::as_list)
            .is_some_and(|l| !l.is_empty()),
        gun_limits: matches!(kind, RideKind::Turret { .. })
            .then(|| crate::turret::read_pitch_limits(vfs, path))
            .flatten(),
    })
}

/// `mpp_ptxBossIcon` of the parameter file at `path`: the texture path of the picture the boss's HUD element shows
/// (`CBossSimpleHudElement`); `None` for a character that has none (seven files have one).
#[must_use]
pub fn boss_icon(vfs: &dyn Vfs, path: &str) -> Option<String> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    object(&params.root, "pp_mppMiscPuppetParams")?
        .find("mpp_ptxBossIcon")
        .and_then(ParamValue::as_file)
        .map(str::to_string)
}

/// `mpp_strBossName` of the parameter file at `path`: the name the boss's HUD element shows (`CMiscPupeptParams`), as
/// the tagged text `ETRS<key>=<English text>` that the string table translates; `None` when the file has none.
#[must_use]
pub fn boss_name(vfs: &dyn Vfs, path: &str) -> Option<String> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    let params = EntityParams::from_bytes(&bytes).ok()?;
    let name = object(&params.root, "pp_mppMiscPuppetParams")?
        .find("mpp_strBossName")?
        .as_object()?;
    let text = |member: &str| match name.get("CTransString", member)? {
        ParamValue::Text(text) => Some(text.clone()),
        _ => None,
    };
    let (key, english) = (text("1")?, text("2")?);
    (!english.is_empty()).then(|| format!("ETRS{key}={english}"))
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

/// The side (`cb_baAligment`: 0 good, 1 evil, 2 neutral, 3 semi-neutral) the behaviour file at
/// `path` declares (T09-170); `None` when it cannot be read.
#[must_use]
pub fn behavior_side(vfs: &dyn Vfs, path: &str) -> Option<u32> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    ss2_format_cb::CharacterBehavior::from_bytes(&bytes)
        .ok()
        .map(|cb| cb.alignment)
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
