//! The player in a ride (roadmap T09-162, T09-220): getting in and out with the use key, driving a
//! hovercraft, a rolling ball or a dinosaur, turning a turret, shooting the ride's own guns with
//! the fire key (with the ride's shooting clip and the bullets' impacts), and the camera behind
//! it. Who sits where is [`crate::entities::GameplayWorld`]'s; what a ride
//! is, [`crate::rides`]'s.
//!
//! While riding the walker stands where the ride is (so the level's areas see the player come),
//! the view's eye is at the seat (what enemies look and shoot at), and what is drawn is the ride
//! camera behind both. The player's own weapons are not stepped
//! ([`PlaySession::riding`]).
//!
//! T09-169, read in the original's decompiled game code (the legged puppet's ride-and-rider
//! sequence and its rider placement lerp): the use key puts the player at the seat's enter point
//! and plays the seat's entering sequence, each step the rider's clip of his model, while he is
//! moved from the enter point onto the seat in a straight line over the clips' length; the ride
//! can neither be driven nor fired meanwhile, and the use key does nothing. Getting off plays the
//! exiting sequence the same way back, and he stands at the enter point at its end. Seated, he
//! loops the seat's sitting clip, or its moving clip while the ride moves
//! ([`PlaySession::rider_pose`]). A turret's gun speeds up and slows down
//! ([`crate::turret::spin_step`]).
//!
//! T09-225: a hovercraft banks into its turns and side steps ([`crate::rides::Lean`]), a turret's gun
//! tilts to the way the player looks, at the gun's own acceleration, and its muzzles tilt with it.
//!
//! T09-245: a ride tilted past 80 degrees refuses the player and rights itself
//! ([`crate::entities::GameplayWorld::fix_ride`]; the prompt over it says "to fix"), and the
//! eye of a gunner tilts with his gun ([`crate::entities::GameplayWorld::seat_point`]).
//!
//! T09-238: a driven ride that is a kicker (the rolling ball) kicks what it runs into
//! ([`crate::entities::GameplayWorld::kick_from_ride`]); the kills are the player's.

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_render_api::Camera;
use ss2_sim::EntityId;

use super::{PLAYER_TARGET, PlayInput, PlaySession};
#[path = "play_ride_net.rs"]
mod net;
pub(super) use net::ride_error;
pub use net::{RideNet, RidePhase};

/// How long nothing hurts a player who has just left a ride, seconds (T09-774).
const AFTER_RIDE_PROTECTION: f32 = 1.0;
use crate::aim;
use crate::damage::{Damage, Dealer};
use crate::enemy_bullets::{self, DrawnPairs, RayContext, RayEnd};
use crate::entities::{BarrierMover, ball_in_the_air, ball_moving_ratio, moving_ratio};
use crate::hitscan::ScatterRng;
use crate::player_hull::{PLAYER_SHOOT_TARGET, PLAYER_VIEW_TARGET};
use crate::projectile::{DamageHit, DamageType, ProjectileSpawn, TargetId};
use crate::ride_flight::{self, Flight, FlightState};
use crate::rides::{
    GunClock, Mobility, RideAnim, RideKind, RiderPose, SEAT_NO_EXIT, SEAT_OWN_WEAPON,
    SEAT_PLAYER_DAMAGED, SEAT_RIDER_DIES,
};
use crate::third_person;

/// How high above its seat a sitting player looks from.
const SITTING_EYE: f32 = 0.7;
/// How far a shot from a ride is aimed when the view meets nothing.
const AIM_DISTANCE: f32 = 300.0;
/// How far above its start a hovercraft's ray is cast, so ground that comes up past the start
/// still counts as squeezing the spring fully, metres (T09-436).
const RAY_LEAD: f32 = 0.5;
/// The damage that kills the rider of a seat that dies with its ride, more than any health.
const RIDER_DEATH: f32 = crate::entities::INSTAKILL_DAMAGE;

/// The angle from the way the player looks to the way the body of a walker without the strafe
/// ability faces for the movement keys `movement`, radians, positive to the left: where the keys
/// point; past a third of a turn from the view, one that can walk backwards (`backs`) keeps its
/// back to where it goes.
fn walk_offset(movement: Vec3, backs: bool) -> f32 {
    use std::f32::consts::{PI, TAU};
    if movement.x == 0.0 && movement.z == 0.0 {
        return 0.0;
    }
    let way = (-movement.x).atan2(movement.z);
    if backs && way.abs() > TAU / 3.0 {
        way - PI.copysign(way)
    } else {
        way
    }
}

/// The rotation of a gun tilted up by `pitch` radians about the model's right axis.
fn tilt_rotation(pitch: f32) -> ss2_core::math::Quat {
    ss2_core::math::Quat::from_rotation_x(pitch)
}

/// What the session keeps of the ride the player sits in.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct RideDrive {
    ride: EntityId,
    body: Walker,
    yaw: f32,
    /// How fast a turret's gun turns, radians per second.
    spin: f32,
    /// How far a hovercraft is banked, radians, and how fast it banks (T09-225).
    bank: f32,
    bank_speed: f32,
    /// The tilt of a turret's gun (T09-225).
    tilt: crate::turret::GunMotion,
    /// A ridden walker's body turn: its quadrant and the heading it is turning to (T09-495).
    #[serde(default)]
    turning: crate::facing::Turning,
    /// Whether a ridden walker may walk this tick: its body may be turned too far from the way
    /// the keys point (T09-495).
    #[serde(default = "thrusting")]
    thrust: bool,
    /// A hovercraft's spring, jump timer and tilt (T09-243).
    #[serde(default)]
    hover: crate::hover::Suspension,
    /// The heading a rolling ball's seat was last sent to (T09-838).
    #[serde(default)]
    aim: Option<f32>,
    /// The primary and the secondary fire buttons on the ride's guns (T09-168: the second).
    guns: [GunClock; 2],
    /// Each gun's looping shooting clip while it plays (T09-233).
    gun_loops: [Option<String>; 2],
    /// Each fire key's press that already clicked on an empty gun (T09-246).
    clicked: [bool; 2],
    /// An aircraft's flight (T09-168).
    flight: FlightState,
    /// The entering or exiting sequence being played.
    sequence: Option<Sequence>,
    /// Seconds since he sat down.
    seated_for: f32,
    /// Seconds a rolling ball has been in the air (T06-090).
    #[serde(default)]
    aloft: f32,
    /// T08-167: where the last step put the ride itself, and how it is turned: a guest's own ride is put back there after
    /// a snapshot has put it where the host had it.
    #[serde(skip)]
    placed: Option<(Vec3, ss2_core::math::Quat)>,
}

/// The saved state of a ride from before `thrust` existed: free to walk.
fn thrusting() -> bool {
    true
}

/// The heading the movement keys `movement` point at when the view looks along `look`, `None` with
/// no key held: the keys turned by the view as the original turns its operator's.
fn key_heading(look: f32, movement: Vec3) -> Option<f32> {
    (movement.x != 0.0 || movement.z != 0.0)
        .then(|| crate::facing::wrap(look + (-movement.x).atan2(movement.z)))
}

/// The walker a driven ground ride of `radius` moves as, from the player's `walk`. Only a
/// `legged` mount jumps by itself (T09-290): the auto-jump is the legged puppets' rule, and the
/// rolling ball of `1_4` threw itself off small faces with its 20 m/s jump.
fn ground_config(walk: &WalkConfig, mobility: Mobility, radius: f32, legged: bool) -> WalkConfig {
    WalkConfig {
        radius,
        height: (2.0 * radius).max(2.2),
        speed: mobility.forward,
        accel: mobility.accel,
        friction: mobility.decel,
        air_accel: mobility.accel,
        // A ride has no air-control window (T07-086): it steers in the air as before.
        air_control_period: 0.0,
        jump_speed: mobility.jump,
        // A big mount's round bottom rides over more.
        step_height: radius.max(walk.step_height),
        step_down: radius.max(walk.step_down),
        auto_jump: legged && walk.auto_jump,
        ..*walk
    }
}

/// A seat's entering or exiting sequence being played (module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct Sequence {
    exiting: bool,
    /// Each step and its length, seconds.
    steps: Vec<(RideAnim, f32)>,
    elapsed: f32,
}

impl Sequence {
    fn seconds(&self) -> f32 {
        self.steps.iter().map(|(_, s)| s).sum()
    }

    /// How far onto the seat the rider is: from the enter point to the seat as the sequence
    /// plays (entering), or back (exiting).
    fn on(&self) -> f32 {
        self.on_after(0.0)
    }

