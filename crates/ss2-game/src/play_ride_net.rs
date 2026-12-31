//! A player in a ride on a co-op client (roadmap T08-091): the host says who sits where, how far he is with
//! getting on or off and how many shots the ride has left; the client seats him, puts his view behind the ride
//! and draws him on it.
//!
//! His **own** ride answers his keys at once (T08-167): his machine takes the same step of it that the host takes
//! ([`PlaySession::steer`]) with every input, as it does of the walker on foot, and the host's word on the state after
//! an input puts it right where the two differ ([`PlaySession::ride_from_the_host`]). What the ride does to others (its
//! kicks, its guns, the damage) is the host's alone. A ride that somebody else sits in as well, and one whose player is
//! dead, is placed as every other puppet.
//!
//! **Stand-ins.** The snapshot says where the ride is, how fast it goes, where it faces and how far the climb is; the
//! rest of what the step keeps (a hovercraft's spring, its bank, the speed of a turn) is the client's own. The height
//! a script lets an aircraft climb to is not told: the client learns it when the host's stops climbing.

use ss2_core::math::{Quat, Vec2, Vec3};
use ss2_physics::controller::Walker;
use ss2_sim::EntityId;

use super::super::coop_replication::PlayerNet;
use super::super::{PlayInput, PlaySession};
use super::{RideDrive, RideKind, Sequence};
use crate::coop::PlayerSlot;

/// A ride's heading is right when it is this close to the host's, radians.
const HEADING_TOLERANCE: f32 = 0.01;
/// ... and a climb this close, seconds.
const CLIMB_TOLERANCE: f32 = 0.05;
/// How much slower than the client's own the host's aircraft climbs when its height limit is taken for the reason,
/// metres per second.
const HELD_DOWN: f32 = 1.0;
/// An old host does not say how fast an aircraft goes; what its places tell is this much off at most, metres per second.
const SEEN_SPEED_TOLERANCE: f32 = 3.0;

/// What a player in a ride does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RidePhase {
    /// Sits.
    #[default]
    Seated,
    /// Gets on.
    Entering,
    /// Gets off.
    Exiting,
}

/// The ride of one player as the host sends it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RideNet {
    /// The host's id of the ride.
    pub ride: EntityId,
    /// The seat's index in the ride's profile.
    pub seat: u8,
    /// Whether he sits, gets on or gets off.
    pub phase: RidePhase,
    /// Hundredths of a second into getting on or off.
    pub elapsed: u16,
    /// The shots left for the two fire keys, `None` for no limit.
    pub ammo: [Option<u16>; 2],
}

impl PlaySession {
    /// What the clients are told of the ride of the player in `slot`, and how fast it goes.
    pub(in super::super) fn ride_net(&self, slot: PlayerSlot) -> Option<(RideNet, Vec3)> {
        let drive = if slot == self.active {
            self.drive.as_ref()
        } else {
            self.parked.get(slot.index())?.as_ref()?.drive.as_ref()
        }?;
        let rider = crate::entities::player_entity_id(u32::from(slot.0));
        let (ride, seat) = self.gameplay.ride_of(rider)?;
        if ride != drive.ride {
            return None;
        }
        let (phase, elapsed) = drive
            .sequence
            .as_ref()
            .map_or((RidePhase::Seated, 0.0), |s| {
                let phase = if s.exiting {
                    RidePhase::Exiting
                } else {
                    RidePhase::Entering
                };
                (phase, s.elapsed)
            });
        let ammo = [0, 1].map(|slot| {
            self.gameplay
                .ride_ammo(ride, slot)
                .map(|n| n.clamp(0, i64::from(u16::MAX) - 1) as u16)
        });
        Some((
            RideNet {
                ride,
                seat: u8::try_from(seat).ok()?,
                phase,
                elapsed: (elapsed * 100.0) as u16,
                ammo,
            },
            // An aircraft flies by its own velocity; its body is only put where it is.
            if drive.flight.velocity == Vec3::ZERO {
                drive.body.velocity
            } else {
                drive.flight.velocity
            },
        ))
    }

    /// Whether the hands of the player in `slot` are not free for a weapon ([`Self::hands_busy`]).
    pub(in super::super) fn seat_hands_busy(&self, slot: PlayerSlot) -> bool {
        let taken = if slot == self.active {
            self.fire_taken
        } else {
            self.parked
                .get(slot.index())
                .and_then(|p| p.as_ref())
                .is_some_and(|p| p.fire_taken)
        };
        let carries = self.gameplay.carried_by(u32::from(slot.0)).is_some();
        taken || carries
    }

    /// The way the player in `slot` fell when he last died (T09-783).
    pub(in super::super) fn seat_fell(&self, slot: PlayerSlot) -> u8 {
        let fell = if slot == self.active {
            self.fell
        } else {
            (self.parked.get(slot.index()))
                .and_then(|p| p.as_ref())
                .map_or(0, |p| p.fell)
        };
        u8::try_from(fell).unwrap_or(0)
    }

