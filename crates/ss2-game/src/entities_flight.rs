//! Thrown puppets (roadmap T09-115): the flight of a spawnee its spawner's launcher threw. A
//! child of `entities`; the body is [`crate::free_body`].
//!
//! **What the original does.** `SpawnOneSpawnee` makes the spawnee, puts it on the ground below
//! when the spawner has `en_bAutoFallDown`, and sets its body's velocity to the launcher's
//! (`docs/re/spawner-spawn-side.md` section 9). That is all: the puppet is alive, can be shot and
//! its brain runs while it is in the air.
//!
//! **Here** a puppet that walks the level (not a flier, an aircraft or a fixed mount) flies the
//! arc with its own hull under the level's gravity until it first meets a floor; from there
//! [`crate::ground`] has it again. The brain goes on as for any puppet, but where the legs would
//! take the puppet meanwhile is overruled by the arc.
//!
//! **Stand-ins, labelled.** No air control (the original's legged puppets steer a little while
//! they fall, T09-131); a thrown puppet passes through the other puppets; a puppet that does not
//! walk (a flier's own motor takes over at once) is not carried by its launch velocity.
//!
//! Sim-safe: deterministic, no clock, no hash maps.

use ss2_core::math::Vec3;
use ss2_physics::query::SpatialQuery;
use ss2_sim::EntityId;

use super::GameplayWorld;
use super::force_field_glue::LiveField;
use crate::free_body::{FreeBody, Surface, auto_fall_position};
use crate::hull::Hull;
use crate::solid_bodies::PLAYER_MASS;
use crate::triggers::Toucher;

/// A puppet in the air on its launch.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct Flight {
    body: FreeBody,
    /// Where the arc has brought it.
    at: Vec3,
    /// What the spawner asked for and has not been done yet: the ground search.
    auto_fall: bool,
    velocity: Vec3,
}

/// The hull a puppet is thrown with: its own, no wider than half its height (the walls' sweep
/// narrows a squat hull the same way, [`crate::hull`]).
fn flight_hull(hull: &Hull) -> Hull {
    Hull {
        radius: hull.radius.min(((hull.top - hull.bottom) * 0.5).max(0.05)),
        ..*hull
    }
}

impl GameplayWorld {
    /// Note that the new puppet `id` was spawned with `velocity` (zero without a launcher) by a
    /// spawner whose `en_bAutoFallDown` is `auto_fall`.
    pub(super) fn launch_puppet(&mut self, id: EntityId, velocity: Vec3, auto_fall: bool) {
        let Some(puppet) = self.puppets.get(&id) else {
            return;
        };
        let thrown = puppet.walks_on_ground() && velocity.is_finite() && velocity != Vec3::ZERO;
        if !thrown && !auto_fall {
            return;
        }
        self.flights.insert(
            id,
            Flight {
                body: FreeBody::new(puppet.position, false),
                at: puppet.position,
                auto_fall,
                velocity: if thrown { velocity } else { Vec3::ZERO },
            },
        );
    }

    /// Let the new puppet `id`, released in the air by a spawn source, fall from where it is (one
    /// its launcher threw is already on its arc).
    pub(super) fn drop_puppet(&mut self, id: EntityId) {
        let Some(puppet) = self.puppets.get(&id).filter(|p| p.walks_on_ground()) else {
            return;
        };
        self.flights.entry(id).or_insert_with(|| Flight {
            body: FreeBody::new(puppet.position, false),
            at: puppet.position,
            auto_fall: false,
            velocity: Vec3::ZERO,
        });
    }

    /// Move every thrown puppet along its arc by `dt` seconds against `physics`, and put the new
    /// spawnees of an auto-fall spawner on the ground. Part of
    /// [`crate::play::PlaySession::update`], after [`Self::think_ai`] (whose moves of a puppet in
    /// flight this overrules).
    pub fn step_flights<S: SpatialQuery + ?Sized>(&mut self, physics: &S, dt: f32) {
        // T09-395: a field's updraught that beats gravity lifts a walker off the floor.
        self.lift_puppets_off();
        if self.flights.is_empty() {
            return;
        }
        let gravity = self.gravity;
        // T09-380: the force fields push a puppet in the air.
        let fields = self.force_fields_now();
        let mut done = Vec::new();
        let mut moved = Vec::new();
        for (&id, flight) in &mut self.flights {
            let Some(puppet) = self.puppets.get(&id).filter(|p| p.present()) else {
                done.push(id);
                continue;
            };
            if flight.auto_fall {
                flight.auto_fall = false;
                if let Some(ground) = auto_fall_position(physics, flight.at) {
                    flight.at = ground;
                }
                flight.body = FreeBody::new(flight.at, false);
                flight.body.launch(flight.velocity, false);
                moved.push((id, flight.at));
                if flight.velocity == Vec3::ZERO {
                    done.push(id);
                    continue;
                }
            } else if flight.velocity != Vec3::ZERO && flight.body.velocity() == Vec3::ZERO {
                flight.body.launch(flight.velocity, false);
            }
            flight.velocity = Vec3::ZERO;
            let hull = flight_hull(&puppet.hull);
            if !fields.is_empty() {
                let toucher = Toucher::puppet(id, &puppet.hull, flight.at);
                let mass = puppet.mass.unwrap_or(PLAYER_MASS).max(1.0);
                if let Some(v) =
                    LiveField::velocity_of(&fields, &toucher, mass, flight.body.velocity(), dt)
                {
                    flight.body.set_velocity(v);
                }
            }
            let middle = Vec3::Y * ((hull.bottom + hull.top) * 0.5);
            flight.at = flight.body.step(
                physics,
                &hull,
                middle,
                flight.at,
                gravity,
                false,
                dt,
                self.surfaces.for_body(Surface::DEFAULT),
            );
            moved.push((id, flight.at));
            if flight.body.has_touched_floor() || !flight.body.is_awake() {
                done.push(id);
            }
        }
        for (id, to) in moved {
            if let Some(puppet) = self.puppets.get_mut(&id) {
                super::place_puppet(&mut self.model, puppet, to, 0.0);
            }
        }
        for id in done {
            self.flights.remove(&id);
        }
    }

    /// Whether the puppet `id` is still in the air on its launch.
    #[must_use]
    pub fn is_in_flight(&self, id: EntityId) -> bool {
        self.flights.contains_key(&id)
    }
}
