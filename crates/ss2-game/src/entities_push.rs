//! Props that hits and the walking player move (roadmap T07-068, [`crate::prop_push`] has the
//! rules): a free prop wakes as the [`FreeBody`] a thrown one is, so it slides, falls off what it
//! stood on, and floats or sinks in water (T07-064).

use ss2_core::math::{Mat4, Vec3};
use ss2_physics::geometry::{Aabb, Ray};
use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};
use ss2_sim::EntityId;

use super::GameplayWorld;
use super::props_glue::PropRuntime;
use crate::fluids;
use crate::free_body::{FreeBody, Surface, solid_filter};
use crate::macros::{ActionOutcome, MacroValue};
use crate::projectile::DamageTarget;
use crate::prop_hulls::bounds_of;
use crate::prop_push::{self, Obstacle, Pusher};
use crate::solid_bodies::PLAYER_DRIVE;

/// The time over which a hit's impulse loads a joint, seconds (T09-229, **stand-in**): the
/// original's break test (`docs/re/bouncer-motor-joint-rules.md` 5.3) compares the break force
/// with a body's mass times a vector of the solver's step that is not established; the hit's
/// impulse over one step of 60 per second is that force for a body the hit stops in one step.
/// One bullet (250 kg m/s) loads a joint with 15,000: it takes the ball of `1_1_jungle` (10,000)
/// off its palm, and gravity alone (its 50 kg weigh 490) does not.
pub const JOINT_LOAD_STEP: f32 = 1.0 / 60.0;

/// How far under the top of a box a prop's foot may be to lie on it, metres.
const LIE_UNDER: f32 = 0.15;
/// How far over it.
const LIE_OVER: f32 = 0.3;
/// How far under a prop's box the floor it is pushed over is looked for, metres.
const FLOOR_REACH: f32 = 0.2;

/// The ends that `joints` tie to the world.
fn world_ends<'a>(joints: impl Iterator<Item = &'a super::props_glue::PropJoint>) -> Vec<EntityId> {
    joints
        .filter(|j| !j.motor && (j.a.is_none() || j.b.is_none()))
        .filter_map(|j| j.a.or(j.b))
        .collect()
}

impl GameplayWorld {
    /// Whether `prop` is free to move as a body: it is there and not in the player's hands, has a
    /// mass, and every hull of it is on its body, which no joint, hinge, brace or slider holds.
    pub(super) fn prop_is_free(&self, prop: &PropRuntime) -> bool {
        prop.present()
            && !prop.carried
            && !prop.held_elsewhere
            && prop.mass > 0.0
            && !prop.physics_off
            && prop.slider.is_none()
            && prop.swing().is_none()
            && prop.braces().is_none()
            && !prop.hulls().is_empty()
            && prop.hulls().iter().all(|h| h.body)
            && !self.prop_joints.iter().any(|j| j.ties(prop.entity))
    }

    /// Take the joints `keep` refuses out of the level: each says `Broken` (its macro event,
    /// `docs/re/bouncer-motor-joint-rules.md` section 5), and a prop one of them tied that is
    /// free now falls (T09-229). Returns the props let go.
    pub(super) fn unlink_joints(
        &mut self,
        keep: impl FnMut(&super::props_glue::PropJoint) -> bool,
    ) -> Vec<EntityId> {
        self.release_joints(keep, true)
    }

    /// [`Self::unlink_joints`], with the `Broken` event only when `broken` says the joint gave
    /// way (a script's `Unlink` and `Link` let go without it).
    fn release_joints(
        &mut self,
        mut keep: impl FnMut(&super::props_glue::PropJoint) -> bool,
        broken: bool,
    ) -> Vec<EntityId> {
        let mut gone = Vec::new();
        self.prop_joints.retain(|j| {
            let stays = keep(j);
            if !stays {
                gone.push(*j);
            }
            stays
        });
        if broken {
            let untied = world_ends(gone.iter());
            self.drop_unheld_slabs(&untied);
        }
        let mut freed = Vec::new();
        for joint in gone {
            if let Some(entity) = joint.entity.filter(|_| broken) {
                self.raise_spawner_event("Broken", entity);
            }
            for id in [joint.a, joint.b].into_iter().flatten() {
                if !freed.contains(&id) && self.props.get(&id).is_some_and(|p| self.prop_is_free(p))
                {
                    freed.push(id);
                }
            }
        }
        for &id in &freed {
            if self.props.get(&id).is_some_and(|p| p.loose.is_none()) {
                self.drop_prop(id, Vec3::ZERO);
            }
        }
        freed
    }