    /// Seat the active player of a replica as the host says in `host`, or take him out of the ride he sits in.
    pub(in super::super) fn follow_ride(&mut self, host: &PlayerNet) {
        let me = self.me();
        let told = host.ride.and_then(|net| {
            let ride = self.gameplay.replica_local_id(net.ride.to_u64());
            // A ride this client does not know (yet): he is drawn on foot until it does.
            let seats = self.gameplay.ride_profile(ride)?.seats.len();
            (usize::from(net.seat) < seats).then_some((net, ride))
        });
        let Some((net, ride)) = told else {
            // T09-897: who has climbed off faces as the seat's enter point does.
            let climbed_off = self
                .drive
                .as_ref()
                .is_some_and(|d| d.sequence.as_ref().is_some_and(|s| s.exiting));
            let facing = self
                .gameplay
                .ride_of(me)
                .filter(|_| climbed_off)
                .and_then(|(ride, seat)| self.gameplay.exit_heading(ride, seat));
            self.gameplay.replica_seat(me, None);
            if self.drive.take().is_some() {
                self.forget_predictions();
                self.teleport(host.feet);
                if let Some(yaw) = facing {
                    self.look_along(yaw);
                }
            }
            return;
        };
        self.gameplay
            .replica_seat(me, Some((ride, usize::from(net.seat))));
        self.gameplay
            .replica_ride_ammo(ride, net.ammo.map(|n| n.map(i64::from)));
        let elapsed = f32::from(net.elapsed) / 100.0;
        if self.drive.as_ref().is_none_or(|d| d.ride != ride) {
            if !self.take_the_wheel(ride) {
                return;
            }
            // T08-167: the inputs since then are steps of the ride; else they mean nothing now.
            if self.own_ride().is_none() {
                self.forget_predictions();
            }
            if net.phase == RidePhase::Entering {
                self.play_sequence(false, elapsed);
            }
        }
        if self.own_ride().is_some() {
            // The rest is `coop_predict::reconcile`'s.
            return;
        }
        let exiting = |d: &RideDrive| d.sequence.as_ref().map(|s| s.exiting);
        let now = self.drive.as_ref().and_then(exiting);
        match (net.phase, now) {
            (RidePhase::Seated, Some(_)) => {
                if let Some(drive) = self.drive.as_mut() {
                    drive.sequence = None;
                }
            }
            (RidePhase::Exiting, None | Some(false)) => self.play_sequence(true, elapsed),
            _ => {}
        }
        if let Some(drive) = self.drive.as_mut() {
            drive.body.velocity = host.velocity;
        }
        self.follow_the_ride();
    }

    /// Show the getting on or off, `elapsed` seconds into it.
    fn play_sequence(&mut self, exiting: bool, elapsed: f32) {
        let steps = self.sequence_steps(exiting);
        if let Some(drive) = self.drive.as_mut() {
            drive.sequence = steps.map(|steps| Sequence {
                exiting,
                steps,
                elapsed,
            });
        }
    }

    /// The walker and the heading of the active rider are the ride's.
    pub(in super::super) fn follow_the_ride(&mut self) {
        let Some(drive) = self.drive.as_mut() else {
            return;
        };
        let Some(puppet) = self.gameplay.puppet(drive.ride) else {
            return;
        };
        let feet = puppet.position - Vec3::Y * self.gameplay.ride_lift(drive.ride);
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        drive.yaw = crate::turret::yaw_of(rotation);
        drive.body.position = feet;
        self.walker = Walker::new(feet);
        if let Some(eye) = self.seat_eye() {
            self.camera.set_position(eye);
        }
    }

    /// The ride that this replica's own player drives ahead of the host's word (T08-167), if he is in one that is
    /// driven so (module docs).
    #[must_use]
    pub fn own_ride(&self) -> Option<EntityId> {
        let local = self.replica.as_ref()?.local;
        let ride = self.drive.as_ref()?.ride;
        if local != self.active || !self.vitals.is_alive() {
            return None;
        }
        let shared = self.seated().into_iter().any(|slot| {
            slot != local
                && self
                    .gameplay
                    .ride_of(crate::entities::player_entity_id(u32::from(slot.0)))
                    .is_some_and(|(other, _)| other == ride)
        });
        (!shared && self.gameplay.ride_profile(ride)?.kind != RideKind::Other).then_some(ride)
    }

    /// The state of the ride after a predicted step, to compare the host's word with.
    pub(in super::super) fn own_ride_state(&self) -> Option<RideDrive> {
        self.own_ride().and_then(|_| self.drive.clone())
    }