    /// [`Self::on`] `ahead` seconds from now.
    fn on_after(&self, ahead: f32) -> f32 {
        let total = self.seconds();
        let t = if total > 0.0 {
            ((self.elapsed + ahead) / total).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if self.exiting { 1.0 - t } else { t }
    }

    /// The rider's clip now and the time into it.
    fn clip(&self) -> Option<(&str, f32)> {
        let mut start = 0.0;
        let last = self.steps.len().checked_sub(1)?;
        for (i, (step, seconds)) in self.steps.iter().enumerate() {
            if self.elapsed < start + seconds || i == last {
                let local = (self.elapsed - start).clamp(0.0, *seconds);
                let at = if step.reversed {
                    seconds - local
                } else {
                    local
                };
                return (!step.rider.is_empty()).then_some((step.rider.as_str(), at));
            }
            start += seconds;
        }
        None
    }
}

impl PlaySession {
    /// The ride the player sits in.
    #[must_use]
    pub fn riding(&self) -> Option<EntityId> {
        self.gameplay.ride_of(self.me()).map(|(ride, _)| ride)
    }

    /// The ride the player sits in, once he has climbed on and until he starts to climb off (T09-897): only then do the
    /// vehicle's health and shots stand in place of his own.
    #[must_use]
    pub fn seated_ride(&self) -> Option<EntityId> {
        self.riding()
            .filter(|_| self.drive.as_ref().is_some_and(|d| d.sequence.is_none()))
    }

    /// Whether the player is getting on or off his ride: the climb turns him then, not his mouse (T09-897).
    pub(super) fn climbing(&self) -> bool {
        self.drive.as_ref().is_some_and(|d| d.sequence.is_some())
    }

    /// Whether the ride the player sits in has a second gun, for the secondary fire key.
    #[must_use]
    pub fn ride_has_second_gun(&self) -> bool {
        self.riding()
            .and_then(|ride| self.gameplay.ride_profile(ride))
            .is_some_and(|profile| profile.secondary.is_some())
    }

    /// Whether the player in `slot` sits in a ride (T08-091).
    #[must_use]
    pub fn seat_rides(&self, slot: crate::coop::PlayerSlot) -> bool {
        let rider = crate::entities::player_entity_id(u32::from(slot.0));
        self.gameplay.ride_of(rider).is_some()
    }

    /// Whether the player's seat makes him put his own weapons down: he sits in a ride on a seat without
    /// `SF_RIDER_CAN_SHOOT_OWN_WEAPON` (T09-821).
    #[must_use]
    pub fn weapons_put_down(&self) -> bool {
        self.puts_down(self.me())
    }

    /// [`Self::weapons_put_down`] of the player in `slot`: whether nothing shows in his hands.
    #[must_use]
    pub fn seat_weapons_put_down(&self, slot: crate::coop::PlayerSlot) -> bool {
        self.puts_down(crate::entities::player_entity_id(u32::from(slot.0)))
    }

    fn puts_down(&self, rider: EntityId) -> bool {
        self.gameplay.ride_of(rider).is_some_and(|(ride, seat)| {
            self.gameplay.ride_profile(ride).is_some_and(|p| {
                p.seats
                    .get(seat)
                    .is_some_and(|s| s.flags & SEAT_OWN_WEAPON == 0)
            })
        })
    }

    /// The use key as far as rides go: get out of the ride, or into the one whose free seat the
    /// view points nearest to ([`crate::entities::GameplayWorld::ride_to_board`]). Returns the
    /// ride, `None` when the key was not about a ride.
    pub(super) fn use_ride(&mut self) -> Option<EntityId> {
        let player = self.me();
        if let Some((ride, seat)) = self.gameplay.ride_of(player) {
            // Getting on or off already.
            if self.drive.as_ref().is_some_and(|d| d.sequence.is_some()) {
                return Some(ride);
            }
            let stuck = self
                .gameplay
                .ride_profile(ride)
                .and_then(|p| p.seats.get(seat).map(|s| s.flags & SEAT_NO_EXIT != 0))
                .unwrap_or(false);
            if !stuck {
                self.start_sequence(true);
            }
            return Some(ride);
        }
        let camera = self.camera();
        let (ride, seat) = self
            .gameplay
            .ride_to_board(camera.position, camera.forward())?;
        // T09-245: a tilted ride refuses him and rights itself (`PossesRide`, `AutoFixRide`).
        if !self.gameplay.ride_is_fixed(ride) {
            self.gameplay.fix_ride(ride, camera.position);
            return Some(ride);
        }
        self.turn_ball_to_boarder(ride);
        if !self.enter_climbing(ride, seat) {
            return None;
        }
        self.start_sequence(false);
        Some(ride)
    }

    /// T09-897: the seat of a rolling ball turns to lie ahead of the player who is about to climb on, so that he climbs
    /// from the side he stands on.
    fn turn_ball_to_boarder(&mut self, ride: EntityId) {
        let ball = self.gameplay.ride_profile(ride).is_some_and(
            |p| matches!(p.kind, RideKind::Ground(mobility) if mobility.seat_follows_keys),
        );
        let Some(at) = self
            .gameplay
            .puppet(ride)
            .filter(|_| ball)
            .map(|p| p.position)
        else {
            return;
        };
        if let Some(yaw) = crate::turret::yaw_towards(self.feet(), at) {
            self.gameplay.place_upright(ride, at, Some(yaw));
        }
    }

    /// Start the entering (or exiting) sequence of the player's seat; one that takes no time
    /// (the seat has none, or the player's model none of its clips) ends at once.
    fn start_sequence(&mut self, exiting: bool) {
        if self.gameplay.ride_of(self.me()).is_none() {
            return;
        }
        let Some(steps) = self.sequence_steps(exiting) else {
            if exiting {
                self.dismount();
            }
            return;
        };
        if let Some(drive) = self.drive.as_mut() {
            drive.sequence = Some(Sequence {
                exiting,
                steps,
                elapsed: 0.0,
            });
            drive.spin = 0.0;
        }
    }

    /// The steps of getting on (or off) the player's seat and their lengths; `None` when they take no time.
    fn sequence_steps(&self, exiting: bool) -> Option<Vec<(RideAnim, f32)>> {
        let (ride, seat) = self.gameplay.ride_of(self.me())?;
        let profile = self.gameplay.ride_profile(ride)?;
        let seat = profile.seats.get(seat)?;
        let clips = self.rider_clips.clone();
        let length = |name: &str| {
            clips
                .as_ref()
                .and_then(|c| c.clip(name).map(|(_, seconds, _)| seconds))
                .filter(|s| s.is_finite() && *s > 0.0)
                .unwrap_or(0.0)
        };
        let steps: Vec<(RideAnim, f32)> = if exiting {
            &seat.exiting
        } else {
            &seat.entering
        }
        .iter()
        .map(|step| (step.clone(), length(&step.rider)))
        .collect();
        (steps.iter().map(|(_, s)| s).sum::<f32>() > 0.0).then_some(steps)
    }

    /// The ride the use key would get the player into now (T09-169: the HUD's prompt): the one
    /// with the free seat his view points nearest to, when the view rests on nothing else the
    /// use key works on (T09-233); `None` while he rides or is dead.
    #[must_use]
    pub fn ride_to_enter(&self) -> Option<EntityId> {
        if self.riding().is_some() || !self.vitals.is_alive() || self.used_in_view().is_some() {
            return None;
        }
        self.ride_in_view()
    }

    /// The ride with the free seat the view points nearest to, whatever else it rests on.
    pub(super) fn ride_in_view(&self) -> Option<EntityId> {
        let camera = self.camera();
        self.gameplay
            .ride_to_board(camera.position, camera.forward())
            .map(|(ride, _)| ride)
    }

    /// Sit the player in seat `seat` of `ride` at once (the use key picks both; a tool or a test
    /// names them).
    pub fn enter_ride(&mut self, ride: EntityId, seat: usize) -> bool {
        let entered = self.enter_climbing(ride, seat);
        if entered {
            self.gameplay.sit_down(self.me());
        }
        entered
    }

    /// [`Self::enter_ride`] with the climb still to play (T09-838).
    fn enter_climbing(&mut self, ride: EntityId, seat: usize) -> bool {
        // The world must know the player as a rider before it has ticked.
        self.gameplay.sync_player(
            self.active_slot(),
            self.feet(),
            self.vitals.is_alive(),
            self.health(),
        );
        self.gameplay.board_climbing(self.me(), ride, seat) && self.take_the_wheel(ride)
    }

