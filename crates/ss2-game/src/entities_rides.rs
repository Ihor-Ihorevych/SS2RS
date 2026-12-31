//! Who sits in which ride (roadmap T09-162; `docs/re/puppet-carry-rides.md` sections 3, 4 and 7):
//! the riders and their seats, the riders a puppet is placed with, the events scripts wait for
//! (`StartedRiding`, `NewRider`, `AllRidersSittingInRide`, `StoppedRiding`, `RiderLost`), the
//! script commands of rides, and the patrol of a vehicle that has no behaviour of its own.
//!
//! A player is a rider like any puppet, under [`super::player_entity_id`]; driving it is
//! [`crate::play::PlaySession`]'s business. While a player sits in a ride the ride is neither a
//! collider nor a damage target: what reaches the player reaches it
//! ([`GameplayWorld::damage_ride`]); and its own brain neither moves, turns nor shoots it
//! (T09-220: [`GameplayWorld::think_ai`] leaves it to the player).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::crew::{KEPT, in_order};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_format_ep::EntityParams;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, SpatialQuery};
use ss2_sim::EntityId;
use ss2_sim::model::Transform;
use ss2_sim::record::{MemberKey, Record, RecordMember, RecordValue};
use ss2_vfs::Vfs;

use super::solid_glue::solid_of;
use super::{Alignment, GameplayWorld};
use crate::free_body::Surface;
use crate::level_files;
use crate::macros::{ActionOutcome, MacroValue};
use crate::rides::{
    self, RideProfile, SEAT_NO_PLAYER, SEAT_NON_PLAYER_INVULNERABLE, SEAT_RIDER_DIES,
    SEAT_WAY_POINT,
};

/// The patrol speed of a vehicle whose record gives none, metres per second.
const PATROL_SPEED: f32 = 15.0;

/// One rider a puppet is placed with (`CCharacterMount`).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Mount {
    params: String,
    behavior: Option<String>,
    seat: String,
}

/// A character on its way to a seat it was told to enter (`CPossessRideEntity`, T09-170).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Approach {
    ride: EntityId,
    seat: usize,
    /// How long it has walked, seconds.
    walked: f32,
}

/// How fast a character walks to its seat, metres a second (stand-in: the original sends it to
/// the seat's enter point with the brain's own movement).
const SEAT_WALK_SPEED: f32 = 4.0;

/// A character that has not reached its seat after this long is put in it (stand-in for the
/// original's brain, which would walk on as long as the ride lives), seconds.
const SEAT_WALK_LIMIT: f32 = 20.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct Seated {
    ride: EntityId,
    seat: usize,
}

/// T08-121: how long the session has to look at a craft a script put a player into.
const FRESH_SECONDS: f32 = 2.0;

/// T08-121: two vehicles whose middles are this close (metres, level) are one in the other: a fighter is some 3 m long.
const OVERLAP: f32 = 1.5;

/// T08-121: the craft a script has put a player into, which another craft stands in.
pub(crate) struct Crowding {
    /// Where it stands.
    pub here: Vec3,
    /// Its own right, level: the way it is moved along.
    pub right: Vec3,
    /// Whether it needs ground under it (a flying craft does not).
    pub ground: bool,
    /// Where every other vehicle stands, whether anyone sits in it or not.
    pub others: Vec<Vec3>,
}

/// The rides of a level.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct RideState {
    /// What each parameter file with seats says, by path.
    profiles: BTreeMap<String, Arc<RideProfile>>,
    /// The health a rider's parameter file gives it.
    rider_health: BTreeMap<String, i64>,
    /// The side (`cb_baAligment`) each mounted rider's behaviour file declares, by path (T09-170).
    #[serde(default)]
    rider_sides: BTreeMap<String, u32>,
    /// The tilted rides that right themselves, with the seconds they have left (T09-245).
    #[serde(default)]
    pub(super) fixing: BTreeMap<EntityId, f32>,
    /// The orientation each of them is turned to (T09-817); none in an older save: upright.
    #[serde(default)]
    pub(super) fix_targets: BTreeMap<EntityId, [f32; 4]>,
    /// The rides a script closed with `DisableUsage` (T09-170): nobody gets into them by the use
    /// key until `EnableUsage`.
    #[serde(default)]
    usage_closed: BTreeSet<EntityId>,
    /// The riders a seat with `SF_NON_PLAYER_IS_INVOULNERABLE` made invulnerable (T09-170).
    #[serde(default)]
    shielded: BTreeSet<EntityId>,
    /// The characters a script's `EnterRide` sent walking to their seat (T09-170).
    #[serde(default)]
    approaching: BTreeMap<EntityId, Approach>,
    riders: BTreeMap<EntityId, Seated>,
    /// The riders still climbing onto their seat: the ride has not heard of them yet (T09-838).
    #[serde(default)]
    climbing: BTreeSet<EntityId>,
    /// The players a script told to get off, until their exit starts (T09-838).
    #[serde(default)]
    told_off: BTreeSet<EntityId>,
    /// The players whose ride died under them on a seat that takes its rider along (T09-837).
    #[serde(default)]
    wrecked: BTreeSet<EntityId>,
    /// T08-121: the rides a script has just put a player into (`EnterRide`, `macMountRide`), with the seconds the
    /// session has left to look at them: the level may have put the craft into another one.
    #[serde(default)]
    fresh: BTreeMap<EntityId, f32>,
    /// T08-165: how fast each hovercraft that falls does, metres a second.
    #[serde(default)]
    pub(super) falling: BTreeMap<EntityId, f32>,
    /// T08-165: the craft made for the others of a team, by the one the level made.
    #[serde(default)]
    pub(super) team: super::team_craft::TeamCrafts,
    /// What `fixed_mount` was of each seated puppet: seated, it neither walks nor stands in the
    /// others' way.
    walked: BTreeMap<EntityId, bool>,
    /// The rides that have said `AllRidersSittingInRide` for the riders they have.
    announced: BTreeSet<EntityId>,
    /// The mount lists of the level, by object id.
    mounts: BTreeMap<u32, Vec<Mount>>,
    /// Puppets made since the last think that are placed with riders.
    waiting: Vec<(EntityId, u32, Box<Record>)>,
    /// Where each rider that was placed with its ride came from (T08-116): the spawner that made the ride, or the ride
    /// itself when the level placed it. Kept after it has fallen off, for a client that has yet to make it.
    #[serde(default)]
    placed_with: BTreeMap<EntityId, EntityId>,
    /// How fast the player drives each ride he sits in (T09-220).
    motion: BTreeMap<EntityId, Vec3>,
    /// How each rolling ball has turned by rolling, and where it was when last looked at
    /// (T09-238).
    rolls: BTreeMap<EntityId, Roll>,
    /// The top speed each rolling ball's parameter file declares, by path: a ball nobody can sit
    /// in has no profile, and runs into the player all the same (T09-284).
    ball_speeds: BTreeMap<String, f32>,
    /// The surface of each ball's model by its parameter file (T09-428).
    #[serde(default)]
    ball_surfaces: BTreeMap<String, Surface>,
    /// In a level with a ball: the surface of every other puppet's model by its parameter file, and the player's (T09-795).
    #[serde(default)]
    met_surfaces: BTreeMap<String, Surface>,
    #[serde(default)]
    player_surface: Option<Surface>,
    /// The acceleration each of those files declares (T09-287).
    #[serde(default)]
    ball_accels: BTreeMap<String, f32>,
    /// What damage at once moves each of those balls, and for how long its motor then rests
    /// (T09-297).
    #[serde(default)]
    ball_pushes: BTreeMap<String, (i32, f32)>,
    /// How each aircraft's parameter file has it lean as it flies, by path (T09-513).
    #[serde(default)]
    air_leans: BTreeMap<String, crate::air_lean::AirLean>,
    /// The motors each aircraft's parameter file gives it, by path (T09-100).
    #[serde(default)]
    air_motors: BTreeMap<String, crate::air_flight::Motors>,
}

/// The turn of a rolling ball's shell (T09-238): in the original the ball is a free sphere the
/// physics rolls (its `Main` part), and only the seat inside keeps upright and turns to its way.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Roll {
    /// Where its middle was.
    last: Vec3,
    /// The shell's rotation in the world.
    turn: Quat,
    /// How fast it is falling, metres a second.
    fall: f32,
}

/// The class whose shell rolls.
const ROLLING_BALL_CLASS: &str = "SRollingBallCharacterEntity";

/// A ball that moved further than this in one look jumped (a teleport, a restore): it does not
/// roll for it, metres.
const ROLL_JUMP: f32 = 5.0;

/// An empty hovercraft this far above the place its springs hold it at falls, metres.
const CRAFT_HANGS: f32 = 1.5;

/// How far below a ball its floor is looked for, metres.
const BALL_FALL_REACH: f32 = 200.0;

/// `turn` after a ball of `radius` rolled over the level ground by `moved`: about the level axis
/// across the way it went, by the way over the radius (the top goes ahead).
#[must_use]
pub(crate) fn rolled(turn: Quat, moved: Vec3, radius: f32) -> Quat {
    let level = Vec3::new(moved.x, 0.0, moved.z);
    let distance = level.length();
    if radius <= 0.0 || distance <= 1e-6 || distance > ROLL_JUMP {
        return turn;
    }
    let axis = Vec3::Y.cross(level / distance);
    (Quat::from_axis_angle(axis, distance / radius) * turn).normalize()
}