    /// Put the own ride where its last step put it, `offset` beside it (a correction that still fades), and the eyes of
    /// its rider with it.
    pub(in super::super) fn put_own_ride(&mut self, offset: Vec3) {
        let Some(ride) = self.own_ride() else {
            return;
        };
        let Some((at, rotation)) = self.drive.as_ref().and_then(|d| d.placed) else {
            return;
        };
        self.gameplay.place_turned(ride, at + offset, rotation);
        if let Some(eye) = self.seat_eye() {
            self.camera.set_position(eye);
        }
    }

    /// Where the last step put the own ride.
    pub(in super::super) fn own_ride_at(&self) -> Option<Vec3> {
        self.drive.as_ref()?.placed.map(|(at, _)| at)
    }

    /// How the host's ride of this snapshot stands: its place and its turn, if the snapshot lists it.
    fn told_ride(&self, host: &PlayerNet) -> Option<(Vec3, Quat)> {
        let r = self.replica.as_ref()?;
        let (tick, transform) = r.remote.newest_puppet(host.ride?.ride.to_u64())?;
        let (_, rotation, at) = transform.to_scale_rotation_translation();
        (tick == r.last_tick && rotation.is_finite() && at.is_finite()).then_some((at, rotation))
    }

    /// Whether the state `after` a predicted step is what the host says in `host` of the same step.
    pub(in super::super) fn ride_agrees(&self, after: &RideDrive, host: &PlayerNet) -> bool {
        let Some(net) = host.ride else {
            return false;
        };
        let flies = after.flies(self);
        let speed = if flies {
            after.flight.velocity
        } else {
            after.body.velocity
        };
        // An old host says nothing of an aircraft's speed.
        let untold = flies && host.velocity == Vec3::ZERO;
        let heading = match (self.told_ride(host), after.placed) {
            (Some((_, told)), Some((_, own))) => heading_between(own, told).abs(),
            _ => 0.0,
        };
        let elapsed = f32::from(net.elapsed) / 100.0;
        let climb = match (&after.sequence, net.phase) {
            (None, RidePhase::Seated) => true,
            // The host is at the very end of the climb, or he is.
            (None, RidePhase::Entering) => self.sequence_steps(false).is_none_or(|steps| {
                steps.iter().map(|(_, s)| s).sum::<f32>() - elapsed < CLIMB_TOLERANCE
            }),
            (None, RidePhase::Exiting) => false,
            (Some(s), RidePhase::Seated) => !s.exiting && s.seconds() - s.elapsed < CLIMB_TOLERANCE,
            (Some(s), phase) => {
                s.exiting == (phase == RidePhase::Exiting)
                    && (s.elapsed - elapsed).abs() < CLIMB_TOLERANCE
            }
        };
        climb
            && ride_error(after, host) <= super::super::coop_predict::POSITION_TOLERANCE
            && (untold
                || (speed - host.velocity).length()
                    <= super::super::coop_predict::VELOCITY_TOLERANCE)
            && heading <= HEADING_TOLERANCE
    }

    /// Put the own ride into the state the host says it was in after a step, whose own outcome was `after` (`None`: the
    /// step was not of this ride). `up`: the key to climb was held in it.
    pub(in super::super) fn ride_from_the_host(
        &mut self,
        after: Option<RideDrive>,
        host: &PlayerNet,
        up: bool,
    ) {
        let (Some(ride), Some(net)) = (self.own_ride(), host.ride) else {
            return;
        };
        let told = self.told_ride(host);
        let known = after.is_some();
        let Some(mut drive) = after.or_else(|| self.drive.take()) else {
            return;
        };
        let lift = Vec3::Y * self.gameplay.ride_lift(ride);
        let flies = drive.flies(self);
        drive.body.position = if known {
            super::super::coop_predict::rewind_position(drive.body.position, host.feet)
        } else {
            host.feet
        };
        if flies {
            let own = drive.flight.velocity;
            let velocity = if host.velocity == Vec3::ZERO {
                // It hangs still, or the host is an old one, whose aircraft's places tell how fast it goes.
                let seen = self
                    .replica
                    .as_ref()
                    .and_then(|r| r.remote.puppet_speed(net.ride.to_u64()))
                    .unwrap_or(Vec3::ZERO);
                if known && (seen - own).length() < SEEN_SPEED_TOLERANCE {
                    own
                } else {
                    seen
                }
            } else {
                host.velocity
            };
            drive.flight.velocity = velocity;
            let height = (host.feet + lift).y;
            let top = self.gameplay.max_altitude(ride);
            if known && up && host.velocity != Vec3::ZERO && own.y - velocity.y > HELD_DOWN {
                self.gameplay
                    .set_max_altitude(ride, Some(top.map_or(height, |t| t.min(height))));
            } else if top.is_some_and(|t| height > t + HELD_DOWN && velocity.y > HELD_DOWN) {
                self.gameplay.set_max_altitude(ride, None);
            }
        } else {
            drive.body.velocity = host.velocity;
        }
        if let Some((_, rotation)) = told {
            match drive.placed.filter(|_| known) {
                Some((_, own)) => {
                    let turn = heading_between(own, rotation);
                    if turn.abs() > HEADING_TOLERANCE {
                        drive.yaw += turn;
                        drive.flight.yaw += turn;
                    }
                }
                None => {
                    drive.yaw = crate::turret::yaw_of(rotation);
                    drive.flight.yaw = drive.yaw;
                }
            }
        }
        drive.placed = Some(if flies {
            (drive.body.position + lift, drive.flight.rotation())
        } else {
            told.unwrap_or((drive.body.position + lift, Quat::from_rotation_y(drive.yaw)))
        });
        drive.sequence = None;
        self.walker = Walker::new(drive.body.position);
        self.drive = Some(drive);
        if net.phase != RidePhase::Seated {
            self.play_sequence(
                net.phase == RidePhase::Exiting,
                f32::from(net.elapsed) / 100.0,
            );
        }
        self.put_own_ride(Vec3::ZERO);
    }