    /// T08-121: the craft a script has just put a player into is not left standing in another craft the level put at
    /// the same spot (the Pyramid's fighter of a player who comes in late). Only that: the use key never moves a craft,
    /// and a craft that does not overlap another stays. It goes along its own width, to the left first, in 5 m steps
    /// (up to 20 m), to the first place that no other craft stands near, with no wall or other body on the way or in
    /// the craft's place, and with ground under it as under the old place. When there is none it stays where it is.
    fn make_room_for_a_fresh_craft(&mut self, ride: EntityId) {
        const ROOM: f32 = 4.5;
        const STEP: f32 = 5.0;
        if !self.gameplay.take_fresh_mount(ride) {
            return;
        }
        let Some(crowd) = self.gameplay.crowded_by_other_craft(ride) else {
            return;
        };
        for n in 1..=8_i32 {
            let side = if n % 2 == 1 { -1.0 } else { 1.0 };
            let to = crowd.here + crowd.right * (side * STEP * ((n + 1) / 2) as f32);
            let clear_of_craft = crowd.others.iter().all(|o| {
                Vec3::new(o.x - to.x, 0.0, o.z - to.z).length() >= ROOM
                    || (o.y - to.y).abs() >= 20.0
            });
            if clear_of_craft && self.craft_fits_at(crowd.here, to, crowd.ground) {
                self.gameplay.place_upright(ride, to, None);
                return;
            }
        }
    }

    /// Whether a craft that stands at `from` can stand at `to`: a ball the size of its body goes there without
    /// meeting anything (so no wall between, none in its place), and the ground is under it at about the height it is
    /// under the old place.
    fn craft_fits_at(&self, from: Vec3, to: Vec3, needs_ground: bool) -> bool {
        const BODY: f32 = 0.8;
        const LIFT: f32 = 1.2;
        let lifted = Vec3::Y * LIFT;
        let ball = ss2_physics::query::Shape::Sphere { radius: BODY };
        let filter = QueryFilter::default();
        let mut inside = Vec::new();
        if self
            .physics
            .overlap(&ball, to + lifted, &filter, &mut inside)
            .is_err()
            || !inside.is_empty()
            || self
                .physics
                .shapecast(&ball, from + lifted, to - from, &filter)
                .map_or(true, |hit| hit.is_some())
        {
            return false;
        }
        let floor = |at: Vec3| {
            Ray::new(at + lifted, Vec3::NEG_Y)
                .and_then(|ray| self.physics.raycast(&ray, LIFT + 3.0, &filter))
                .map(|hit| hit.point.y)
        };
        !needs_ground
            || floor(to).is_some_and(|y| floor(from).is_none_or(|old| (y - old).abs() < 1.0))
    }

    /// Start driving `ride`, which the world already seats the player in (the use key just did, or
    /// a script's `EnterRide`).
    pub(super) fn take_the_wheel(&mut self, ride: EntityId) -> bool {
        // A client's replica takes the host's word for where the craft is.
        if self.replica.is_none() {
            // T09-932: one whom a script seats may still carry something; who boards with the use key has let go.
            self.gameplay.empty_hands(self.active_slot());
            self.make_room_for_a_fresh_craft(ride);
        }
        let Some(puppet) = self.gameplay.puppet(ride) else {
            return false;
        };
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let yaw = crate::turret::yaw_of(rotation);
        // The walker's feet are under the body, and not under the floor. A craft left pitched
        // was moved round its mass centre (T09-796): take that back.
        let middle = puppet.position
            - self
                .ride_joint(ride)
                .map_or(Vec3::ZERO, |joint| joint.shift(yaw, rotation));
        let lift = self.gameplay.ride_lift(ride);
        let level = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        let floor = Ray::new(middle + Vec3::Y * lift.max(0.5), Vec3::NEG_Y)
            .and_then(|ray| self.physics.raycast(&ray, 2.0 * lift.max(0.5), &level))
            .map(|hit| hit.point.y);
        let feet = floor.map_or(middle.y - lift, |y| y.max(middle.y - lift));
        let position = Vec3::new(middle.x, feet, middle.z);
        self.mode = super::Mode::Walk;
        self.drive = Some(RideDrive {
            ride,
            body: Walker::new(position),
            yaw,
            spin: 0.0,
            bank: 0.0,
            bank_speed: 0.0,
            tilt: crate::turret::GunMotion {
                // T09-245: as far as the model's joint lets it.
                limits: self.gameplay.ride_profile(ride).and_then(|p| p.gun_limits),
                ..crate::turret::GunMotion::default()
            },
            turning: crate::facing::Turning::default(),
            thrust: true,
            aim: None,
            hover: match self.gameplay.ride_profile(ride).map(|p| p.kind) {
                Some(RideKind::Ground(Mobility {
                    hover: Some(hover), ..
                })) => crate::hover::Suspension::fresh(
                    &hover,
                    self.gameplay.ride_lift(ride),
                    self.scene.gravity.y,
                ),
                _ => crate::hover::Suspension::default(),
            },
            guns: [GunClock::default(); 2],
            gun_loops: [None, None],
            clicked: [false; 2],
            flight: FlightState {
                yaw,
                ..FlightState::default()
            },
            sequence: None,
            seated_for: 0.0,
            aloft: 0.0,
            placed: None,
        });
        // Look the way the ride faces.
        let eye = self.seat_eye().unwrap_or(position);
        self.camera.set_position(eye);
        self.look_along(yaw);
        self.walker = Walker::new(position);
        self.gameplay.place_colliders(&mut self.physics);
        true
    }

    /// Turn the player's view to the heading `yaw`, level.
    pub(super) fn look_along(&mut self, yaw: f32) {
        let (sin, cos) = yaw.sin_cos();
        self.look_at(self.camera.position() + Vec3::new(-sin, 0.0, -cos));
    }

    /// The hover joint of `ride`'s model, for a hovercraft whose joint could be read.
    fn ride_joint(&self, ride: EntityId) -> Option<crate::hover_joint::Joint> {
        match self.gameplay.ride_profile(ride)?.kind {
            RideKind::Ground(Mobility { hover, .. }) => hover?.joint,
            _ => None,
        }
    }

    /// Where the origin of the driven ride's model stands upright: a craft with a hover joint is
    /// drawn off it while it pitches or banks, to turn about its mass centre (T09-796).
    fn upright_origin(&self, drive: &RideDrive) -> Option<Vec3> {
        let at = self.gameplay.puppet(drive.ride)?.position;
        Some(match self.ride_joint(drive.ride) {
            Some(_) => {
                drive.body.position
                    + Vec3::Y * (self.gameplay.ride_lift(drive.ride) + drive.hover.offset)
            }
            None => at,
        })
    }

    /// Get out of the ride: the player stands at the seat's enter point.
    pub(super) fn dismount(&mut self) {
        let drive = self.drive.take();
        // T09-774: nothing hurts a player for a moment after he leaves a ride.
        if drive.is_some() {
            self.spawn_protection = self.spawn_protection.max(AFTER_RIDE_PROTECTION);
        }
        let upright = drive.as_ref().and_then(|drive| self.upright_origin(drive));
        // T09-225: a banked hovercraft rights itself.
        if let Some(drive) = &drive
            && drive.bank != 0.0
            && let Some(at) = upright
        {
            self.gameplay.place_banked(drive.ride, at, drive.yaw, 0.0);
        }
        // T09-243: a hovercraft off its spring and level.
        if let Some(drive) = &drive
            && !drive.hover.is_idle()
            && let Some(at) = upright
        {
            let body_at = at - Vec3::Y * drive.hover.offset;
            if drive.hover.floats_on_rays() && drive.body.grounded {
                // T09-436: a craft on its rays stays hovering where it was left, at the height
                // its spring holds it, tilted as its rays leave it.
                let rotation =
                    drive.hover.level() * ss2_core::math::Quat::from_rotation_y(drive.yaw);
                let shift = self
                    .ride_joint(drive.ride)
                    .map_or(Vec3::ZERO, |joint| joint.shift(drive.yaw, rotation));
                let at = body_at + Vec3::Y * drive.hover.range.rest + shift;
                self.gameplay.place_turned(drive.ride, at, rotation);
            } else {
                self.gameplay
                    .place_upright(drive.ride, body_at, Some(drive.yaw));
            }
        }
        // T09-168: an aircraft left in the air levels out where it is.
        if let Some(drive) = &drive
            && (drive.flight.pitch != 0.0 || drive.flight.bank != 0.0)
            && let Some(at) = self.gameplay.puppet(drive.ride).map(|p| p.position)
        {
            self.gameplay.place_turned(
                drive.ride,
                at,
                ss2_core::math::Quat::from_rotation_y(drive.flight.yaw),
            );
        }
        // A gun left looping stops with the shooting.
        if let Some(drive) = &drive {
            for clip in drive.gun_loops.iter().flatten() {
                self.gameplay
                    .end_ride_shooting(drive.ride, Some(clip.as_str()), "");
            }
        }
        // A script may have emptied the seat already; every shipped ride has one seat.
        let at = self.gameplay.leave_ride(self.me()).or_else(|| {
            let drive = drive.as_ref()?;
            self.gameplay
                .exit_point(drive.ride, 0)
                .or(Some(drive.body.position))
        });
        if let Some(at) = at {
            let ride = drive.as_ref().map(|drive| drive.ride);
            let at = ride.map_or(at, |ride| self.this_side_of_the_wall(ride, at));
            self.walker = Walker::new(at);
            self.camera.set_position(self.walker.eye(&self.walk));
        }
        self.gameplay.place_colliders(&mut self.physics);
    }