/// The ball `p`: which, where its middle is, its radius and how it is turned as it is placed.
fn ball_of(p: &super::PuppetRuntime) -> (EntityId, Vec3, f32, Quat) {
    let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
    // Its origin is its middle: its underside (the hull is at its stretch) is its radius below.
    let radius = if p.hull.bottom < -0.1 {
        -p.hull.bottom
    } else {
        p.hull.radius
    };
    (p.entity, p.position, radius, rotation)
}

impl RideState {
    /// Sit `player` where a co-op host says, over whatever was known (T08-091).
    pub(super) fn set_player(&mut self, player: EntityId, seat: Option<(EntityId, usize)>) {
        match seat {
            Some((ride, seat)) => {
                self.riders.insert(player, Seated { ride, seat });
            }
            None => {
                self.riders.remove(&player);
            }
        }
    }

    /// The top speed and acceleration of the rolling ball whose parameter file is at
    /// `params_path`; `None` for anything else.
    pub(super) fn ball_motor(&self, params_path: Option<&str>) -> Option<(f32, f32)> {
        let path = params_path?;
        let top = *self.ball_speeds.get(path)?;
        Some((top, self.ball_accels.get(path).copied().unwrap_or(15.0)))
    }

    /// How the aircraft whose parameter file is at `params_path` leans as it flies; `None` for
    /// anything else (T09-513).
    pub(super) fn air_lean(&self, params_path: Option<&str>) -> Option<crate::air_lean::AirLean> {
        self.air_leans.get(params_path?).copied()
    }

    /// The motors of the aircraft whose parameter file is at `params_path`.
    pub(super) fn air_motors(
        &self,
        params_path: Option<&str>,
    ) -> Option<crate::air_flight::Motors> {
        self.air_motors.get(params_path?).copied()
    }

    /// The damage a burst of hits must add up to for a push to move the ball whose parameter file
    /// is at `params_path`, and the seconds its motor then rests (T09-297).
    pub(super) fn ball_push_rule(&self, params_path: Option<&str>) -> (i32, f32) {
        params_path
            .and_then(|path| self.ball_pushes.get(path))
            .copied()
            .unwrap_or((70, 0.25))
    }

    /// The surface of the ball whose parameter file is at `params_path`: its model's, else the
    /// engine's default (T09-428).
    pub(super) fn ball_surface(&self, params_path: Option<&str>) -> Surface {
        params_path
            .and_then(|path| self.ball_surfaces.get(path))
            .copied()
            .unwrap_or(Surface::DEFAULT)
    }

    /// The surface a ball meets on the puppet whose parameter file is at `params_path`: its model's, else the
    /// engine's default (T09-795).
    fn met_surface(&self, params_path: Option<&str>) -> Surface {
        params_path
            .and_then(|path| {
                self.met_surfaces
                    .get(path)
                    .or_else(|| self.ball_surfaces.get(path))
            })
            .copied()
            .unwrap_or(Surface::DEFAULT)
    }

    /// Nobody waits for riders any more.
    #[cfg(test)]
    pub(super) fn forget_waiting(&mut self) {
        self.waiting.clear();
    }

    /// The mount list `list`: parameter file, behaviour file and seat of each rider.
    #[cfg(test)]
    pub(super) fn placed_with(&self, list: u32) -> Vec<(String, Option<String>, String)> {
        let mounts = self.mounts.get(&list).into_iter().flatten();
        mounts
            .map(|m| (m.params.clone(), m.behavior.clone(), m.seat.clone()))
            .collect()
    }

    /// A puppet was made from `record`: remember the riders it is placed with, to be put on it at
    /// the next think.
    /// Whether `id` was made with riders that are still to be placed.
    pub(super) fn has_mounts_waiting(&self, id: EntityId) -> bool {
        self.waiting.iter().any(|(ride, _, _)| *ride == id)
    }

    pub(super) fn queue_mounts(&mut self, id: EntityId, record: &Record) {
        if let Some(RecordValue::Ref(Some(list))) =
            record.find(&MemberKey::named("SPuppetEntity", "en_hcpInstanceMounts"))
            && self.mounts.contains_key(list)
        {
            self.waiting.push((id, *list, Box::new(record.clone())));
        }
    }
}

/// The height of the level's floor under `from`, within `reach`.
pub(crate) fn floor_under<S: SpatialQuery>(physics: &S, from: Vec3, reach: f32) -> Option<f32> {
    let level = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let ray = Ray::new(from, Vec3::NEG_Y)?;
    physics.raycast(&ray, reach, &level).map(|hit| hit.point.y)
}