    /// The predicted tick of the own ride: what the host does with this input, but for what the ride does to others.
    fn drive_ahead(&mut self, input: &PlayInput, dt: f32) -> bool {
        let Some(profile) = self
            .own_ride()
            .and_then(|ride| self.gameplay.ride_profile(ride))
        else {
            return false;
        };
        let Some(mut drive) = self.drive.take() else {
            return false;
        };
        if let Some(sequence) = drive.sequence.as_mut() {
            sequence.elapsed += dt.max(0.0);
            // Getting off ends when the host says so.
            if !sequence.exiting && sequence.elapsed >= sequence.seconds() {
                drive.sequence = None;
            }
        }
        let busy = drive.sequence.is_some();
        if !busy {
            drive.seated_for += dt.max(0.0);
        }
        self.steer(&mut drive, &profile, input, busy, dt);
        self.drive = Some(drive);
        true
    }

    /// A tick of the local player of a replica in a ride instead of walking: his ride goes as he drives it, and where it
    /// is not his alone ([`Self::own_ride`]) his view turns and the rest is the host's.
    pub(in super::super) fn sit_in_ride(&mut self, input: &PlayInput, dt: f32) {
        if self.drive_ahead(input, dt) {
            return;
        }
        self.camera.update(
            0.0,
            &crate::freefly::FreeFlyInput {
                look: input.look,
                ..crate::freefly::FreeFlyInput::default()
            },
        );
        let profile = self
            .drive
            .as_ref()
            .and_then(|d| self.gameplay.ride_profile(d.ride));
        if let Some(profile) = profile {
            self.camera
                .clamp_pitch(profile.camera.min_pitch, profile.camera.max_pitch);
        }
        self.follow_the_ride();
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
    }

    /// The clips of every player who rides go on by `dt` (a client's tick).
    pub(in super::super) fn advance_riders(&mut self, dt: f32) {
        self.for_each_player(|s| {
            // His own went on with its step.
            if s.own_ride().is_some() {
                return;
            }
            let Some(drive) = s.drive.as_mut() else {
                return;
            };
            match drive.sequence.as_mut() {
                Some(sequence) => {
                    sequence.elapsed += dt;
                    // Getting off ends when the host says so.
                    if !sequence.exiting && sequence.elapsed >= sequence.seconds() {
                        drive.sequence = None;
                    }
                }
                None => drive.seated_for += dt,
            }
        });
    }

    /// Whether the active player is in a ride as far as this session knows.
    pub(in super::super) fn in_ride(&self) -> bool {
        self.drive.is_some()
    }
}

impl RideDrive {
    /// Whether the ride is an aircraft.
    fn flies(&self, session: &PlaySession) -> bool {
        (session.gameplay.ride_profile(self.ride))
            .is_some_and(|p| matches!(p.kind, RideKind::Air(_)))
    }

    /// Whether it is the ride `ride`.
    pub(in super::super) fn is_of(&self, ride: EntityId) -> bool {
        self.ride == ride
    }
}

/// How far the state `after` a step is from where the host says the ride is, metres.
pub(in super::super) fn ride_error(after: &RideDrive, host: &PlayerNet) -> f32 {
    super::super::coop_predict::position_error(after.body.position, host.feet)
}

/// How far the heading of `to` is turned from that of `from`, radians, the shorter way.
fn heading_between(from: Quat, to: Quat) -> f32 {
    use std::f32::consts::{PI, TAU};
    let turn = crate::turret::yaw_of(to) - crate::turret::yaw_of(from);
    (turn + PI).rem_euclid(TAU) - PI
}