    /// T09-927: `at`, the place beside `ride` where its rider gets off; when a wall of the level stands between (a craft or a ball
    /// parked against it), the first place round the ride that has none between, room for him and a floor. A turret stands where
    /// the level's maker put it, and its place with it. With no such place it stays `at`.
    fn this_side_of_the_wall(&self, ride: EntityId, at: Vec3) -> Vec3 {
        const DOWN: f32 = 2.0;
        let turret = self
            .gameplay
            .ride_profile(ride)
            .is_none_or(|p| matches!(p.kind, RideKind::Turret { .. }));
        let Some(puppet) = self.gameplay.puppet(ride).filter(|_| !turret) else {
            return at;
        };
        let level = QueryFilter {
            dynamics: false,
            ..QueryFilter::default()
        };
        let radius = self.walk.radius;
        let body = ss2_physics::query::Shape::Sphere { radius };
        // Above a step or a low sill, which stop nobody.
        let lifted = Vec3::Y * (radius + self.walk.step_height);
        let from = Vec3::new(puppet.position.x, at.y, puppet.position.z);
        let way_is_clear = |to: Vec3| {
            let way = (self.physics).shapecast(&body, from + lifted, to - from, &level);
            !matches!(way, Ok(Some(hit)) if !hit.started_overlapping)
        };
        if way_is_clear(at) {
            return at;
        }
        let has_room = |to: Vec3| {
            let mut inside = Vec::new();
            let looked = (self.physics).overlap(&body, to + lifted, &level, &mut inside);
            let floor = Ray::new(to + lifted, Vec3::NEG_Y)
                .and_then(|ray| self.physics.raycast(&ray, lifted.y + DOWN, &level));
            looked.is_ok() && inside.is_empty() && floor.is_some()
        };
        // The other side first, then the ends, then the corners.
        [4.0, 2.0, 6.0, 1.0, 7.0, 3.0, 5.0]
            .map(|eighth: f32| {
                let turn =
                    ss2_core::math::Quat::from_rotation_y(eighth * std::f32::consts::FRAC_PI_4);
                from + turn * (at - from)
            })
            .into_iter()
            .find(|to| way_is_clear(*to) && has_room(*to))
            .unwrap_or(at)
    }

    /// Where the player's eyes are in its seat.
    fn seat_eye(&self) -> Option<Vec3> {
        let (ride, seat) = self.gameplay.ride_of(self.me())?;
        Some(self.gameplay.seat_point(ride, seat)? + Vec3::Y * SITTING_EYE)
    }

    /// One tick in the ride instead of walking.
    pub(super) fn step_ride(&mut self, input: &PlayInput, dt: f32) {
        let seated = self.gameplay.ride_of(self.me());
        // T09-838: a script's `ExitAllRidersFromRide`. The original drops it for one who is
        // getting on or off.
        if self.gameplay.take_told_off(self.me())
            && self.drive.as_ref().is_some_and(|d| d.sequence.is_none())
        {
            self.start_sequence(true);
        }
        let Some(mut drive) = self.drive.take() else {
            return;
        };
        // T09-837: a ride that died under him by anything but a hit on him (his own blast,
        // a shot at the craft itself, a script) takes its rider along like any other death.
        if self.gameplay.take_wrecked_rider(self.me()) {
            let point = self.feet();
            self.drive = Some(drive);
            self.dismount();
            self.die_with_the_ride(point);
            return;
        }
        let profile = match seated {
            Some((ride, _)) if ride == drive.ride => self.gameplay.ride_profile(ride),
            _ => None,
        };
        // Thrown out: the ride was destroyed or a script emptied it.
        let Some(profile) = profile else {
            self.drive = Some(drive);
            self.dismount();
            return;
        };
        // T09-838: sat down, once there is no climb left to play.
        if drive.sequence.as_ref().is_none_or(|s| s.exiting) {
            self.gameplay.sit_down(self.me());
        }
        // Getting on or off.
        if let Some(sequence) = drive.sequence.as_mut() {
            sequence.elapsed += dt.max(0.0);
            if sequence.elapsed >= sequence.seconds() {
                let exiting = sequence.exiting;
                drive.sequence = None;
                if exiting {
                    // T09-897: he stands at the enter point, facing as it does.
                    let facing =
                        seated.and_then(|(ride, seat)| self.gameplay.exit_heading(ride, seat));
                    self.drive = Some(drive);
                    self.dismount();
                    if let Some(yaw) = facing {
                        self.look_along(yaw);
                    }
                    return;
                }
            }
        }
        let busy = drive.sequence.is_some();
        if !busy {
            drive.seated_for += dt.max(0.0);
        }
        self.steer(&mut drive, &profile, input, busy, dt);
        // The primary and the secondary fire keys, each on its own gun (T09-168).
        for (slot, held) in [input.fire, input.alt_fire].into_iter().enumerate() {
            let gun = if slot == 0 {
                profile.gun.as_ref()
            } else {
                profile.secondary.as_ref()
            };
            let Some(gun) = gun else {
                continue;
            };
            let ride = drive.ride;
            // T09-168: a gun out of shots does not start one (`macSetPrimaryAmmo`).
            let loaded = self.gameplay.ride_ammo(ride, slot) != Some(0);
            // T09-246: it clicks instead (`ggp_sndNoAmmoClick`), once a press (stand-in: the original ends
            // the shooting at the click; whether a held key tries again was not found).
            if held
                && !busy
                && !loaded
                && !std::mem::replace(&mut drive.clicked[slot], true)
                && let Some(at) = self.gameplay.puppet(ride).map(|p| p.position)
            {
                self.gameplay.click_empty(at);
            }
            if !held {
                drive.clicked[slot] = false;
            }
            // T09-855: a rider who lies dead in his seat presses the key only to come back.
            let fire = held && !busy && loaded && self.vitals.is_alive();
            let (started, due) = drive.guns[slot].step(gun, fire, dt);
            let ended = drive.guns[slot].ended(fire, gun.wait_after);
            if started.is_some() {
                self.gameplay.spend_ride_ammo(ride, slot);
            }
            // The ride's own shooting clip, with its flash and its sound: a looping one from the
            // first shot until the shooting ends, else once a shot (T09-233).
            if let Some(pass) = started.and_then(|shot| gun.pass(shot))
                && !pass.animation.is_empty()
                && drive.gun_loops[slot].as_deref() != Some(pass.animation.as_str())
            {
                if let Some(old) = drive.gun_loops[slot].take() {
                    self.gameplay.end_ride_shooting(ride, Some(&old), "");
                }
                self.gameplay.play_ride_clip(
                    ride,
                    &pass.animation,
                    pass.period,
                    pass.speed,
                    pass.looping,
                );
                if pass.looping {
                    drive.gun_loops[slot] = Some(pass.animation.clone());
                }
            }
            if ended {
                let looping = drive.gun_loops[slot].take();
                self.gameplay
                    .end_ride_shooting(ride, looping.as_deref(), &gun.reload);
            }
            if !due.is_empty() {
                self.drive = Some(drive);
                // T08-010b: a remote rider's shots meet the targets where he saw them (the host's own are of now).
                let seen = self.last_input(self.active).map_or(0, |i| i.view_tick);
                self.with_rewound_world(seen, |s| {
                    for shot in due {
                        s.fire_ride_blast(&gun.blasts[shot.blast], shot.barrel);
                    }
                });
                let Some(back) = self.drive.take() else {
                    return;
                };
                drive = back;
            }
        }
        let fallen = drive.body.position.y < self.floor_limit || !drive.body.position.is_finite();
        self.drive = Some(drive);
        if fallen && self.dying.is_none() {
            self.fall_out_of_the_level();
        }
    }