    /// `Link` and `Unlink` of a joint entity of the level (T09-535, `bouncer-motor-joint-rules.md`
    /// section 5): `Link(a, b, ..)` ties the two bodies, a prop of the level or the world where an
    /// end is none (or not a prop: a puppet is held by its own legs here), and lets go of what
    /// the joint tied before; `Unlink` lets go. Neither says `Broken`, which only an overload
    /// does. `None` for another action or target.
    pub(super) fn external_joint_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if !matches!(name, "Link" | "Unlink")
            || targets.is_empty()
            || !targets.iter().all(|t| self.external_joints.contains_key(t))
        {
            return None;
        }
        // The props a target holds to the world, before it lets them go or ties them anew.
        let untied = world_ends(
            self.prop_joints
                .iter()
                .filter(|j| j.entity.is_some_and(|e| targets.contains(&e))),
        );
        for &joint in targets {
            self.release_joints(|j| j.entity != Some(joint), false);
            self.tethers.retain(|_, t| t.joint != joint);
            if name == "Unlink" {
                continue;
            }
            self.tether_to_mover(joint, args);
            let end = |i: usize| {
                args.get(i)
                    .and_then(MacroValue::entity)
                    .filter(|e| self.props.contains_key(e))
            };
            let (a, b) = (end(0), end(1));
            if a.is_none() && b.is_none() {
                continue;
            }
            let own = self.external_joints[&joint];
            self.prop_joints.push(super::props_glue::PropJoint {
                a,
                b,
                anchor: own.anchor,
                motor: false,
                entity: Some(joint),
                break_force: own.break_force,
                host: None,
                pullable: true,
                hinge: None,
            });
        }
        self.drop_unheld_slabs(&untied);
        Some(ActionOutcome::Done)
    }

    /// `Link(a, b, ..)` where one end is an animated mover (T09-548): the other end, a prop or a
    /// puppet, goes where the mover goes from now on ([`Self::carry_tethered`]); the balloons
    /// and prisoners of `5_6_skyislands` are tied to the platforms that fly them this way.
    fn tether_to_mover(&mut self, joint: EntityId, args: &[MacroValue]) {
        let ends: Vec<EntityId> = args.iter().take(2).filter_map(MacroValue::entity).collect();
        let Some(&mover) = ends.iter().find(|e| self.movers.contains_key(e)) else {
            return;
        };
        let Ok(live) = self.model.world_transform(mover) else {
            return;
        };
        let at = super::mover_parts::matrix_of(&live);
        for carried in ends.into_iter().filter(|&e| {
            e != mover && (self.props.contains_key(&e) || self.puppets.contains_key(&e))
        }) {
            self.tethers
                .insert(carried, super::props_glue::Tether { mover, at, joint });
        }
    }

    /// Carry what a script's `Link` tied to an animated mover by the mover's motion since the
    /// last tick (T09-548): a prop moves with the props tied to it, a puppet is placed where the
    /// motion takes it, keeping its heading (as a puppet on a mover's part is, T07-061).
    pub(super) fn carry_tethered(&mut self) {
        if self.tethers.is_empty() {
            return;
        }
        let tethers: Vec<_> = self.tethers.iter().map(|(&e, &t)| (e, t)).collect();
        for (carried, tether) in tethers {
            let Ok(live) = self.model.world_transform(tether.mover) else {
                continue;
            };
            let now = super::mover_parts::matrix_of(&live);
            let delta = now * tether.at.inverse();
            if !delta.is_finite() || delta.abs_diff_eq(Mat4::IDENTITY, 1.0e-6) {
                continue;
            }
            if let Some(t) = self.tethers.get_mut(&carried) {
                t.at = now;
            }
            if let Some(from) = self.props.get(&carried).map(|p| p.position) {
                self.shift_tied_props(carried, delta.transform_point3(from) - from);
            } else if let Some(puppet) = self.puppets.get_mut(&carried)
                && puppet.present()
            {
                let to = delta.transform_point3(puppet.position);
                super::place_puppet(&mut self.model, puppet, to, 0.0);
                puppet.ground.carried_to(puppet.position);
            }
        }
    }

    /// Move prop `start` by `by`, and every prop a joint ties to it, and those to them.
    fn shift_tied_props(&mut self, start: EntityId, by: Vec3) {
        let mut moving = vec![start];
        let mut next = 0;
        while let Some(&id) = moving.get(next) {
            next += 1;
            for joint in &self.prop_joints {
                let other = if joint.a == Some(id) {
                    joint.b
                } else if joint.b == Some(id) {
                    joint.a
                } else {
                    None
                };
                if let Some(other) = other
                    && self.props.contains_key(&other)
                    && !moving.contains(&other)
                {
                    moving.push(other);
                }
            }
        }
        for id in moving {
            if let Some(prop) = self.props.get_mut(&id) {
                prop.shift(by);
            }
        }
    }

    /// A hit gave prop `id` `impulse`: the joints tying it whose break force that load beats
    /// ([`JOINT_LOAD_STEP`]) break.
    fn break_joints_by(&mut self, id: EntityId, impulse: Vec3) {
        let load = impulse.length() / JOINT_LOAD_STEP;
        self.unlink_joints(|j| !(j.ties(id) && j.break_force > 0.0 && load > j.break_force));
    }

    /// The model of `host` broke: the joints that hang on it go with it, and what they held falls
    /// (T09-229: the ball on the palm of `1_1_jungle`).
    pub(super) fn unlink_joints_on(&mut self, host: EntityId) {
        if self.prop_joints.iter().any(|j| j.host == Some(host)) {
            self.unlink_joints(|j| j.host != Some(host));
        }
    }

    /// The body of free prop `id`, woken (a sleeping one is made where it stands).
    pub(super) fn wake_prop(&mut self, id: EntityId) -> Option<&mut FreeBody> {
        if !self.props.get(&id).is_some_and(|p| self.prop_is_free(p)) {
            return None;
        }
        let prop = self.props.get_mut(&id)?;
        let body = prop.loose.get_or_insert_with(|| {
            FreeBody::new(prop.position, false).with_own_collider(ColliderId(id.to_u64()))
        });
        Some(body)
    }

    /// Wake every free prop, asleep in the air or not, and say which: how the data-gated census
    /// `prop_rest` asks what the level's props do when something wakes them.
    #[doc(hidden)]
    pub fn wake_free_props(&mut self) -> Vec<EntityId> {
        let free: Vec<EntityId> = self
            .props
            .values()
            .filter(|p| p.present() && self.prop_is_free(p))
            .map(|p| p.entity)
            .collect();
        free.into_iter()
            .filter(|&id| self.wake_prop(id).is_some())
            .collect()
    }

    /// Whether the loose body of prop `id` still moves (the same census).
    #[doc(hidden)]
    #[must_use]
    pub fn prop_is_awake(&self, id: EntityId) -> bool {
        self.props
            .get(&id)
            .and_then(|p| p.loose)
            .is_some_and(|b| b.is_awake())
    }

    /// Wake the free props that lie on one of `boxes` (something under them moved or broke), so that
    /// they fall if nothing holds them now.
    pub(super) fn wake_props_on(&mut self, boxes: &[Aabb]) {
        if boxes.is_empty() {
            return;
        }
        let lying: Vec<EntityId> = self
            .props
            .values()
            .filter(|p| p.loose.is_none_or(|b| !b.is_awake()))
            .filter(|p| {
                bounds_of(p.hulls()).is_some_and(|own| {
                    let c = own.center();
                    boxes.iter().any(|b| {
                        c.x >= b.min.x
                            && c.x <= b.max.x
                            && c.z >= b.min.z
                            && c.z <= b.max.z
                            && own.min.y >= b.max.y - LIE_UNDER
                            && own.min.y <= b.max.y + LIE_OVER
                    })
                })
            })
            .map(|p| p.entity)
            .collect();
        for id in lying {
            if self.wake_prop(id).is_some()
                && let Some(prop) = self.props.get_mut(&id)
            {
                // Loose again: it looks for what is under it before it falls.
                prop.loose = Some(
                    FreeBody::new(prop.position, false).with_own_collider(ColliderId(id.to_u64())),
                );
            }
        }
    }

    /// Give the bodies of the props hit since the last step their impulses (over their masses);
    /// a prop that is not free forgets them. What lay on a prop that starts to move is woken too.
    pub(super) fn apply_prop_pushes(&mut self) {
        let pushed: Vec<(EntityId, Vec3, Vec3)> = self
            .props
            .values_mut()
            .filter(|p| p.push != Vec3::ZERO)
            .map(|p| {
                let twist = std::mem::take(&mut p.twist);
                (p.entity, std::mem::take(&mut p.push), twist)
            })
            .collect();
        let mut moved = Vec::new();
        for (id, impulse, twist) in pushed {
            let Some(mass) = self.props.get(&id).map(|p| p.mass) else {
                continue;
            };
            self.break_joints_by(id, impulse);
            if let Some(body) = self.wake_prop(id) {
                body.kick(impulse / mass);
                self.start_turning(id, impulse, twist);
                moved.extend(self.props.get(&id).and_then(|p| bounds_of(p.hulls())));
            }
        }
        self.wake_props_on(&moved);
    }

    /// The hit that gave the free prop `id` `impulse` and `twist` sets it turning, when it does
    /// (T09-124): a ball always, one that is turning already or off the ground by the twist, one
    /// that lies there only if the hit turns it over ([`prop_push::turns_over`]).
    fn start_turning(&mut self, id: EntityId, impulse: Vec3, twist: Vec3) {
        let gravity = self.gravity;
        let Some(prop) = self.props.get_mut(&id) else {
            return;
        };
        let Some(bounds) = bounds_of(prop.hulls()) else {
            return;
        };
        let half = bounds.half_extents();
        // In the air nothing has to be got over.
        let pull = if prop.tumbling { 0.0 } else { gravity };
        let spin = prop_push::turns_over(half, prop.mass, impulse, twist, pull);
        if let Some(spin) = spin.or_else(|| prop.is_round().then_some(Vec3::ZERO)) {
            prop.tumbling = true;
            prop.spin = (prop.spin + spin).clamp_length_max(super::carry_glue::TURN_SPEED);
        }
    }

    /// The free props near a player on `feet` ([`prop_push::Obstacle`]).
    #[must_use]
    pub fn prop_obstacles(&self, feet: Vec3) -> Vec<Obstacle> {
        self.props
            .values()
            .filter(|p| self.prop_is_free(p))
            .filter_map(|p| {
                let b = bounds_of(p.hulls())?;
                let reach = prop_push::NEAR + b.half_extents().length();
                ((b.center() - feet).length_squared() < reach * reach).then_some(Obstacle {
                    id: p.entity,
                    min: b.min,
                    max: b.max,
                })
            })
            .collect()
    }

    /// The friction coefficient between prop `id` and what is under the middle of its box
    /// (T09-252); the default surface under one with nothing found there.
    fn floor_friction<S: SpatialQuery + ?Sized>(&self, id: EntityId, physics: &S) -> f32 {
        let Some(prop) = self.props.get(&id) else {
            return 0.0;
        };
        let own = prop
            .model_path
            .as_ref()
            .and_then(|p| self.model_surfaces.get(p))
            .copied()
            .unwrap_or_default();
        let filter = QueryFilter {
            exclude: Some(DamageTarget::collider_id(prop)),
            ..solid_filter()
        };
        let floor = bounds_of(prop.hulls())
            .and_then(|b| {
                let ray = Ray::new(b.center(), Vec3::NEG_Y)?;
                physics.raycast(&ray, b.half_extents().y + FLOOR_REACH, &filter)
            })
            .map_or(Surface::DEFAULT, |hit| {
                self.surfaces.met(hit.collider, hit.material)
            });
        own.friction * floor.friction
    }

    /// The walking player pushes prop `id` the way `way` (horizontal, unit) going into it at
    /// `speed` metres per second, for `dt` seconds ([`prop_push::push_kick`]); the floor it lies
    /// on is looked for in `physics`.
    pub fn push_prop<S: SpatialQuery + ?Sized>(
        &mut self,
        id: EntityId,
        way: Vec3,
        speed: f32,
        dt: f32,
        physics: &S,
    ) {
        self.push_prop_by(id, way, (speed, 0.0), (PLAYER_DRIVE, 0.0), dt, physics);
    }

    /// The enemies that something stopped this tick push the free props beside them (T09-939): each with the way it
    /// wanted to go and the way it came, metres per second.
    pub(super) fn shove_props<S: SpatialQuery + ?Sized>(
        &mut self,
        shoves: &[(Vec3, Vec3, Pusher)],
        dt: f32,
        physics: &S,
    ) {
        if shoves.is_empty() {
            return;
        }
        for (wish, came, by) in shoves {
            let props = self.prop_obstacles(by.feet);
            for (id, way, into) in prop_push::pushes_by(*wish, by, &props) {
                self.push_prop_by(
                    id,
                    way,
                    (into, came.dot(way)),
                    (by.drive, by.mass),
                    dt,
                    physics,
                );
            }
        }
    }

    /// [`Self::push_prop`] by legs of `drive` newtons under `weighs` kilograms that came at `came`.
    fn push_prop_by<S: SpatialQuery + ?Sized>(
        &mut self,
        id: EntityId,
        way: Vec3,
        (speed, came): (f32, f32),
        (drive, weighs): (f32, f32),
        dt: f32,
        physics: &S,
    ) {
        let Some((mass, lift)) = self.props.get(&id).map(|p| (p.mass, self.prop_lift(p))) else {
            return;
        };
        let weight = mass * self.gravity * (1.0 - lift).max(0.0);
        let friction = self.floor_friction(id, physics);
        if prop_push::push_kick_by(drive, mass, weight, friction, 0.0, speed, dt) <= 0.0
            && prop_push::bump(weighs, mass, 0.0, came) <= 0.0
        {
            // Too heavy for him: it stays asleep.
            return;
        }
        let Some(body) = self.wake_prop(id) else {
            return;
        };
        let along = body.velocity().dot(way);
        let by = prop_push::push_kick_by(drive, mass, weight, friction, along, speed, dt)
            .max(prop_push::bump(weighs, mass, along, came));
        if by > 0.0 {
            body.kick(way * by);
            if let Some(prop) = self.props.get_mut(&id).filter(|p| p.is_round()) {
                prop.tumbling = true;
            }
            let moved: Vec<Aabb> = self
                .props
                .get(&id)
                .and_then(|p| bounds_of(p.hulls()))
                .into_iter()
                .collect();
            self.wake_props_on(&moved);
        }
    }

    /// How much of `prop`'s weight the water it is in carries, 0 to 1 ([`fluids::lift_in`]).
    pub(super) fn prop_lift(&self, prop: &PropRuntime) -> f32 {
        let Some(b) = bounds_of(prop.hulls()) else {
            return 0.0;
        };
        if self.fluids.is_empty() {
            return 0.0;
        }
        let material = prop
            .model_path
            .as_ref()
            .and_then(|p| self.model_surfaces.get(p))
            .copied()
            .unwrap_or_default();
        self.soak_at(b.min, b.max.y - b.min.y).map_or(0.0, |s| {
            fluids::lift_in(s.density, s.ratio, material.density).min(1.0)
        })
    }

    /// Wake the free props the level put in water, so that they float up or sink as they would
    /// (the original's bodies are not asleep in a fluid). They do not splash for it.
    pub(super) fn wake_props_in_water(&mut self) {
        if self.fluids.is_empty() {
            return;
        }
        let wet: Vec<EntityId> = self
            .props
            .values()
            .filter(|p| p.loose.is_none() && self.prop_is_free(p))
            .filter(|p| {
                bounds_of(p.hulls()).is_some_and(|b| {
                    let size = b.max.y - b.min.y;
                    self.fluid_at(b.min, size)
                        .is_some_and(|c| c.height_ratio(b.min.y, size) > 0.0)
                })
            })
            .map(|p| p.entity)
            .collect();
        for id in wet {
            self.wake_prop(id);
            if let Some(prop) = self.props.get_mut(&id) {
                prop.water_idle = 0.0;
            }
        }
    }
}

#[cfg(test)]
#[path = "entities_push_tests.rs"]
mod tests;