fn text(record: &Record, owner: &str, name: &str) -> Option<String> {
    match record.find(&MemberKey::named(owner, name)) {
        Some(RecordValue::Text(s) | RecordValue::File(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn set(record: &mut Record, owner: &str, name: &str, value: RecordValue) {
    match record
        .members
        .iter_mut()
        .find(|m| m.owner == owner && m.name == name)
    {
        Some(member) => member.value = value,
        None => record.members.push(RecordMember::new(owner, name, value)),
    }
}

impl GameplayWorld {
    /// Read the level's mount lists (`ss2_sim::wld_records::mount_objects`).
    pub(super) fn set_mount_objects(&mut self, objects: &BTreeMap<u32, Record>) {
        for (&id, list) in objects {
            let Some(RecordValue::List(entries)) =
                list.find(&MemberKey::named("CCharacterMounts", "cm_acmMounts"))
            else {
                continue;
            };
            let mounts = entries
                .iter()
                .filter_map(|e| match e {
                    RecordValue::Ref(Some(entry)) => objects.get(entry),
                    _ => None,
                })
                .filter_map(|m| {
                    Some(Mount {
                        params: text(m, "CCharacterMount", "cm_pppPuppetParams")?,
                        behavior: text(m, "CCharacterMount", "cm_pcbCharacterBehavior"),
                        seat: text(m, "CCharacterMount", "cm_idSeat").unwrap_or_default(),
                    })
                })
                .collect();
            self.rides.mounts.insert(id, mounts);
        }
    }

    /// The (parameter file, behaviour file) pairs of every rider a puppet can be placed with.
    pub(super) fn mount_kinds(&self) -> Vec<(String, Option<String>)> {
        self.rides
            .mounts
            .values()
            .flatten()
            .map(|m| (m.params.clone(), m.behavior.clone()))
            .collect()
    }

    /// Read what the parameter files of the puppets and spawner templates that are not in `read` say of them as rides:
    /// a ride's model is read for its seats, which is most of the work (T02-048). Returns the paths of all.
    pub(super) fn read_rides(
        &self,
        vfs: &dyn Vfs,
        templates: &[(String, Option<String>)],
        read: &mut BTreeMap<String, Option<RideProfile>>,
    ) -> BTreeSet<String> {
        let paths: BTreeSet<String> = self
            .puppets
            .values()
            .filter_map(|p| p.params_path.clone())
            .chain(templates.iter().map(|(p, _)| p.clone()))
            .collect();
        let unread = paths.iter().filter(|path| !read.contains_key(*path));
        let unread: Vec<String> = unread.cloned().collect();
        let read_one = |path: &String| rides::read_ride(vfs, path);
        in_order(&unread, KEPT, read_one, |path, profile| {
            read.insert(path.clone(), profile);
        });
        paths
    }

    /// Read the seats of every puppet's and spawner template's parameter file, and the health of
    /// every mounted rider's.
    pub(super) fn resolve_rides(
        &mut self,
        vfs: &dyn Vfs,
        templates: &[(String, Option<String>)],
        mut read: BTreeMap<String, Option<RideProfile>>,
    ) {
        let paths = self.read_rides(vfs, templates, &mut read);
        for (path, profile) in &mut read {
            if let Ok(params) = level_files::params(vfs, path) {
                self.note_ball_params(path, &params);
                self.note_air_params(path, &params);
                if self.rides.ball_speeds.contains_key(path)
                    && let Some(surface) = crate::model_clips::puppet_model_path(vfs, path)
                        .and_then(|model| crate::combat_fx_data::model_surface(vfs, &model))
                        .and_then(|material| Surface::read(vfs, &material))
                {
                    self.rides.ball_surfaces.insert(path.clone(), surface);
                }
            }
            if let Some(profile) = profile.take() {
                self.rides.profiles.insert(path.clone(), Arc::new(profile));
            }
        }
        self.read_met_surfaces(vfs, &paths);
        for (params, behavior) in self.mount_kinds() {
            if let Some(health) = rides::nominal_health(vfs, &params) {
                self.rides.rider_health.insert(params, health);
            }
            if let Some(path) = behavior
                && let Some(side) = rides::behavior_side(vfs, &path)
            {
                self.rides.rider_sides.insert(path, side);
            }
        }
    }

    /// In a level with a rolling ball: what it meets on the other puppets, whose parameter files are `paths`, and on
    /// the player (T09-795).
    fn read_met_surfaces(&mut self, vfs: &dyn Vfs, paths: &BTreeSet<String>) {
        if self.rides.ball_speeds.is_empty() {
            return;
        }
        let of = |model: &str| {
            crate::combat_fx_data::model_surface(vfs, model)
                .and_then(|material| Surface::read(vfs, &material))
        };
        for path in paths {
            if !self.rides.ball_speeds.contains_key(path)
                && let Some(surface) =
                    crate::model_clips::puppet_model_path(vfs, path).and_then(|model| of(&model))
            {
                self.rides.met_surfaces.insert(path.clone(), surface);
            }
        }
        self.rides.player_surface = of(crate::third_person::PLAYER_MODEL);
    }

    /// Keep what the parameter file at `params_path` declares for a rolling ball, if it is one's.
    pub(crate) fn note_ball_params(&mut self, params_path: &str, params: &EntityParams) {
        if let Some(top) = rides::rolling_top_speed(params) {
            self.rides.ball_speeds.insert(params_path.to_string(), top);
            self.rides
                .ball_accels
                .insert(params_path.to_string(), rides::rolling_acceleration(params));
            self.rides
                .ball_pushes
                .insert(params_path.to_string(), rides::rolling_push_rule(params));
        }
    }

    /// Keep how the parameter file at `params_path` has an aircraft fly and lean, if it is one's
    /// (T09-100, T09-513).
    pub(crate) fn note_air_params(&mut self, params_path: &str, params: &EntityParams) {
        if let Some(flight) = crate::ride_flight::Flight::read(&params.root) {
            self.rides
                .air_motors
                .insert(params_path.to_string(), flight.into());
        }
        if let Some(lean) = crate::air_lean::AirLean::read(&params.root) {
            self.rides.air_leans.insert(params_path.to_string(), lean);
        }
    }

    /// Tell the world what a ride is without reading files (a hand-built level, tests).
    pub fn set_ride_profile(&mut self, params_path: &str, profile: RideProfile) {
        self.rides
            .profiles
            .insert(params_path.to_string(), Arc::new(profile));
    }

    /// What `ride` is, when it is a puppet with seats.
    #[must_use]
    pub fn ride_profile(&self, ride: EntityId) -> Option<Arc<RideProfile>> {
        let path = self.puppets.get(&ride)?.params_path.as_ref()?;
        self.rides.profiles.get(path).cloned()
    }

    /// Whether `ride` is an aircraft.
    pub(crate) fn ride_flies(&self, ride: EntityId) -> bool {
        self.ride_profile(ride)
            .is_some_and(|profile| matches!(profile.kind, rides::RideKind::Air(_)))
    }

    /// Everyone who sits on a ride (T09-523).
    pub(crate) fn seated_riders(&self) -> BTreeSet<EntityId> {
        self.rides.riders.keys().copied().collect()
    }

    /// The ride `rider` sits in, and the index of its seat.
    #[must_use]
    pub fn ride_of(&self, rider: EntityId) -> Option<(EntityId, usize)> {
        self.rides.riders.get(&rider).map(|s| (s.ride, s.seat))
    }

    /// Who sits on seat `name` of `ride`.
    #[must_use]
    pub fn rider_on_seat(&self, ride: EntityId, name: &str) -> Option<EntityId> {
        let profile = self.ride_profile(ride)?;
        self.rides
            .riders
            .iter()
            .find(|(_, s)| {
                s.ride == ride && profile.seats.get(s.seat).is_some_and(|d| d.name == name)
            })
            .map(|(&rider, _)| rider)
    }

    /// Every ride that is in the world now.
    pub fn rides(&self) -> impl Iterator<Item = EntityId> + '_ {
        self.puppets
            .values()
            .filter(|p| p.present())
            .map(|p| p.entity)
            .filter(|&id| self.ride_profile(id).is_some())
    }

    /// The riders of `ride`.
    #[must_use]
    pub fn riders_of(&self, ride: EntityId) -> Vec<EntityId> {
        self.rides
            .riders
            .iter()
            .filter(|(_, s)| s.ride == ride)
            .map(|(&rider, _)| rider)
            .collect()
    }

    /// The colliders of `id`'s ride and of those who ride it (T09-116: its bullets pass them).
    #[must_use]
    pub fn mount_colliders(&self, id: EntityId) -> Vec<ss2_physics::query::ColliderId> {
        self.ride_of(id)
            .map(|(ride, _)| ride)
            .into_iter()
            .chain(self.riders_of(id))
            .filter_map(|e| self.puppets.get(&e).map(|p| p.collider_id))
            .collect()
    }

    /// Whether a player sits in `ride`.
    #[must_use]
    pub fn ridden_by_player(&self, ride: EntityId) -> bool {
        self.rides
            .riders
            .iter()
            .any(|(&rider, s)| s.ride == ride && self.players.contains_key(&rider))
    }

    /// The rides with a player in them.
    pub(super) fn player_ridden(&self) -> BTreeSet<EntityId> {
        self.rides
            .riders
            .iter()
            .filter(|(rider, _)| self.players.contains_key(rider))
            .map(|(_, s)| s.ride)
            .collect()
    }

    /// Whether a player could sit in seat `seat` of `ride` now.
    fn open_to_player(&self, ride: EntityId, seat: usize) -> bool {
        let Some(profile) = self.ride_profile(ride) else {
            return false;
        };
        self.puppets
            .get(&ride)
            .is_some_and(super::PuppetRuntime::present)
            && !self.rides.usage_closed.contains(&ride)
            && profile.seats.get(seat).is_some_and(|s| {
                s.flags & (SEAT_WAY_POINT | SEAT_NO_PLAYER) == 0
                    && self.rider_on_seat(ride, &s.name).is_none()
            })
    }

    /// Where seat `seat` of `ride` is in the world now (T09-245): its place on the model, tilted
    /// with the gun about the gun's pivot when the seat hangs on the gun's part (every retail
    /// turret's does), then taken through the ride's own placement.
    #[must_use]
    pub fn seat_point(&self, ride: EntityId, seat: usize) -> Option<Vec3> {
        let profile = self.ride_profile(ride)?;
        let data = profile.seats.get(seat)?;
        let mut at = data.at;
        if data.on_gun
            && let (Some(pivot), Some(pitch)) = (profile.gun_pivot, self.gun_pitch(ride))
        {
            at = pivot + Quat::from_rotation_x(pitch) * (at - pivot);
        }
        self.ride_point(ride, at)
    }

    /// The seat of `ride` a player may take, whatever it looks at (a tool's or a test's choice).
    #[must_use]
    pub fn open_seat(&self, ride: EntityId) -> Option<usize> {
        let seats = self.ride_profile(ride)?.seats.len();
        (0..seats).find(|&i| self.open_to_player(ride, i))
    }

    /// How far `ride`'s body reaches below its origin: the rolling ball's origin is its middle.
    #[must_use]
    pub fn ride_lift(&self, ride: EntityId) -> f32 {
        self.puppets
            .get(&ride)
            .map_or(0.0, |p| (-p.hull.bottom).max(0.0))
    }

    /// Where `local` of `ride`'s model is.
    #[must_use]
    pub fn ride_point(&self, ride: EntityId, local: Vec3) -> Option<Vec3> {
        let puppet = self.puppets.get(&ride)?;
        Some(rides::ride_point(puppet.world_from_model(), local))
    }

    /// The ride and seat a player at `eye` looking along `forward` gets into by using: of every
    /// ride's free seats, the one with the best `FindBestSeat` score ([`rides::seat_score`]: at
    /// most [`rides::SEAT_REACH`] away, inside a cone about the view). The original's player brain
    /// asks every ride so (`TryFindBestRideAndSeat`) whenever its view rests on nothing usable
    /// within reach (T09-233): the view need not meet the ride's body.
    #[must_use]
    pub fn ride_to_board(&self, eye: Vec3, forward: Vec3) -> Option<(EntityId, usize)> {
        let mut best: Option<(f32, EntityId, usize)> = None;
        for puppet in self.puppets.values().filter(|p| p.present()) {
            let ride = puppet.entity;
            let Some(profile) = self.ride_profile(ride) else {
                continue;
            };
            for (i, seat) in profile.seats.iter().enumerate() {
                if !self.open_to_player(ride, i) {
                    continue;
                }
                let at = rides::ride_point(puppet.world_from_model(), seat.at);
                let Some(score) = rides::seat_score(eye, forward, at) else {
                    continue;
                };
                if best.is_none_or(|(s, ..)| score > s) {
                    best = Some((score, ride, i));
                }
            }
        }
        best.map(|(_, ride, seat)| (ride, seat))
    }

    /// Sit `rider` (a puppet or a player) in seat `seat` of `ride`. `false` when it rides already,
    /// there is no such seat or it is taken.
    pub fn board(&mut self, rider: EntityId, ride: EntityId, seat: usize) -> bool {
        let seated = self.board_climbing(rider, ride, seat);
        if seated {
            self.sit_down(rider);
        }
        seated
    }

    /// [`Self::board`] of a rider that has yet to climb on: the seat is his, but `StartedRiding`,
    /// `NewRider` and `AllRidersSittingInRide` wait for [`Self::sit_down`], as the original waits
    /// until he sits (T09-838).
    pub(crate) fn board_climbing(&mut self, rider: EntityId, ride: EntityId, seat: usize) -> bool {
        let Some(name) = self
            .ride_profile(ride)
            .and_then(|p| p.seats.get(seat).map(|s| s.name.clone()))
        else {
            return false;
        };
        if rider == ride
            || self.rides.riders.contains_key(&rider)
            || self.rider_on_seat(ride, &name).is_some()
        {
            return false;
        }
        self.rides.riders.insert(rider, Seated { ride, seat });
        // A wreck he never got to answer for (he died of its blast first) is not this ride's.
        self.rides.wrecked.remove(&rider);
        let yaw = self.puppets.get(&ride).map(|p| {
            let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
            crate::turret::yaw_of(rotation)
        });
        let at = self
            .ride_profile(ride)
            .and_then(|p| p.seats.get(seat).map(|s| s.at))
            .and_then(|at| self.ride_point(ride, at));
        self.rides.approaching.remove(&rider);
        let shield = self
            .ride_profile(ride)
            .and_then(|p| {
                p.seats
                    .get(seat)
                    .map(|s| s.flags & SEAT_NON_PLAYER_INVULNERABLE != 0)
            })
            .unwrap_or(false);
        if let Some(puppet) = self.puppets.get_mut(&rider) {
            // Already walking to its seat: the flag it had before is kept.
            self.rides.walked.entry(rider).or_insert(puppet.fixed_mount);
            puppet.fixed_mount = true;
            if shield && !puppet.invulnerable {
                puppet.invulnerable = true;
                self.rides.shielded.insert(rider);
            }
            if let Some(at) = at {
                self.place_upright(rider, at, yaw);
            }
        }
        self.rides.climbing.insert(rider);
        true
    }

    /// A rider that was climbing on has sat down; nothing for one that is not climbing.
    pub(crate) fn sit_down(&mut self, rider: EntityId) {
        if !self.rides.climbing.remove(&rider) {
            return;
        }
        let Some(&Seated { ride, .. }) = self.rides.riders.get(&rider) else {
            return;
        };
        // A new rider makes the ride say it again when everyone sits.
        self.rides.announced.remove(&ride);
        self.raise_spawner_event("StartedRiding", rider);
        self.raise_spawner_event("NewRider", ride);
    }

    /// `EnableUsage` / `DisableUsage` of a ride (T09-170): a ride a script closed is not offered
    /// to the use key.
    pub(super) fn set_ride_usage(&mut self, id: EntityId, open: bool) {
        if open {
            self.rides.usage_closed.remove(&id);
        } else {
            self.rides.usage_closed.insert(id);
        }
    }

    /// Whether a script has told the player `rider` to get off since last asked.
    pub(crate) fn take_told_off(&mut self, rider: EntityId) -> bool {
        self.rides.told_off.remove(&rider)
    }

    /// Take `rider` out of its seat; a puppet is put at the seat's enter point.
    pub fn leave_ride(&mut self, rider: EntityId) -> Option<Vec3> {
        // T09-771: one still on its way to the seat is called back.
        if self.rides.approaching.contains_key(&rider) {
            self.stop_walking(rider);
        }
        // One thrown off before it sat never started riding (T09-838).
        let sat = !self.rides.climbing.contains(&rider);
        let seated = self.unseat(rider)?;
        let exit = self.exit_point(seated.ride, seated.seat);
        if let Some(at) = exit {
            self.place_upright(rider, at, None);
        }
        if sat {
            self.raise_spawner_event("StoppedRiding", rider);
        }
        self.raise_spawner_event("RiderLost", seated.ride);
        exit
    }

    fn unseat(&mut self, rider: EntityId) -> Option<Seated> {
        let seated = self.rides.riders.remove(&rider)?;
        self.rides.climbing.remove(&rider);
        self.rides.told_off.remove(&rider);
        self.rides.motion.remove(&seated.ride);
        self.rides.announced.remove(&seated.ride);
        if let Some(fixed) = self.rides.walked.remove(&rider)
            && let Some(puppet) = self.puppets.get_mut(&rider)
        {
            puppet.fixed_mount = fixed;
        }
        if self.rides.shielded.remove(&rider)
            && let Some(puppet) = self.puppets.get_mut(&rider)
        {
            puppet.invulnerable = false;
        }
        Some(seated)
    }

    /// Where a rider of `ride`'s seat `seat` gets off: the seat's enter point, on the ride's own
    /// floor; beside the ride without one.
    #[must_use]
    pub fn exit_point(&self, ride: EntityId, seat: usize) -> Option<Vec3> {
        let puppet = self.puppets.get(&ride)?;
        let profile = self.ride_profile(ride)?;
        let at = match profile.seats.get(seat)?.enter {
            Some(enter) => rides::ride_point(puppet.world_from_model(), enter),
            None => {
                let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
                puppet.position + rotation * Vec3::NEG_X * (puppet.hull.radius + 1.0)
            }
        };
        Some(Vec3::new(
            at.x,
            puppet.position.y - self.ride_lift(ride),
            at.z,
        ))
    }

    /// The way a rider of `ride`'s seat `seat` faces where he gets on and off ([`Self::exit_point`]): the heading of the
    /// seat's enter point (T09-897), the ride's own without one.
    #[must_use]
    pub fn exit_heading(&self, ride: EntityId, seat: usize) -> Option<f32> {
        let turned = self.ride_profile(ride)?.seats.get(seat)?.enter_yaw;
        let puppet = self.puppets.get(&ride)?;
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        Some(crate::turret::yaw_of(
            rotation * Quat::from_rotation_y(turned),
        ))
    }

    /// Put the puppet `id` at `position`, upright, turned to `yaw` when given.
    pub(crate) fn place_upright(&mut self, id: EntityId, position: Vec3, yaw: Option<f32>) {
        let Some(puppet) = self.puppets.get_mut(&id) else {
            return;
        };
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let rotation = yaw.map_or(rotation, Quat::from_rotation_y);
        let transform = Transform::new(rotation.to_array(), position.to_array());
        if position.is_finite() && self.model.set_world_transform(id, transform).is_ok() {
            puppet.position = position;
            puppet.model_transform = Mat4::from_rotation_translation(rotation, position);
        }
    }

    /// Put the ride `id` at `position`, turned to `yaw` and banked by `bank` radians about its own
    /// front axis (positive: the right side up, as in a turn to the left; T09-225, a hovercraft
    /// leans into its turns).
    pub(crate) fn place_banked(&mut self, id: EntityId, position: Vec3, yaw: f32, bank: f32) {
        let Some(puppet) = self.puppets.get_mut(&id) else {
            return;
        };
        let rotation = Quat::from_rotation_y(yaw) * Quat::from_rotation_z(bank);
        let transform = Transform::new(rotation.to_array(), position.to_array());
        if position.is_finite() && self.model.set_world_transform(id, transform).is_ok() {
            puppet.position = position;
            puppet.model_transform = Mat4::from_rotation_translation(rotation, position);
        }
    }

    /// The player tilts the gun of the turret `ride` to `pitch` radians (positive up, T09-225).
    pub fn set_ride_gun_pitch(&mut self, ride: EntityId, pitch: f32) {
        if let Some(puppet) = self.puppets.get_mut(&ride)
            && pitch.is_finite()
        {
            let range = puppet.gun.range();
            puppet.gun.pitch = pitch.clamp(range.0, range.1);
        }
    }

    /// How far the gun of the turret `id` is tilted, radians, positive up (T09-225): what the
    /// gun part of its model is drawn turned by. `None` for anything that is not a turret, or a
    /// gun that is level.
    #[must_use]
    pub fn gun_pitch(&self, id: EntityId) -> Option<f32> {
        self.puppets
            .get(&id)
            .filter(|p| p.turn_rate.is_some())
            .map(|p| p.gun.pitch)
            .filter(|pitch| pitch.abs() > 1e-4)
    }

    /// The player drives `ride` at `velocity` this tick (its walk animation follows it).
    pub fn set_ride_motion(&mut self, ride: EntityId, velocity: Vec3) {
        if velocity.is_finite() {
            self.rides.motion.insert(ride, velocity);
        }
    }

    /// How fast a player drives `ride` ([`Self::set_ride_motion`]); zero for a ride nobody has driven.
    #[must_use]
    pub(crate) fn ride_motion(&self, ride: EntityId) -> Vec3 {
        self.rides.motion.get(&ride).copied().unwrap_or(Vec3::ZERO)
    }

    /// How loud the engine of `ride`, which a player drives, is this tick: the `share` of its own speed he asks of it, 0 to 1
    /// (T06-090, [`super::PuppetRuntime::moving_sound_ratio`]).
    pub fn set_ride_sound(&mut self, ride: EntityId, share: f32) {
        if let Some(puppet) = self.puppets.get_mut(&ride) {
            puppet.vigour.hear(share.clamp(0.0, 1.0));
        }
    }

    /// Whether `ride` moves now: driven by a player, at a walking pace or more; on its own, its
    /// movement animation is not the standing one (T09-169: its riders' moving clip).
    #[must_use]
    pub fn ride_moving(&self, ride: EntityId) -> bool {
        if self.ridden_by_player(ride) {
            return self.rides.motion.get(&ride).is_some_and(|v| {
                Vec3::new(v.x, 0.0, v.z).length() > crate::facing::MIN_WANTED_SPEED
            });
        }
        self.puppets
            .get(&ride)
            .is_some_and(|p| p.locomotion.class() != crate::moving_anim::speed::IDLE)
    }

    /// How fast each ride with a player in it is driven.
    pub(super) fn ride_motions(&self) -> BTreeMap<EntityId, Vec3> {
        let ridden = self.player_ridden();
        self.rides
            .motion
            .iter()
            .filter(|(ride, _)| ridden.contains(ride))
            .map(|(&ride, &v)| (ride, v))
            .collect()
    }

    /// `ride` plays its shooting clip `clip` as the player fires its guns: once, lasting `seconds`,
    /// or looping (T09-233), at `speed` times its own pace. Its barrels, flash and sound are those
    /// of the clip.
    pub fn play_ride_clip(
        &mut self,
        ride: EntityId,
        clip: &str,
        seconds: f32,
        speed: f32,
        looped: bool,
    ) {
        if self.puppets.contains_key(&ride) {
            self.play_gun_clip(ride, clip, seconds, speed, looped);
        }
    }

    /// The player stopped shooting `ride`'s guns (T09-233, `UnprepareCGS`): its looping shooting
    /// clip `looping` ends, and its clip for the end of the shooting, `reload`, plays once.
    pub fn end_ride_shooting(&mut self, ride: EntityId, looping: Option<&str>, reload: &str) {
        if !self.puppets.contains_key(&ride) {
            return;
        }
        if let Some(clip) = looping {
            self.stop_clip(ride, clip);
        }
        if !reload.is_empty() {
            let seconds = self.puppet_clip_seconds(ride, reload).unwrap_or(0.0);
            self.play_gun_clip(ride, reload, seconds, 1.0, false);
        }
    }

    /// The number scripts keep on entity `id` (`SetCustomData`; T09-020e: the arrows a player of
    /// `5_7_bossarena` collected for the crossbow turret), 0 when none was set.
    #[must_use]
    pub fn custom_data(&self, id: EntityId) -> i64 {
        self.custom_data.get(&id).copied().unwrap_or(0)
    }

    /// The shots `ride` has left for its primary (`slot` 0) or secondary (1) fire key; `None` for
    /// no limit (T09-168, `macSetPrimaryAmmo`).
    #[must_use]
    pub fn ride_ammo(&self, ride: EntityId, slot: usize) -> Option<i64> {
        self.puppets
            .get(&ride)
            .and_then(|p| p.script.ammo.get(slot).copied().flatten())
    }

    /// A shot of `ride`'s fire key `slot` starts: one less is left. `false` when none is (the
    /// original then stops the shooting, `DoConsecutiveGenericShooting`).
    pub fn spend_ride_ammo(&mut self, ride: EntityId, slot: usize) -> bool {
        let Some(left) = self
            .puppets
            .get_mut(&ride)
            .and_then(|p| p.script.ammo.get_mut(slot))
        else {
            return true;
        };
        match left {
            Some(0) => false,
            Some(n) => {
                *n -= 1;
                true
            }
            None => true,
        }
    }

    /// The height above which the aircraft `ride` does not climb (`macSetMaxAltitude`), if a
    /// script gave one.
    #[must_use]
    pub fn max_altitude(&self, ride: EntityId) -> Option<f32> {
        self.puppets.get(&ride).and_then(|p| p.script.max_altitude)
    }

    /// Say how high the aircraft `ride` climbs: a co-op guest, whom the host does not tell, learns it (T08-167).
    pub(crate) fn set_max_altitude(&mut self, ride: EntityId, top: Option<f32>) {
        if let Some(puppet) = self.puppets.get_mut(&ride) {
            puppet.script.max_altitude = top;
        }
    }

    /// Put the aircraft `id` at `position`, turned by `rotation` (T09-168: heading, lean and bank).
    pub(crate) fn place_turned(&mut self, id: EntityId, position: Vec3, rotation: Quat) {
        let Some(puppet) = self.puppets.get_mut(&id) else {
            return;
        };
        let transform = Transform::new(rotation.to_array(), position.to_array());
        if position.is_finite()
            && rotation.is_finite()
            && self.model.set_world_transform(id, transform).is_ok()
        {
            puppet.position = position;
            puppet.model_transform = Mat4::from_rotation_translation(rotation, position);
        }
    }

    /// Hurt `ride` in its rider's place. Returns whether that destroyed it.
    pub fn damage_ride(&mut self, ride: EntityId, hit: crate::projectile::DamageHit) -> bool {
        use crate::projectile::DamageTarget;
        self.puppets
            .get_mut(&ride)
            .filter(|p| p.present())
            .is_some_and(|p| p.receive_damage(hit))
    }

    /// Remember the players a dead ride takes with it, while the ride is still on the roster.
    pub(super) fn note_wrecks(&mut self) {
        let taken: Vec<EntityId> = self
            .rides
            .riders
            .iter()
            .filter(|(rider, seated)| {
                self.players.contains_key(rider)
                    && self.puppets.get(&seated.ride).is_some_and(|p| !p.alive)
                    && self
                        .ride_profile(seated.ride)
                        .and_then(|p| p.seats.get(seated.seat).map(|seat| seat.flags))
                        .is_some_and(|f| f & SEAT_RIDER_DIES != 0)
            })
            .map(|(&rider, _)| rider)
            .collect();
        self.rides.wrecked.extend(taken);
    }

    /// Whether the ride of `rider` died and takes him along; answers once.
    pub(crate) fn take_wrecked_rider(&mut self, rider: EntityId) -> bool {
        self.rides.wrecked.remove(&rider)
    }

    /// One tick of the rides: put the placed riders on, drop the riders of what is gone, say
    /// `AllRidersSittingInRide`, carry the riders along, and drive the vehicles on patrol.
    pub fn think_rides<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        self.rides.fresh.retain(|_, left| {
            *left -= dt;
            *left > 0.0
        });
        self.mount_waiting();
        self.note_wrecks();
        let lost: Vec<(EntityId, bool)> = self
            .rides
            .riders
            .iter()
            .filter_map(|(rider, seated)| {
                let rider_gone = !self.players.contains_key(rider)
                    && !self.puppets.get(rider).is_some_and(|p| p.alive);
                let ride_gone = !self.puppets.get(&seated.ride).is_some_and(|p| p.alive);
                (rider_gone || ride_gone).then_some((*rider, ride_gone && !rider_gone))
            })
            .collect();
        for (rider, ride_died) in lost {
            let flags = self.rides.riders.get(&rider).and_then(|s| {
                self.ride_profile(s.ride)
                    .and_then(|p| p.seats.get(s.seat).map(|seat| seat.flags))
            });
            if let Some(seated) = self.unseat(rider) {
                self.raise_spawner_event("RiderLost", seated.ride);
            }
            // T09-170: `DoDying` of the ride: a rider on a seat that dies with its ride dies; the
            // others fall out.
            if ride_died
                && flags.is_some_and(|f| f & SEAT_RIDER_DIES != 0)
                && let Some(puppet) = self.puppets.get_mut(&rider)
            {
                let hit = crate::projectile::DamageHit {
                    impulse: None,
                    amount: super::queries::INSTAKILL_DAMAGE,
                    damage_type: crate::projectile::DamageType::Unset,
                    dealer: crate::projectile::NO_DEALER,
                    direction: Vec3::ZERO,
                    point: puppet.position,
                };
                crate::projectile::DamageTarget::receive_damage(puppet, hit);
            }
        }
        self.walk_to_seats(physics, dt);
        let full: BTreeSet<EntityId> = self
            .rides
            .riders
            .values()
            .map(|s| s.ride)
            .filter(|ride| !self.rides.announced.contains(ride))
            .filter(|&ride| {
                self.rides
                    .riders
                    .iter()
                    .all(|(r, s)| s.ride != ride || !self.rides.climbing.contains(r))
            })
            .collect();
        for ride in full {
            self.rides.announced.insert(ride);
            self.raise_spawner_event("AllRidersSittingInRide", ride);
            // T08-165: the script waits for the level's own craft; whoever took a copy counts as well.
            if let Some(original) = self.copied_from(ride)
                && self.puppets.get(&original).is_some_and(|p| p.alive)
                && self.rides.announced.insert(original)
            {
                self.raise_spawner_event("AllRidersSittingInRide", original);
            }
        }
        self.make_team_craft(physics, dt);
        self.step_ride_fixing(dt);
        self.drive_patrols(physics, dt);
        self.drop_balls(physics, dt);
        self.drop_hovercraft(physics, dt);
        self.roll_balls(dt);
        let carried: Vec<(EntityId, Seated)> = self
            .rides
            .riders
            .iter()
            .filter(|(rider, _)| self.puppets.contains_key(rider))
            .map(|(&rider, &seated)| (rider, seated))
            .collect();
        for (rider, seated) in carried {
            let Some(at) = self.seat_point(seated.ride, seated.seat) else {
                continue;
            };
            // Its own turning (aiming) is left alone.
            self.place_upright(rider, at, None);
        }
    }

    /// How the shell of the rolling ball `ride` is turned in the world now (T09-238), `None` for
    /// any other puppet: its model is drawn so.
    #[must_use]
    pub fn ball_turn(&self, ride: EntityId) -> Option<Quat> {
        self.rides.rolls.get(&ride).map(|r| r.turn)
    }

    /// A rolling ball no player drives lies on the level's floor, its middle its radius above
    /// it, and falls to it from higher up: in the original it is a free sphere of the physics,
    /// and many are placed above their floor.
    ///
    /// **Stand-in:** only its height; it does not bounce, pick up speed down a slope or rest
    /// on anything that moves.
    fn drop_balls<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        let balls: Vec<(EntityId, Vec3, f32, Quat)> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.hull.bottom < -0.5)
            .filter(|p| self.has_class(p.entity, ROLLING_BALL_CLASS))
            .filter(|p| !self.ridden_by_player(p.entity))
            // One its spawner threw is on its arc (T09-250).
            .filter(|p| !self.is_in_flight(p.entity))
            .map(|p| {
                let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
                (p.entity, p.position, -p.hull.bottom, rotation)
            })
            .collect();
        for (id, at, radius, placed) in balls {
            // From its top: a ball put with its middle in the floor is lifted out.
            let from = at + Vec3::Y * radius;
            let Some(floor) = floor_under(physics, from, radius + BALL_FALL_REACH) else {
                continue;
            };
            let rest = floor + radius;
            let roll = self.rides.rolls.entry(id).or_insert(Roll {
                last: at,
                turn: placed,
                fall: 0.0,
            });
            let mut height = rest;
            if at.y > rest {
                roll.fall += crate::ground::DEFAULT_GRAVITY * dt;
                height = (at.y - roll.fall * dt).max(rest);
            }
            if height <= rest {
                roll.fall = 0.0;
            }
            if (height - at.y).abs() > 1e-4 {
                self.place_upright(id, Vec3::new(at.x, height, at.z), None);
            }
        }
    }

    /// An empty hovercraft high above the floor falls to where its springs hold it (T08-165): `5_2` and the last fight of
    /// `7_7` make theirs 3 to 10 m up, where nobody could get in. In the original it is a body of the physics.
    ///
    /// **Stand-in:** only its height, and only from more than [`CRAFT_HANGS`] above that place: one that was left on its
    /// springs, or put on the floor by the level, stays as it is.
    fn drop_hovercraft<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        let gravity = crate::ground::DEFAULT_GRAVITY;
        let ridden: BTreeSet<EntityId> = self.rides.riders.values().map(|s| s.ride).collect();
        let craft: Vec<(EntityId, Vec3, f32)> = self
            .puppets
            .values()
            .filter(|p| p.present() && !p.patrol.is_patrolling())
            .filter(|p| !ridden.contains(&p.entity) && !self.is_in_flight(p.entity))
            .filter_map(|p| match self.ride_profile(p.entity)?.kind {
                rides::RideKind::Ground(rides::Mobility { hover: Some(h), .. }) => {
                    let lift = (-p.hull.bottom).max(0.0);
                    Some((p.entity, p.position, lift + h.range(lift, gravity).rest))
                }
                _ => None,
            })
            .collect();
        let empty: BTreeSet<EntityId> = craft.iter().map(|(id, ..)| *id).collect();
        self.rides.falling.retain(|id, _| empty.contains(id));
        // The floor, and what moves and carries: a lift, a door.
        let carries = QueryFilter {
            mask: ss2_physics::spatial::Layers::PLATFORM,
            ..QueryFilter::default()
        };
        for (id, at, above) in craft {
            let falls = self.rides.falling.get(&id).copied();
            let from = at + Vec3::Y * 0.1;
            let Some(floor) = Ray::new(from, Vec3::NEG_Y)
                .and_then(|ray| physics.raycast(&ray, BALL_FALL_REACH, &carries))
                .map(|hit| hit.point.y)
            else {
                continue;
            };
            let rest = floor + above;
            if falls.is_none() && at.y - rest < CRAFT_HANGS {
                continue;
            }
            let speed = falls.unwrap_or(0.0) + gravity * dt;
            let height = (at.y - speed * dt).max(rest);
            if height > rest {
                self.rides.falling.insert(id, speed);
            } else {
                self.rides.falling.remove(&id);
            }
            self.place_upright(id, Vec3::new(at.x, height, at.z), None);
        }
    }

    /// Turn the shells of a co-op client's rolling balls by how far they were moved since the last look (T08-089):
    /// only the picture, the host moves them.
    pub(crate) fn replica_roll_balls(&mut self) {
        let balls: Vec<(EntityId, Vec3, f32, Quat)> = self
            .puppets
            .values()
            .filter(|p| p.present() && self.has_class(p.entity, ROLLING_BALL_CLASS))
            .map(ball_of)
            .collect();
        for (id, at, radius, placed) in balls {
            let roll = self.rides.rolls.entry(id).or_insert(Roll {
                last: at,
                turn: placed,
                fall: 0.0,
            });
            roll.turn = rolled(roll.turn, at - roll.last, radius);
            roll.last = at;
            if let Some(ball) = self.puppets.get_mut(&id) {
                ball.vigour.show_rolling();
            }
        }
    }

    /// Roll every rolling ball's shell by how far it went since the last look, `dt` seconds ago.
    /// A ball nobody drives runs into the player with that speed (its kick,
    /// `crate::entities::air`'s contact kick; its nominal speed is its top speed). The speed is
    /// the one it tried to roll at, as a walker's is: pressing against him, it goes on kicking.
    fn roll_balls(&mut self, dt: f32) {
        let ridden = self.player_ridden();
        let balls: Vec<(EntityId, Vec3, f32, Quat)> = self
            .puppets
            .values()
            .filter(|p| p.present() && self.has_class(p.entity, ROLLING_BALL_CLASS))
            .map(ball_of)
            .collect();
        for (id, at, radius, placed) in balls {
            let last = self.rides.rolls.get(&id).map_or(at, |r| r.last);
            let wanted = at - last;
            let driven = ridden.contains(&id);
            let mut to = at;
            if !driven && wanted.length() <= ROLL_JUMP {
                let touched;
                (to, touched) = self.stopped_at_players(id, wanted, at);
                if to != at {
                    self.place_upright(id, to, None);
                }
                // It comes off him again (T09-287).
                if let Some(out) = touched
                    && let Some(puppet) = self.puppets.get_mut(&id)
                {
                    let own = self.rides.ball_surface(puppet.params_path.as_deref());
                    let his = self.rides.player_surface.unwrap_or(Surface::DEFAULT);
                    puppet
                        .vigour
                        .rebound(-out, crate::ball_drive::restitution(own, his));
                }
                // T09-795: nor does it go through the other puppets.
                let (kept, met) = self.stopped_at_puppets(id, to - last, to, radius);
                if kept != to {
                    to = kept;
                    self.place_upright(id, to, None);
                }
                for (other, out) in met {
                    self.ball_hits(id, other, out);
                }
            }
            let roll = self.rides.rolls.entry(id).or_insert(Roll {
                last: at,
                turn: placed,
                fall: 0.0,
            });
            // The shell of a ball that moves by itself turns as fast as its motor and the floor have it turn
            // (T09-795), whatever way it goes meanwhile.
            let turned = self
                .puppets
                .get(&id)
                .filter(|p| !driven && p.vigour.is_ball())
                .map_or(to - last, |p| p.vigour.spin() * dt);
            roll.turn = rolled(roll.turn, turned, radius);
            roll.last = to;
            let top = self
                .puppets
                .get(&id)
                .and_then(|p| p.params_path.as_ref())
                .and_then(|path| self.rides.ball_speeds.get(path))
                .copied()
                .unwrap_or(0.0);
            if dt > 0.0
                && top > 0.0
                && wanted.length() <= ROLL_JUMP
                && !driven
                && let Some(puppet) = self.puppets.get_mut(&id)
            {
                puppet.vigour.note_charge(wanted, dt, top);
            }
        }
    }

    /// Where the ball `id`, moved by `moved` to `at`, ends: it stops against a player, as the
    /// sphere of the original's physics does, at the distance its kick and his own walk measure
    /// him from it. The AI that moves it does not keep a ball out of anyone.
    fn stopped_at_players(&self, id: EntityId, moved: Vec3, at: Vec3) -> (Vec3, Option<Vec3>) {
        let Some(mut solid) = self.puppets.get(&id).and_then(solid_of) else {
            return (at, None);
        };
        let mut touched = None;
        let mut step = Vec3::new(moved.x, 0.0, moved.z);
        // As it was before the move.
        solid.shift(-step);
        for (&player, record) in &self.players {
            let Some(hull) = self.player_hull(player).filter(|_| record.alive) else {
                continue;
            };
            let Some(touch) = solid.contact(hull.feet, hull.height) else {
                continue;
            };
            // `out` points from the ball to him.
            let over = step.dot(touch.out) - touch.gap.max(0.0);
            if !touch.above && over > 0.0 {
                step -= touch.out * over;
                touched = Some(touch.out);
            }
        }
        let to = Vec3::new(at.x - moved.x + step.x, at.y, at.z - moved.z + step.z);
        (to, touched)
    }

    /// Where the ball `id` of `radius`, moved by `moved` to `at`, ends among the other puppets, and whom it ran into, each
    /// with the level way from the ball to it (T09-795). A puppet is its upright hull; whoever sits in a ride is
    /// inside that ride's.
    pub(super) fn stopped_at_puppets(
        &self,
        id: EntityId,
        moved: Vec3,
        at: Vec3,
        radius: f32,
    ) -> (Vec3, Vec<(EntityId, Vec3)>) {
        let mut step = Vec3::new(moved.x, 0.0, moved.z);
        let from = at - step;
        let mut met = Vec::new();
        for other in self.puppets.values().filter(|p| p.present()) {
            let hull = other.hull;
            if other.entity == id
                || other.walks_free()
                || self.rides.riders.contains_key(&other.entity)
                || self.rides.approaching.contains_key(&other.entity)
                || hull.radius <= 0.0
            {
                continue;
            }
            // How wide the ball is at the height the two meet.
            let (low, high) = (
                other.position.y + hull.bottom,
                other.position.y + hull.top.max(hull.bottom),
            );
            let aside = at.y - at.y.clamp(low, high);
            let wide = (radius * radius - aside * aside).max(0.0).sqrt();
            if wide <= 0.05 {
                continue;
            }
            let way = other.position - from;
            let way = Vec3::new(way.x, 0.0, way.z);
            let Some(out) = way.try_normalize() else {
                continue;
            };
            let gap = way.length() - wide - hull.radius;
            let over = step.dot(out) - gap.max(0.0);
            if over > 0.0 {
                step -= out * over;
                met.push((other.entity, out));
            }
        }
        (Vec3::new(from.x + step.x, at.y, from.z + step.z), met)
    }

    /// The ball `id` runs into the puppet `other`, which is `out` (level, unit) of it: they share the blow by their
    /// masses, and a walker is thrown out of the way (T09-795). What does not walk holds like a wall.
    fn ball_hits(&mut self, id: EntityId, other: EntityId, out: Vec3) {
        let (Some(ball), Some(puppet)) = (self.puppets.get(&id), self.puppets.get(&other)) else {
            return;
        };
        let walks = puppet.walks_on_ground() && !puppet.script.boss;
        let rolls = puppet.vigour.is_ball();
        let theirs = if rolls {
            puppet.vigour.velocity()
        } else {
            self.flight_velocity(other).unwrap_or(Vec3::ZERO)
        };
        let closing = (ball.vigour.velocity() - theirs).dot(out);
        if closing <= 0.0 {
            return;
        }
        let back = crate::ball_drive::restitution(
            self.rides.ball_surface(ball.params_path.as_deref()),
            self.rides.met_surface(puppet.params_path.as_deref()),
        );
        let mass = |p: &super::PuppetRuntime| p.mass.unwrap_or(crate::solid_bodies::PLAYER_MASS);
        let heavy = if walks || rolls {
            mass(puppet)
        } else {
            f32::INFINITY
        };
        let (own, their) = crate::ball_drive::shared(closing, out, mass(ball), heavy, back);
        if let Some(ball) = self.puppets.get_mut(&id) {
            ball.vigour.set_velocity(ball.vigour.velocity() + own);
        }
        if rolls && let Some(puppet) = self.puppets.get_mut(&other) {
            puppet.vigour.set_velocity(puppet.vigour.velocity() + their);
        } else if walks {
            self.shove(other, theirs + their);
        }
    }

    /// One step of every character a script sent to a seat (T09-170): it walks straight to the
    /// seat's enter point and, once there, sits (`CPossessRideEntity`; the climb is not played).
    fn walk_to_seats<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        let walkers: Vec<(EntityId, Approach)> = self
            .rides
            .approaching
            .iter()
            .map(|(&id, &a)| (id, a))
            .collect();
        for (id, approach) in walkers {
            let ride_alive = self.puppets.get(&approach.ride).is_some_and(|p| p.alive);
            let alive = self.puppets.get(&id).is_some_and(|p| p.alive);
            if !ride_alive || !alive || self.rides.riders.contains_key(&id) {
                self.stop_walking(id);
                continue;
            }
            let Some(goal) = self
                .ride_profile(approach.ride)
                .and_then(|p| p.seats.get(approach.seat).map(|s| s.enter.unwrap_or(s.at)))
                .and_then(|local| self.ride_point(approach.ride, local))
            else {
                self.stop_walking(id);
                continue;
            };
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            let from = puppet.position;
            let flat = Vec3::new(goal.x - from.x, 0.0, goal.z - from.z);
            let walked = approach.walked + dt;
            if flat.length() <= crate::tactics::GOAL_REACHED_RADIUS || walked >= SEAT_WALK_LIMIT {
                // T09-771: a seat somebody else took meanwhile: it walks on as before.
                if !self.board(id, approach.ride, approach.seat) {
                    self.stop_walking(id);
                }
                continue;
            }
            let lift = (-puppet.hull.bottom).max(0.0);
            let step = (SEAT_WALK_SPEED * dt).min(flat.length());
            let mut to = from + flat.normalize_or_zero() * step;
            to.y = floor_under(physics, to + Vec3::Y * 2.0, 8.0).map_or(from.y, |y| y + lift);
            let yaw = crate::turret::yaw_towards(from, goal);
            self.place_upright(id, to, yaw);
            if let Some(a) = self.rides.approaching.get_mut(&id) {
                a.walked = walked;
            }
        }
    }

    /// Give up the walk of `id` to its seat.
    fn stop_walking(&mut self, id: EntityId) {
        self.rides.approaching.remove(&id);
        if let Some(fixed) = self.rides.walked.remove(&id)
            && let Some(puppet) = self.puppets.get_mut(&id)
        {
            puppet.fixed_mount = fixed;
        }
    }

    /// The mount of a rider of the character `kind` ([`kind_hash`](super::kind_hash) of its parameter file) that a ride
    /// made from `record` is placed with (T08-116).
    fn rider_mount(&self, record: &Record, kind: u32) -> Option<Mount> {
        let RecordValue::Ref(Some(list)) =
            record.find(&MemberKey::named("SPuppetEntity", "en_hcpInstanceMounts"))?
        else {
            return None;
        };
        self.rides
            .mounts
            .get(list)?
            .iter()
            .find(|m| super::replica::kind_hash(&m.params) == kind)
            .cloned()
    }

    /// Whether a ride made from `record` is placed with a rider of the character `kind` (T08-116).
    pub(super) fn has_rider_of(&self, record: &Record, kind: u32) -> bool {
        self.rider_mount(record, kind).is_some()
    }

    /// Where `rider` came from when it was placed with a ride: the ride's spawner, or the ride the level placed.
    pub(super) fn placed_with(&self, rider: EntityId) -> Option<EntityId> {
        self.rides.placed_with.get(&rider).copied()
    }

    /// On a co-op replica (T08-116): the rider of the character `kind` that has fallen off a ride made from `record`,
    /// on foot at `position`; `None` when such a ride has no rider of that kind.
    pub(super) fn replica_make_fallen_rider(
        &mut self,
        record: &Record,
        kind: u32,
        position: Vec3,
    ) -> Option<EntityId> {
        let mount = self.rider_mount(record, kind)?;
        self.make_rider(record, &mount, position)
    }

    /// On a co-op replica (T08-116): the host says `rider` belongs to `from`; when that is not the ride it sits in here,
    /// it has fallen off.
    pub(super) fn replica_keep_seated(&mut self, rider: EntityId, from: EntityId) {
        if let Some((ride, _)) = self.ride_of(rider)
            && self.replica_resolve(from.to_u64()) != Some(ride)
        {
            self.unseat(rider);
        }
    }

    /// On a co-op replica (T08-116): the characters `gone` are no more. Who sat in one of them is on foot, and none of
    /// them sits anywhere. A ride the level placed is remembered for its rider, who may be reported yet.
    pub(super) fn replica_rides_gone(&mut self, gone: &[EntityId]) {
        let off: Vec<EntityId> = self
            .rides
            .riders
            .iter()
            .filter(|(rider, s)| {
                !self.players.contains_key(rider)
                    && (gone.contains(rider) || gone.contains(&s.ride))
            })
            .map(|(&rider, _)| rider)
            .collect();
        for rider in off {
            self.unseat(rider);
        }
        let mut waiting = std::mem::take(&mut self.rides.waiting);
        waiting.retain(|(ride, ..)| !(gone.contains(ride) && self.replica_made_here(*ride)));
        self.rides.waiting = waiting;
    }

    fn mount_waiting(&mut self) {
        let puppets = &self.puppets;
        self.rides
            .placed_with
            .retain(|rider, _| puppets.contains_key(rider));
        for (ride, list, record) in std::mem::take(&mut self.rides.waiting) {
            let Some(mounts) = self.rides.mounts.get(&list).cloned() else {
                continue;
            };
            for mount in mounts {
                let Some(profile) = self.ride_profile(ride) else {
                    break;
                };
                let seat = if mount.seat.is_empty() {
                    Some(0)
                } else {
                    profile.seats.iter().position(|s| s.name == mount.seat)
                };
                let Some(seat) = seat else {
                    continue;
                };
                let Some(at) = self.puppets.get(&ride).map(|p| p.position) else {
                    break;
                };
                if let Some(rider) = self.make_rider(&record, &mount, at) {
                    let from = self.spawned_by.get(&ride).copied().unwrap_or(ride);
                    self.rides.placed_with.insert(rider, from);
                    self.board(rider, ride, seat);
                }
            }
        }
    }

    /// On a co-op replica (T08-116): the rider of `ride` the host reports, of the character
    /// `kind` ([`kind_hash`](super::kind_hash) of its parameter file), made and seated as the
    /// host's own think does it (a replica runs no think): the first seat of the ride's placed
    /// riders that has no rider here yet; on foot at `position` when the ride is dead or gone.
    pub(crate) fn replica_make_rider(
        &mut self,
        ride: EntityId,
        kind: u32,
        position: Vec3,
    ) -> Option<EntityId> {
        let (list, record) = self
            .rides
            .waiting
            .iter()
            .find(|(r, ..)| *r == ride)
            .map(|(_, list, record)| (*list, record.clone()))?;
        if !self.puppets.get(&ride).is_some_and(|p| p.alive) {
            return self.replica_make_fallen_rider(&record, kind, position);
        }
        let mounts = self.rides.mounts.get(&list)?.clone();
        let profile = self.ride_profile(ride)?;
        for mount in mounts {
            if super::replica::kind_hash(&mount.params) != kind {
                continue;
            }
            let seat = if mount.seat.is_empty() {
                Some(0)
            } else {
                profile.seats.iter().position(|s| s.name == mount.seat)
            };
            let Some(seat) = seat else {
                continue;
            };
            let taken = self
                .rides
                .riders
                .iter()
                .any(|(r, s)| s.ride == ride && s.seat == seat && self.puppets.contains_key(r));
            if taken {
                continue;
            }
            let rider = self.make_rider(&record, &mount, position)?;
            self.board(rider, ride, seat);
            return Some(rider);
        }
        None
    }

    /// A new character for `mount` at `position`, made out of the ride's own record.
    fn make_rider(
        &mut self,
        ride_record: &Record,
        mount: &Mount,
        position: Vec3,
    ) -> Option<EntityId> {
        let mut record = ride_record.clone();
        record.class = super::LEGGED_CLASS.to_string();
        record.name = String::new();
        let behavior = mount
            .behavior
            .clone()
            .map_or(RecordValue::Ref(None), RecordValue::File);
        let health = self.rides.rider_health.get(&mount.params).copied();
        let health = RecordValue::Float(health.unwrap_or(100) as f64);
        let none = RecordValue::Ref(None);
        for (owner, name, value) in [
            (
                "SPuppetEntity",
                "en_pppPuppetParams",
                RecordValue::File(mount.params.clone()),
            ),
            (
                "SPuppetProperties",
                "ep_pppPuppetParams",
                RecordValue::File(mount.params.clone()),
            ),
            ("SPuppetEntity", "en_pcbCharacterBehavior", behavior.clone()),
            ("SPuppetProperties", "ep_pcbCharacterBehavior", behavior),
            ("SPuppetEntity", "en_hcpInstanceMounts", none.clone()),
            ("SPuppetEntity", "en_henDeathSpawner", none),
            ("SPuppetEntity", "en_slHealth", health.clone()),
            ("SPuppetEntity", "en_slHealthMax", health),
            ("SPuppetEntity", "en_slArmor", RecordValue::Float(0.0)),
            ("SPuppetEntity", "en_fStretch", RecordValue::Float(1.0)),
        ] {
            set(&mut record, owner, name, value);
        }
        let id = self.spawn_copy(&record, position, [0.0, 0.0, 0.0, 1.0])?;
        // T09-170: the side is the one its behaviour file declares (`cb_baAligment`, as a placed
        // character's is); a rider with no behaviour has no side to read: stand-in, by the folder
        // of its parameter file.
        let read = mount
            .behavior
            .as_ref()
            .and_then(|b| self.rides.rider_sides.get(b))
            .map(|&side| Alignment::from_raw(side as i32));
        let friendly = mount.params.to_ascii_lowercase().contains("/npcs/");
        if let Some(puppet) = self.puppets.get_mut(&id) {
            puppet.alignment = read.unwrap_or(if friendly {
                Alignment::Good
            } else {
                Alignment::Evil
            });
        }
        Some(id)
    }

    /// A vehicle without a behaviour has no think loop, but a script's `PatrolMarkers` drives it
    /// from marker to marker all the same (`1_4_approachingcity`'s delivery of a hover fighter).
    fn drive_patrols<S: SpatialQuery>(&mut self, physics: &S, dt: f32) {
        let patrolling: Vec<EntityId> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.passive && p.patrol.is_patrolling())
            .map(|p| p.entity)
            .filter(|&id| !self.ridden_by_player(id))
            .collect();
        for id in patrolling {
            let speed = match self.ride_profile(id).map(|p| p.kind) {
                Some(rides::RideKind::Ground(m)) => m.forward,
                _ => PATROL_SPEED,
            };
            let markers = &self.markers;
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            let Some(goal) = puppet.patrol.patrol_goal(markers) else {
                continue;
            };
            let speed = speed * puppet.patrol.speed_multiplier();
            let lift = (-puppet.hull.bottom).max(0.0);
            let from = puppet.position;
            let flat = Vec3::new(goal.point.x - from.x, 0.0, goal.point.z - from.z);
            if flat.length() <= crate::tactics::GOAL_REACHED_RADIUS {
                let out = puppet.patrol.patrol_goal_reached(markers);
                puppet.sync_patrol_abilities();
                for event in out.events {
                    self.raise_spawner_event(event, id);
                }
                continue;
            }
            let step = (speed * dt).min(flat.length());
            let mut to = from + flat.normalize_or_zero() * step;
            // Over the floor under it; towards the marker's height where there is none.
            let floor = floor_under(physics, to + Vec3::Y * 3.0, 12.0);
            to.y = floor.map_or_else(
                || from.y + (goal.point.y - from.y) * (step / flat.length()),
                |y| y + lift,
            );
            let yaw = crate::turret::yaw_towards(from, goal.point);
            self.place_upright(id, to, yaw);
        }
    }

    /// The script commands of rides: `ExitAllRidersFromRide`, `EnterRide`, `macMountRide` and
    /// `ExitRide`. `None` when `name` is none of them.
    pub(crate) fn ride_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        match name {
            "ExitAllRidersFromRide" => {
                for &ride in targets {
                    for rider in self.riders_of(ride) {
                        // T09-838: a player climbs off as by his own key (his session plays it);
                        // a puppet has no exit sequence here (stand-in).
                        if self.players.contains_key(&rider) {
                            self.rides.told_off.insert(rider);
                        } else {
                            self.leave_ride(rider);
                        }
                    }
                }
            }
            "ExitRide" => {
                for &rider in targets {
                    self.leave_ride(rider);
                }
            }
            // `macMountRide` is immediate (the original's too); `EnterRide` of a character walks
            // to the seat first (T09-170), and a player's brain teleports (the use key).
            "EnterRide" | "macMountRide" => {
                let ride = args.first().and_then(MacroValue::entity)?;
                let profile = self.ride_profile(ride)?;
                let seat = args
                    .get(1)
                    .and_then(MacroValue::as_str)
                    .and_then(|n| profile.seats.iter().position(|s| s.name == n))
                    .unwrap_or(0);
                for &rider in targets {
                    let walks = name == "EnterRide"
                        && self.puppets.contains_key(&rider)
                        && !self.players.contains_key(&rider)
                        && !self.rides.riders.contains_key(&rider)
                        && !self.rides.approaching.contains_key(&rider)
                        && self.puppets.get(&ride).is_some_and(|p| p.alive)
                        && profile.seats.get(seat).is_some()
                        && self.puppets.get(&rider).is_some_and(|p| p.alive);
                    if walks {
                        if let Some(puppet) = self.puppets.get_mut(&rider) {
                            self.rides.walked.insert(rider, puppet.fixed_mount);
                            puppet.fixed_mount = true;
                        }
                        self.rides.approaching.insert(
                            rider,
                            Approach {
                                ride,
                                seat,
                                walked: 0.0,
                            },
                        );
                    } else if self.board(rider, ride, seat) && self.players.contains_key(&rider) {
                        self.rides.fresh.insert(ride, FRESH_SECONDS);
                    }
                }
            }
            _ => return None,
        }
        Some(ActionOutcome::Done)
    }

    /// T08-121: whether a script has just put a player into `ride` (and the session has not looked at it yet). The use
    /// key never does: a craft a player walks up to and takes stays where it stands.
    pub(crate) fn take_fresh_mount(&mut self, ride: EntityId) -> bool {
        self.rides.fresh.remove(&ride).is_some()
    }

    /// T08-121: what the session needs to move the craft `ride` out of another craft the level put it into. `None`
    /// unless `ride` is a vehicle (a gun on its post or a thing that does not move is where the level put it) and
    /// another vehicle, whoever sits in it, really overlaps it: within [`OVERLAP`] metres. The Pyramid's script puts each
    /// fighter by how many players are still to be born, so a player who comes in late gets the spot of the one born
    /// last.
    pub(crate) fn crowded_by_other_craft(&self, ride: EntityId) -> Option<Crowding> {
        let moves = |id: EntityId| {
            self.ride_profile(id).map(|p| match p.kind {
                crate::rides::RideKind::Ground(_) => Some(true),
                crate::rides::RideKind::Air(_) => Some(false),
                _ => None,
            })
        };
        let ground = moves(ride)??;
        let here = self.puppets.get(&ride)?.position;
        let others: Vec<Vec3> = self
            .puppets
            .iter()
            .filter(|(id, p)| **id != ride && p.alive && moves(**id).flatten().is_some())
            .map(|(_, p)| p.position)
            .collect();
        others
            .iter()
            .any(|o| {
                Vec3::new(o.x - here.x, 0.0, o.z - here.z).length() < OVERLAP
                    && (o.y - here.y).abs() < 3.0
            })
            .then(|| {
                let right = self.puppets.get(&ride).map_or(Vec3::X, |p| {
                    let r = p.model_transform.x_axis.truncate();
                    Some(Vec3::new(r.x, 0.0, r.z).normalize_or_zero())
                        .filter(|r| *r != Vec3::ZERO)
                        .unwrap_or(Vec3::X)
                });
                Crowding {
                    here,
                    right,
                    ground,
                    others,
                }
            })
    }

    /// The script calls of rides: `GetRide` and `GetRiderOnSeat`.
    pub(super) fn ride_call(
        &self,
        target: &MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        let found = match name {
            "GetRide" => self.ride_of(target.entity()?).map(|(ride, _)| ride),
            "GetRiderOnSeat" => {
                let seat = args.first().and_then(MacroValue::as_str)?;
                self.rider_on_seat(target.entity()?, seat)
            }
            _ => return None,
        };
        Some(found.map_or(MacroValue::Null, MacroValue::Entity))
    }
}

#[cfg(test)]
#[path = "entities_rides_tests.rs"]
mod tests;