    /// A tick of the ride itself, by the keys and the look of who drives it (`busy`: he gets on or off, and no key reaches it):
    /// it turns, goes, leans and is put there, and his eyes with it. A co-op guest takes this step of his own ride too, before
    /// the host's word of it comes (T08-167): nothing in it but what it does to others ([`Self::ride_kicks`]) is the host's alone.
    fn steer(
        &mut self,
        drive: &mut RideDrive,
        profile: &crate::rides::RideProfile,
        input: &PlayInput,
        busy: bool,
        dt: f32,
    ) {
        self.camera.update(
            0.0,
            &crate::freefly::FreeFlyInput {
                // T09-897: the climb turns him, not his mouse.
                look: if busy { Vec2::ZERO } else { input.look },
                ..crate::freefly::FreeFlyInput::default()
            },
        );
        self.camera
            .clamp_pitch(profile.camera.min_pitch, profile.camera.max_pitch);
        let wanted = self.camera.yaw();
        let mut turning = 0.0;
        match profile.kind {
            _ if busy => drive.spin = 0.0,
            RideKind::Turret {
                turn_rate,
                accel,
                decel,
            } => {
                let (step, spin) = crate::turret::spin_step(
                    drive.yaw,
                    wanted,
                    drive.spin,
                    turn_rate,
                    (accel, decel),
                    dt,
                );
                drive.yaw = (drive.yaw + step).rem_euclid(std::f32::consts::TAU);
                drive.spin = spin;
                // T09-225: the gun tilts to the way he looks, at the same speed and force.
                drive
                    .tilt
                    .tilt_towards(self.camera.pitch(), turn_rate, (accel, decel), dt);
                self.gameplay
                    .set_ride_gun_pitch(drive.ride, drive.tilt.pitch);
            }
            RideKind::Ground(mobility) => {
                let turned = if let Some(feet) = mobility.footing {
                    // T09-495: a walker's body turns as a walking puppet's does
                    // ([`crate::facing`]): to the keys' way plus the look's quadrant while it
                    // walks, at its standing rate and only once the look leaves its cone while it
                    // stands, and it may walk only inside its allowed angle.
                    let want = key_heading(wanted, input.movement);
                    // The operator's command is a wanted velocity, not a goal point: no snap.
                    let out = drive.turning.step_with(
                        &crate::facing::TurnInput {
                            yaw: drive.yaw,
                            dt: dt.max(f32::EPSILON),
                            want,
                            look: crate::facing::Look::At(wanted),
                            moving_rate: mobility.turn,
                            standing_rate: feet.standing_turn,
                            allowed_angle: feet.allowed_angle,
                            abilities: feet.abilities,
                            cone: feet.look_cone,
                        },
                        false,
                    );
                    drive.yaw = out.yaw;
                    drive.thrust = out.thrust || want.is_none();
                    out.turned
                } else {
                    let heading = if mobility.seat_follows_keys {
                        // The look's pitch shortens the way ahead, not the way aside.
                        let flat = input.movement
                            * Vec3::new(1.0, 1.0, self.camera.pitch().cos().max(0.0));
                        drive.aim = key_heading(wanted, flat).or(drive.aim);
                        drive.aim.unwrap_or(drive.yaw)
                    } else if mobility.turns_to_walk {
                        wanted + walk_offset(input.movement, mobility.backward > 0.0)
                    } else {
                        wanted
                    };
                    // T09-838: a hovercraft's turn speeds up and slows down.
                    let turned = if let Some(accel) = mobility.turn_accel {
                        let (step, spin) = crate::turret::spin_step(
                            drive.yaw,
                            heading,
                            drive.spin,
                            mobility.turn,
                            (accel, accel),
                            dt,
                        );
                        drive.spin = spin;
                        step
                    } else {
                        crate::turret::turn_step(drive.yaw, heading, mobility.turn * dt)
                    };
                    drive.yaw += turned;
                    turned
                };
                // T09-225: the share of its full turn it makes, for the lean.
                let share = if mobility.turn * dt > 0.0 {
                    (turned / (mobility.turn * dt)).clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                turning = share;
            }
            // T09-168: the flight turns it ([`Self::fly`]).
            RideKind::Air(_) | RideKind::Other => {}
        }
        let before = drive.body.velocity;
        if let RideKind::Ground(mobility) = profile.kind {
            // Still while getting on or off: no keys reach it.
            let keys = if busy { &PlayInput::default() } else { input };
            // T09-495: a walker facing too far from its way stands and turns first.
            let held;
            let keys = if drive.thrust {
                keys
            } else {
                held = PlayInput {
                    movement: Vec3::new(0.0, keys.movement.y, 0.0),
                    ..*keys
                };
                &held
            };
            self.drive_ground(drive, mobility, keys, dt);
        }
        let lift = self.gameplay.ride_lift(drive.ride);
        if let RideKind::Air(flight) = profile.kind {
            self.fly(drive, &flight, if busy { None } else { Some(input) }, dt);
        } else if profile.kind != RideKind::Other {
            let at = drive.body.position + Vec3::Y * lift;
            match profile.kind {
                // T09-225: a hovercraft banks into its turn and its side step; T09-243: it
                // floats on its spring and tilts to the ground.
                RideKind::Ground(Mobility {
                    lean, side, hover, ..
                }) if lean.is_some() || hover.is_some() => {
                    let step = if busy {
                        0.0
                    } else {
                        // T09-895: the share of the keys that is to the craft's own side.
                        match hover {
                            Some(_) => crate::hover::asked(wanted - drive.yaw, input.movement).1,
                            None => input.movement.x.clamp(-1.0, 1.0),
                        }
                    };
                    let side = if side > 0.0 { step } else { 0.0 };
                    if let Some(lean) = lean {
                        let joint = hover.and_then(|h| h.joint);
                        // T09-796: a hovercraft does not turn in place, so one that is asked
                        // nowhere does not lean to its look.
                        let asked = input.movement.x != 0.0 || input.movement.z != 0.0;
                        let turn = if busy || (joint.is_some() && !asked) {
                            0.0
                        } else {
                            turning
                        };
                        let wanted = lean.wanted(turn, side);
                        // T09-796: in the air the joint holds nothing.
                        let loose = joint.is_some() && drive.hover.loose;
                        (drive.bank, drive.bank_speed) = lean.step(
                            (drive.bank, drive.bank_speed),
                            (!loose).then_some(wanted),
                            joint.map_or(lean.max, |j| j.max_tilt),
                            dt,
                        );
                    }
                    if let Some(hover) = hover {
                        // T09-436: a craft on its rays tilts as its body pitches.
                        match hover.joint {
                            Some(joint) => drive.hover.follow_pitch(&joint, drive.yaw),
                            None => drive.hover.tilt(!drive.body.grounded, dt),
                        }
                        let rotation = drive.hover.level()
                            * ss2_core::math::Quat::from_rotation_y(drive.yaw)
                            * ss2_core::math::Quat::from_rotation_z(drive.bank);
                        // T09-796: it pitches and banks about its mass centre.
                        let at = at
                            + Vec3::Y * drive.hover.offset
                            + hover
                                .joint
                                .map_or(Vec3::ZERO, |j| j.shift(drive.yaw, rotation));
                        self.gameplay.place_turned(drive.ride, at, rotation);
                    } else {
                        self.gameplay
                            .place_banked(drive.ride, at, drive.yaw, drive.bank);
                    }
                }
                _ => self.gameplay.place_upright(drive.ride, at, Some(drive.yaw)),
            }
            // A walking ride steps as fast as it goes.
            self.gameplay
                .set_ride_motion(drive.ride, drive.body.velocity);
            // T06-090: its engine goes by the keys, a rolling ball's noise by its rolling.
            if let RideKind::Ground(mobility) = profile.kind {
                let asked = if busy {
                    0.0
                } else {
                    input.movement.x.hypot(input.movement.z)
                };
                drive.aloft = if drive.body.grounded {
                    0.0
                } else {
                    drive.aloft + dt
                };
                let share = if mobility.ball_jump.is_none() {
                    asked
                } else if drive.aloft > 0.0 {
                    ball_in_the_air(drive.aloft)
                } else {
                    ball_moving_ratio(drive.body.velocity.length(), mobility.forward)
                };
                self.gameplay.set_ride_sound(drive.ride, share);
            }
            // T09-238: what it runs into takes its kick.
            if let RideKind::Ground(mobility) = profile.kind {
                self.ride_kicks(drive.ride, [before, drive.body.velocity], mobility.forward);
            }
        } else if let Some(puppet) = self.gameplay.puppet(drive.ride) {
            drive.body = Walker::new(puppet.position - Vec3::Y * lift);
        }
        self.walker = Walker::new(drive.body.position);
        if let Some(eye) = self.seat_eye() {
            self.camera.set_position(eye);
        }
        self.last_fall_damage = None;
        self.view.update(
            &crate::player_view::PlayerViewInput {
                wish: Vec2::ZERO,
                sprinting: false,
                vertical_velocity: 0.0,
                swimming: false,
            },
            dt,
        );
        drive.placed = self.gameplay.puppet(drive.ride).map(|p| {
            let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
            (p.position, rotation)
        });
    }

    /// The kicks of the ride the player drives at `velocities` (before and after its step), whose
    /// top speed is `nominal` (T09-238, [`crate::entities::GameplayWorld::kick_from_ride`]): the
    /// characters it kills count as the player's.
    fn ride_kicks(&mut self, ride: EntityId, velocities: [Vec3; 2], nominal: f32) {
        if self.replica.is_some() {
            return;
        }
        let kicks = self
            .gameplay
            .kick_from_ride(ride, velocities, nominal, PLAYER_TARGET);
        if kicks.kicked == 0 {
            return;
        }
        for victim in kicks.killed {
            let score = self.scored(self.gameplay.kill_score_of(victim));
            self.game_mode.add_score(score);
            self.kills += 1;
            self.credit_seat(self.active.0, score);
        }
        if self.gameplay.sync_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
    }

    /// One step of the aircraft the player flies (T09-168, [`crate::ride_flight`]): it turns to
    /// his look, its motors take it towards what his keys want (`None` while he gets on or off:
    /// it slows to a hover), it leans, and its hulls are swept through the level; what it flies
    /// into takes its kick. Above the height a script gave it (`macSetMaxAltitude`) the up key
    /// does nothing.
    fn fly(&mut self, drive: &mut RideDrive, flight: &Flight, input: Option<&PlayInput>, dt: f32) {
        let Some((at, parts)) = self.gameplay.puppet(drive.ride).map(|p| {
            let parts: Vec<_> = p
                .hit_volumes()
                .into_iter()
                .map(|(centre, shape)| (centre - p.position, shape))
                .collect();
            (p.position, parts)
        }) else {
            return;
        };
        let mut keys = input.map_or(Vec3::ZERO, |i| i.movement);
        if let Some(top) = self.gameplay.max_altitude(drive.ride)
            && at.y > top
        {
            keys.y = keys.y.min(0.0);
        }
        let look = if input.is_some() {
            self.camera.yaw()
        } else {
            drive.flight.yaw
        };
        let before = drive.flight.velocity;
        flight.step(&mut drive.flight, keys, look, self.scene.gravity, dt);
        // T06-090: its engine goes by the velocity his keys ask for.
        let asked = keys * Vec3::new(flight.right.top, flight.up.top, flight.front.top);
        self.gameplay
            .set_ride_sound(drive.ride, moving_ratio(asked.length(), flight.front.top));
        // The ride is no collider while he sits in it.
        let to = ride_flight::fly_through(
            &self.physics,
            at,
            &parts,
            &mut drive.flight.velocity,
            dt,
            &QueryFilter::default(),
        );
        self.gameplay
            .place_turned(drive.ride, to, drive.flight.rotation());
        drive.yaw = drive.flight.yaw;
        drive.body = Walker::new(to - Vec3::Y * self.gameplay.ride_lift(drive.ride));
        self.gameplay
            .set_ride_motion(drive.ride, drive.flight.velocity);
        self.ride_kicks(
            drive.ride,
            [before, drive.flight.velocity],
            flight.front.top,
        );
    }

    fn drive_ground(
        &mut self,
        drive: &mut RideDrive,
        mobility: Mobility,
        input: &PlayInput,
        dt: f32,
    ) {
        let puppet = self.gameplay.puppet(drive.ride);
        let radius = puppet.map_or(1.0, |p| p.hull.radius).clamp(0.5, 2.0);
        let legged = puppet.is_some_and(|p| p.legged);
        let config = ground_config(&self.walk_now(input), mobility, radius, legged);
        let top = mobility.forward.max(1e-3);
        let along = input.movement.z;
        // A walker that turns to its way goes where the key points at its full speed.
        let side = if mobility.turns_to_walk {
            top
        } else {
            mobility.side
        };
        let wish = Vec2::new(
            input.movement.x * side / top,
            if along < 0.0 {
                along * mobility.backward / top
            } else {
                along
            },
        );
        let fields = self.gameplay.barrier_set();
        let mut config = config;
        let mut wish = wish;
        let mut jump = input.jump && mobility.jump > 0.0;
        let before = (
            drive.body.position.y,
            drive.body.velocity.y,
            drive.body.grounded,
        );
        if let Some(hover) = mobility.hover {
            // T09-243: the jets and the jump are the craft's own, and work on the ground only.
            let world = fields.around(&self.physics, BarrierMover::Player);
            let level = QueryFilter {
                dynamics: false,
                ..QueryFilter::default()
            };
            let ground = Ray::new(drive.body.position + Vec3::Y * 0.5, Vec3::NEG_Y)
                .and_then(|ray| world.raycast(&ray, 3.0, &level))
                .map(|hit| hit.normal);
            drive.hover.ground = ground.unwrap_or(Vec3::ZERO);
            if drive.body.grounded {
                // T09-895: the front jets brake a ridden craft as hard as they speed it up.
                drive.body.velocity = crate::hover::jets(
                    &hover,
                    drive.body.velocity,
                    drive.yaw,
                    crate::hover::asked(self.camera.yaw() - drive.yaw, input.movement),
                    (mobility.forward, mobility.backward, mobility.side),
                    (mobility.accel, mobility.accel),
                    dt,
                );
            }
            let flat = Vec2::new(drive.body.velocity.x, drive.body.velocity.z).length();
            let kick = drive.hover.jump(
                &hover,
                jump,
                drive.body.grounded,
                ground.unwrap_or(Vec3::Y),
                flat / top,
                dt,
            );
            if let Some(kick) = kick {
                drive.body.velocity += kick;
                drive.body.grounded = false;
                // The craft the rays carry goes up with it.
                if hover.joint.is_some() {
                    drive.hover.speed += kick.y;
                }
            }
            // The walker only carries the body on: nothing of the jets or the jump is its own.
            config.accel = 0.0;
            config.friction = 0.0;
            config.air_accel = 0.0;
            wish = Vec2::ZERO;
            jump = false;
        }
        if let Some(ball) = mobility.ball_jump {
            // T09-849: the ball's jump grows with its speed; the walker's is not it.
            let world = fields.around(&self.physics, BarrierMover::Player);
            let level = QueryFilter {
                dynamics: false,
                ..QueryFilter::default()
            };
            let ground = Ray::new(drive.body.position + Vec3::Y * 0.5, Vec3::NEG_Y)
                .and_then(|ray| world.raycast(&ray, 3.0, &level))
                .map_or(Vec3::Y, |hit| hit.normal);
            let share = drive.body.velocity.length() / top.max(f32::EPSILON);
            if let Some(kick) =
                drive
                    .hover
                    .ball_jump(&ball, jump, drive.body.grounded, ground, share, dt)
            {
                drive.body.velocity += kick;
                drive.body.grounded = false;
            }
            jump = false;
        }
        let from = (before.0, drive.body.velocity.y, before.2);
        drive.body.step(
            &fields.around(&self.physics, BarrierMover::Player),
            &config,
            self.scene.gravity,
            &WalkInput {
                wish,
                yaw: self.camera.yaw(),
                jump,
                ..WalkInput::default()
            },
            dt,
        );
        if let Some(hover) = mobility.hover {
            let step = crate::hover::BodyStep {
                before: (from.0, from.1),
                after: (drive.body.position.y, drive.body.velocity.y),
                grounded: (from.2, drive.body.grounded),
            };
            if let Some(joint) = hover.joint {
                // T09-436: the rays carry the craft; each looks for ground below its own start.
                let world = fields.around(&self.physics, BarrierMover::Player);
                let level = QueryFilter {
                    dynamics: false,
                    ..QueryFilter::default()
                };
                let lift = self.gameplay.ride_lift(drive.ride);
                let origin = Vec3::new(
                    drive.body.position.x,
                    drive.hover.origin_height(drive.body.position.y, lift),
                    drive.body.position.z,
                );
                let starts = joint.starts(origin, drive.yaw);
                let ground = [0, 1].map(|i| {
                    Ray::new(starts[i] + Vec3::Y * RAY_LEAD, Vec3::NEG_Y)
                        .and_then(|ray| {
                            world.raycast(&ray, joint.rays[i].length + RAY_LEAD, &level)
                        })
                        .map(|hit| hit.point.y)
                });
                drive.hover.float_on_rays(
                    &hover,
                    &joint,
                    ground,
                    (drive.body.position.y, lift),
                    self.scene.gravity.y,
                    dt,
                );
            } else {
                drive.hover.settle(&hover, &step, self.scene.gravity.y, dt);
            }
        }
    }

    /// One blast of the ride's guns, aimed by whoever drives it (T09-120, `puppet-attacks.md`
    /// section 5.2): at the auto-aimed target when there is one, else at what the ride camera's
    /// middle looks at, through the blast's own aim ([`aim::solve`]: its miss graphs, the flight
    /// of its projectile, the decline of its barrel from where the ride faces). The shot is the
    /// first of its series (a held key asks for one without end).
    fn fire_ride_blast(&mut self, blast: &crate::enemy_attacks::ShootBlast, barrel: Vec3) {
        let Some(ride) = self.riding() else {
            return;
        };
        // T09-225: the muzzles of a turret tilt with its gun, about the gun's pivot.
        let barrel = match (
            self.drive.as_ref().map(|d| d.tilt.pitch),
            self.gameplay.ride_profile(ride).and_then(|p| p.gun_pivot),
        ) {
            (Some(pitch), Some(pivot)) => pivot + tilt_rotation(pitch) * (barrel - pivot),
            _ => barrel,
        };
        let Some(origin) = self.gameplay.ride_point(ride, barrel) else {
            return;
        };
        let view = self.ride_view();
        let forward = view.forward();
        let met = Ray::new(view.position, forward).and_then(|ray| {
            self.physics
                .raycast(&ray, AIM_DISTANCE, &QueryFilter::default())
        });
        // Something between the camera and the guns is not what is aimed at.
        let looked_at = met
            .map(|hit| hit.point)
            .filter(|p| (*p - view.position).dot(forward) > (origin - view.position).dot(forward))
            .unwrap_or(view.position + forward * AIM_DISTANCE);
        // T09-240: the ride's own shots go to the rider's auto-aimed target.
        let target = self.auto_aimed().map_or(looked_at, |a| a.shoot_point);
        // Where the ride faces, its gun's tilt and all: what the barrel clamp is about.
        let tilt = self.drive.as_ref().map_or(0.0, |d| d.tilt.pitch);
        let faces = self.gameplay.puppet(ride).map_or(forward, |p| {
            let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
            rotation * tilt_rotation(tilt) * Vec3::NEG_Z
        });
        let payload = match (blast.projectile, blast.bullets) {
            (Some(class), _) if class.falls_under_gravity => aim::Payload::Lob {
                g: self.scene.gravity.length(),
            },
            (Some(class), _) if class.flying_speed > 0.0 => aim::Payload::Flat {
                speed: class.flying_speed,
            },
            (None, Some(b)) if !b.kind.is_ray() => aim::Payload::Bullet { speed: b.velocity },
            _ => aim::Payload::Ray,
        };
        let input = aim::AimInput {
            origin,
            forward: faces,
            foe: Some(aim::Foe {
                target,
                velocity: Vec3::ZERO,
            }),
        };
        let aim::Solution::Fire { direction, speed } = aim::solve(&blast.aim, 0.0, payload, &input)
        else {
            return;
        };
        if let Some(class) = blast.projectile {
            // `bp_bAddShooterVelocity`: a flat shot also takes how fast the ride goes along it.
            let moving = self
                .drive
                .as_ref()
                .map_or(Vec3::ZERO, |d| d.flight.velocity + d.body.velocity);
            let speed = speed.map(|s| {
                if class.add_shooter_velocity && !class.falls_under_gravity {
                    aim::with_shooter_velocity(direction, s, moving)
                } else {
                    s
                }
            });
            self.projectiles.spawn(ProjectileSpawn {
                class,
                position: origin,
                direction,
                launch_velocity: speed,
                shooter_velocity: Vec3::ZERO,
                fire_power: 0.0,
                owner: PLAYER_TARGET,
                damage_multiplier: 1.0,
                homing_target: None,
                max_bounces: 0,
            });
        }
        let Some(bullets) = blast.bullets else {
            return;
        };
        let ring = blast.aim.ring_at(0.0);
        let mut drawn = DrawnPairs::draw(bullets.count, &mut self.ride_rng);
        if !bullets.kind.is_ray() {
            let frame = aim::frame_of(direction);
            for _ in 0..bullets.count {
                let (u1, u2) = drawn.next_pair();
                let local = crate::hitscan::pellet_local_direction(
                    &[],
                    (1.0, 1.0),
                    ring.distance,
                    ring.min,
                    ring.max,
                    u1,
                    u2,
                    0,
                );
                self.projectiles.spawn(ProjectileSpawn {
                    class: enemy_bullets::physical_bullet_class(&bullets),
                    position: origin,
                    direction: frame * local,
                    launch_velocity: Some(bullets.velocity),
                    shooter_velocity: Vec3::ZERO,
                    fire_power: 0.0,
                    owner: PLAYER_TARGET,
                    damage_multiplier: 1.0,
                    homing_target: None,
                    max_bounces: 0,
                });
            }
            return;
        }
        // The ride itself is not among the colliders while a player sits in it.
        let mut bodies = ss2_physics::query::QueryWorld::new();
        // T09-785: what the enemies fired can be shot out of the air.
        let mut missiles = self.projectiles.shootable(PLAYER_TARGET);
        self.lag_history.missiles_as_seen(&mut missiles);
        let sight = crate::shot_down::WithMissiles::new(&self.physics, &missiles);
        bodies.set_dynamic(
            self.shot_characters()
                .into_iter()
                .chain(crate::shot_down::colliders(&missiles))
                .collect(),
        );
        let context = RayContext {
            world: &sight,
            owner: PLAYER_TARGET,
            owner_collider: None,
            player: None,
            bodies: &bodies,
            skip: &[],
        };
        let mut targets = self.gameplay.damage_targets_mut();
        targets.extend(
            missiles
                .iter_mut()
                .map(|m| m as &mut dyn crate::projectile::DamageTarget),
        );
        let rays = enemy_bullets::fire_rays(
            &bullets,
            ring,
            origin,
            direction,
            None,
            &context,
            &mut drawn,
            &mut targets,
        );
        drop(targets);
        self.projectiles.wound(&missiles);
        let killed: Vec<TargetId> = rays
            .iter()
            .filter_map(|r| match r.end {
                RayEnd::Puppet {
                    target,
                    killed: true,
                } => Some(target),
                _ => None,
            })
            .collect();
        for victim in killed {
            let score = self.scored(self.gameplay.kill_score_of(victim));
            self.game_mode.add_score(score);
            self.kills += 1;
            self.credit_seat(self.active.0, score);
        }
        for ray in &rays {
            self.impact_marks.record(ray.point);
        }
        // Their trails, and the same sparks, dust and blood as the player's own bullets make.
        crate::combat_fx::bullet_effects(bullets.kind, &rays, &self.gameplay, &mut self.fx);
        if self.gameplay.sync_deaths() > 0 {
            self.gameplay.place_colliders(&mut self.physics);
        }
    }

    /// The hull enemy shots and blasts meet (T09-270): the player's own, except in a ride, where it is the
    /// ride's body. The walker of a ride sits on the ground under it (the pickups of the ground are his), so a
    /// craft that hovers high over it (the fighter of the Pyramid fight, a dozen metres up) was out of reach
    /// of the blasts of everything that hit it, and its rider never felt a fireball.
    pub(super) fn hit_hull(&self) -> crate::player_hull::PlayerHull {
        let ride = self
            .drive
            .as_ref()
            .and_then(|d| Some((self.gameplay.puppet(d.ride)?, self.upright_origin(d)?)));
        match ride {
            Some((ride, at)) => {
                let (low, high) = ride.hit_extent();
                crate::player_hull::PlayerHull {
                    feet: at + Vec3::Y * low,
                    height: (high - low).max(crate::player_hull::PLAYER_HULL_HEIGHT),
                }
            }
            None => self.player_hull(),
        }
    }

    /// The point a puppet's shot is aimed at and a guided one steers at (T09-885,
    /// `GetViewTarget(LRP_SHOOT)`): [`PLAYER_SHOOT_TARGET`] over the feet, crouched or not; that of
    /// the ride while he sits in one, within the hull a shot meets him by ([`Self::hit_hull`]).
    pub(super) fn shoot_target(&self) -> Vec3 {
        let hull = self.hit_hull();
        let Some(ride) = self.riding().and_then(|ride| self.gameplay.puppet(ride)) else {
            return hull.feet + Vec3::Y * PLAYER_SHOOT_TARGET;
        };
        let up = ride.shoot_target().y - ride.position.y - ride.hit_extent().0;
        hull.feet + Vec3::Y * up.clamp(0.0, hull.height)
    }

    /// How fast what a guided shot hunts moves (T09-887): the ride while he sits in one, for it is the ride the shot
    /// is after.
    pub(super) fn hunted_velocity(&self) -> Vec3 {
        self.riding().map_or_else(
            || self.player_velocity(),
            |ride| self.gameplay.ride_motion(ride),
        )
    }

    /// The point the puppets look at to see him (T09-885, `GetViewTarget(LRP_LOOK)`):
    /// [`PLAYER_VIEW_TARGET`] over the feet, crouched or not; his eyes in the seat of a ride.
    pub(super) fn view_target(&self) -> Vec3 {
        if self.riding().is_some() {
            return self.camera.position();
        }
        self.player_hull().feet + Vec3::Y * PLAYER_VIEW_TARGET
    }

    /// What reaches a player in a seat it cannot be hurt in reaches the ride. `true` when `damage`
    /// was dealt with here.
    pub(super) fn ride_takes(&mut self, damage: &Damage) -> bool {
        let Some((ride, seat)) = self.gameplay.ride_of(self.me()) else {
            return false;
        };
        let flags = self
            .gameplay
            .ride_profile(ride)
            .and_then(|p| p.seats.get(seat).map(|s| s.flags));
        let exposed = flags.is_none_or(|f| f & SEAT_PLAYER_DAMAGED != 0);
        if exposed {
            return false;
        }
        // The ride's own guns do not hurt it.
        let dealer = match damage.dealer {
            Dealer::Puppet(id) if id == PLAYER_TARGET => return true,
            Dealer::Puppet(id) => id,
            // Nobody dealt it: no side rule stops it (T09-227).
            Dealer::World => crate::projectile::NO_DEALER,
        };
        let destroyed = self.gameplay.damage_ride(
            ride,
            DamageHit {
                impulse: None,
                amount: damage.amount,
                damage_type: damage.damage_type,
                dealer,
                direction: damage.direction,
                point: damage.point,
            },
        );
        if destroyed {
            // Out first: the wreck leaves the world with its seat.
            self.dismount();
            let _ = self.gameplay.sync_deaths();
            self.gameplay.place_colliders(&mut self.physics);
            // T09-168: the rider of a seat that dies with its ride (`SF_RIDER_DIES_WITH_RIDE`, the
            // player's helicopter) dies with it.
            if flags.is_some_and(|f| f & SEAT_RIDER_DIES != 0) {
                self.die_with_the_ride(damage.point);
            }
        }
        true
    }

    /// The lethal hit of a seat with `SF_RIDER_DIES_WITH_RIDE`: it goes through the moment of
    /// grace of getting off.
    fn die_with_the_ride(&mut self, point: Vec3) {
        self.apply_damage_to_player(Damage {
            amount: RIDER_DEATH,
            damage_type: DamageType::Unset,
            dealer: Dealer::World,
            direction: Vec3::ZERO,
            point,
        });
    }

    /// How the player sits in his ride or gets on or off it now (module docs), for his body;
    /// `None` when he is not in one.
    #[must_use]
    pub fn rider_pose(&self) -> Option<RiderPose> {
        let drive = self.drive.as_ref()?;
        let (ride, seat) = self.gameplay.ride_of(self.me())?;
        if ride != drive.ride {
            return None;
        }
        let profile = self.gameplay.ride_profile(ride)?;
        let data = profile.seats.get(seat)?;
        let off = (
            self.gameplay
                .exit_point(ride, seat)
                .unwrap_or(drive.body.position),
            self.gameplay.exit_heading(ride, seat).unwrap_or(drive.yaw),
        );
        if let Some(sequence) = &drive.sequence {
            let clip = sequence.clip();
            return Some(RiderPose {
                ride,
                seat,
                clip: clip.map(|(c, _)| c.to_string()),
                at: clip.map_or(0.0, |(_, at)| at),
                looping: false,
                on: sequence.on(),
                off,
            });
        }
        let velocity = drive.body.velocity;
        let moving = matches!(profile.kind, RideKind::Ground(_) | RideKind::Air(_))
            && Vec2::new(velocity.x, velocity.z).length() > crate::facing::MIN_WANTED_SPEED;
        Some(RiderPose {
            ride,
            seat,
            clip: data.rider_clip(moving).map(str::to_string),
            at: drive.seated_for,
            looping: true,
            on: 1.0,
            off,
        })
    }

    /// The point the ride's camera looks from and where it would be with nothing in the way:
    /// the camera of its parameter file, pulled back from above the ride along the player's look
    /// ([`crate::rides::RideCamera::place`]); `None` when the player does not ride.
    pub(super) fn ride_rig(&self) -> Option<(Vec3, Vec3)> {
        let ride = self.riding()?;
        let (profile, puppet) = (
            self.gameplay.ride_profile(ride)?,
            self.gameplay.puppet(ride)?,
        );
        let forward = self.camera().forward();
        // The camera hangs over the ride's eyes, not its feet (`GetViewOrigin`).
        Some(profile.camera.place(
            puppet.eye_point(self.ai_profile.eye_height),
            profile.camera_origin,
            forward,
            self.camera.pitch(),
        ))
    }

    /// One step of the ride's camera (`dt` seconds), by the rule of the one behind the player on
    /// foot (T09-224, [`third_person::pulled_in`]): a wall pulls it in at once, and with the way
    /// clear it goes back out by a third of its distance a second.
    pub(super) fn step_ride_camera(&mut self, dt: f32) {
        let Some((target, wanted)) = self.ride_rig() else {
            return;
        };
        self.third_person.ratio =
            third_person::pulled_in(self.third_person.ratio, self.camera_hit(target, wanted), dt);
    }

    /// How fast the ride's view target moved in a step of `dt` that began with it at `from`, metres a second (T09-882): what the
    /// view is drawn on by, as far as a co-op host's frame is past the step. Zero where there is no rig.
    pub(super) fn ride_way(&self, from: Option<Vec3>, dt: f32) -> Vec3 {
        self.ride_rig()
            .zip(from)
            .map_or(Vec3::ZERO, |((to, _), from)| Self::way_of(from, to, dt))
    }

    /// The speed of a way from `from` to `to` in `dt` seconds; zero for one so fast that it was put there (more than 2.5 m in
    /// a tick, as the parts of a mover are drawn).
    pub(super) fn way_of(from: Vec3, to: Vec3, dt: f32) -> Vec3 {
        let way = (to - from) / dt.max(1.0e-4);
        if way.is_finite() && way.length() < 150.0 {
            way
        } else {
            Vec3::ZERO
        }
    }

    /// The camera behind and above the ride the player sits in, short of any wall between, at
    /// the fraction of the way out the last step left it ([`Self::step_ride_camera`]). While he gets on it glides there
    /// from his eyes at the seat's enter point, and back while he gets off (T09-897).
    pub(super) fn ride_view(&self) -> Camera {
        let mut camera = self.camera();
        if let Some((target, wanted)) = self.ride_rig() {
            let stopped = self.camera_hit(target, wanted).unwrap_or(1.0);
            camera.position = target + (wanted - target) * self.third_person.ratio.min(stopped);
        }
        let Some((on, at, yaw)) = self.climbing_from() else {
            return camera;
        };
        camera.position = Walker::new(at).eye(&self.walk).lerp(camera.position, on);
        camera.rotation = ss2_core::math::Quat::from_rotation_y(yaw)
            .slerp(camera.rotation, on)
            .normalize();
        camera
    }

    /// While the player gets on or off his ride: how far onto the seat he is (0 to 1) as the picture is drawn, and the
    /// place and the heading he climbs from or to.
    fn climbing_from(&self) -> Option<(f32, Vec3, f32)> {
        let sequence = self.drive.as_ref()?.sequence.as_ref()?;
        let (ride, seat) = self.gameplay.ride_of(self.me())?;
        Some((
            sequence.on_after(self.view_ahead),
            self.gameplay.exit_point(ride, seat)?,
            self.gameplay.exit_heading(ride, seat)?,
        ))
    }
}

#[cfg(test)]
#[path = "play_rides_tests.rs"]
mod tests;
