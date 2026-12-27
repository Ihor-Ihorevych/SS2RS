//! A player in a ride on a co-op client (roadmap T08-091): the host says who sits where, how far he is with
//! getting on or off and how many shots the ride has left; the client seats him, puts his view behind the ride
//! and draws him on it. The ride itself is the host's puppet, placed as every other one: the local player's step
//! moves nothing while he rides ([`PlaySession::sit_in_ride`]), so a ride answers the keys one round trip late
//! (a stand-in: it is not predicted).

use ss2_core::math::{Vec2, Vec3};
use ss2_physics::controller::Walker;
use ss2_sim::EntityId;

use super::super::coop_replication::PlayerNet;
use super::super::{PlayInput, PlaySession};
use super::{RideDrive, Sequence};
use crate::coop::PlayerSlot;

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
            drive.body.velocity,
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
        let carries = self.gameplay.carried_prop().is_some()
            && self.gameplay.carrier_slot() == u32::from(slot.0);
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
            self.forget_predictions();
            if net.phase == RidePhase::Entering {
                self.play_sequence(false, elapsed);
            }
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

    /// A tick of the local player of a replica in a ride instead of walking: his view turns, the rest is the
    /// host's.
    pub(in super::super) fn sit_in_ride(&mut self, input: &PlayInput, dt: f32) {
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
