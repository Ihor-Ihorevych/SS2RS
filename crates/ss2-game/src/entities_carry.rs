//! How a prop that the player has had in its hands turns (roadmap T09-176, the keys and the
//! taking itself in [`super::plates_glue`]).
//!
//! **What the original does** (`docs/re/puppet-carry-rides.md` 1.4 and 1.5): the manipulator
//! joint turns a thing lighter than the player's carrying limit with the view, at up to 4π rad/s,
//! keeping the way it was held when taken; a heavier one gets no torque.
//!
//! **Stand-ins, labelled.** The body has no rotation of its own ([`crate::free_body`]): a thing
//! let go, or set turning by a hit (T09-124, [`crate::prop_push`]), that touches something rolls
//! with its speed along it, and lays itself on the nearest of its sides as it comes to rest. A
//! ball rolls as long as it moves and stops as it is turned then.

use std::f32::consts::{PI, TAU};

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::geometry::{Aabb, Ray};
use ss2_physics::query::{ColliderId, QueryFilter, Shape, SpatialQuery};
use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::combat_fx::{PropLanding, Surface};
use crate::free_body::{Motion, solid_filter};
use crate::hull::{PUPPET_LAYER, SKIN};
use crate::prop_body;
use crate::prop_hulls::{PlacedHull, bounds_of};

/// The fastest a prop turns, radians per second.
pub(super) const TURN_SPEED: f32 = 4.0 * PI;
/// Below this speed a tumbling prop that touches something lays itself flat, m/s.
const SETTLE_SPEED: f32 = 3.0;
/// A ball that rises or falls more slowly than this rolls on what is under it, m/s.
const ROLL_CLIMB: f32 = 1.5;
/// A change of velocity, over what gravity gave it in a tick, that says the body met something,
/// m/s.
const TOUCH: f32 = 0.75;

/// The turn of the view that looks along `forward` (heading, then pitch).
fn view_turn(forward: Vec3) -> Quat {
    Quat::from_rotation_y((-forward.x).atan2(-forward.z))
        * Quat::from_rotation_x(forward.y.clamp(-1.0, 1.0).asin())
}

fn turned_towards(from: Quat, to: Quat, most: f32) -> Quat {
    let angle = from.angle_between(to);
    if angle <= most {
        to
    } else {
        from.slerp(to, most / angle)
    }
}

impl GameplayWorld {
    /// Turn the prop `id` to `rotation` about the middle of its hulls. With `on_floor` its lowest
    /// point stays where it is. Nothing is turned when `allowed` refuses the hulls it has and
    /// the ones it would have; whether it was refused is returned.
    fn turn_prop(
        &mut self,
        id: EntityId,
        rotation: Quat,
        on_floor: bool,
        allowed: &dyn Fn(&[PlacedHull], &[PlacedHull]) -> bool,
    ) -> bool {
        let Some(prop) = self.props.get_mut(&id) else {
            return false;
        };
        if rotation.angle_between(prop.rotation) < 1.0e-3 || !rotation.is_finite() {
            return false;
        }
        let Some(Ok(mechanism)) = prop
            .mechanism_key()
            .and_then(|key| self.prop_mechanisms.get(&key))
        else {
            return false;
        };
        let mut hulls: Vec<_> = mechanism
            .hulls
            .iter()
            .map(|h| h.place(prop.position, rotation, prop.stretch))
            .collect();
        let (Some(old), Some(new)) = (bounds_of(prop.hulls()), bounds_of(&hulls)) else {
            return false;
        };
        let mut by = old.center() - new.center();
        if on_floor {
            // Of what is swept: a lying cylinder's ends reach under the capsule it lies by.
            by.y = prop_body::foot(prop.hulls(), old.min.y) - prop_body::foot(&hulls, new.min.y);
        }
        for hull in &mut hulls {
            hull.position += by;
        }
        if !allowed(prop.hulls(), &hulls) {
            return true;
        }
        prop.turn_to(rotation, prop.position + by, hulls);
        self.items_revision += 1;
        false
    }

    /// Turn the carried prop with the view that looks along `forward`.
    pub(super) fn turn_carried(&mut self, id: EntityId, forward: Vec3, dt: f32) {
        let view = view_turn(forward);
        let limit = self.carry_limits().max_carrying_mass;
        let Some(prop) = self.props.get_mut(&id) else {
            return;
        };
        if prop.mass >= limit {
            return;
        }
        let grip = *prop.grip.get_or_insert(view.inverse() * prop.rotation);
        let from = prop.rotation;
        let to = turned_towards(from, view * grip, TURN_SPEED * dt.max(0.0));
        // (The hands sweep nothing, T09-814.)
        self.turn_prop(id, to, false, &|_, _| true);
        // The point it was taken hold of turns with it.
        if let Some(prop) = self.props.get_mut(&id) {
            prop.grab = prop.rotation * from.inverse() * prop.grab;
        }
    }

    /// One tick of the turning of the prop `id`, let go by the player: its velocity was `before`
    /// the tick's step.
    pub(super) fn tumble_prop<S: SpatialQuery + ?Sized>(
        &mut self,
        id: EntityId,
        before: Vec3,
        dt: f32,
        physics: &S,
    ) {
        let filter = QueryFilter {
            exclude: Some(ColliderId(id.to_u64())),
            ..solid_filter()
        };
        // T09-814: a prop does not turn into what it was clear of.
        let allowed = |old: &[PlacedHull], new: &[PlacedHull]| {
            prop_body::clear(physics, new, &filter) || !prop_body::clear(physics, old, &filter)
        };
        let gravity = self.gravity;
        // What the water it is in leaves of its turning (T07-095); its speed the body loses itself.
        let kept = self
            .props
            .get(&id)
            .and_then(|p| bounds_of(p.hulls()))
            .and_then(|b| self.soak_at(b.min, b.max.y - b.min.y))
            .map_or(1.0, |s| crate::fluids::damping_over(s.damping, dt));
        let Some(prop) = self.props.get_mut(&id).filter(|p| p.tumbling) else {
            return;
        };
        let Some(body) = prop.loose else { return };
        let Some(bounds) = bounds_of(prop.hulls()) else {
            return;
        };
        prop.spin *= kept;
        let rotation = prop.rotation;
        let round = prop.is_round();
        let axis = prop_body::rolling_axis(prop.hulls());
        let rest = prop_body::rest_rotation(prop.hulls(), rotation);
        if !body.is_awake() || matches!(body.motion(), Motion::Resting { .. }) {
            prop.tumbling = false;
            prop.spin = Vec3::ZERO;
            self.turn_prop(id, rest, true, &allowed);
            return;
        }
        let now = body.velocity();
        if round && now.y.abs() < ROLL_CLIMB {
            // Near enough to level: it is on the floor, and rolls without slipping.
            let radius = bounds.half_extents().min_element().max(0.05);
            let level = Vec3::new(now.x, 0.0, now.z);
            let mut spin = Vec3::Y.cross(level) / radius;
            if let Some(axis) = axis {
                spin = axis * spin.dot(axis);
            }
            prop.spin = spin.clamp_length_max(TURN_SPEED);
            let to = Quat::from_scaled_axis(prop.spin * dt) * rotation;
            self.turn_prop(id, to.normalize(), true, &allowed);
            return;
        }
        let push = now - (before + Vec3::NEG_Y * gravity * dt);
        let touched = push.length() > TOUCH;
        if touched {
            let normal = push.normalize();
            let along = now - normal * now.dot(normal);
            let radius = bounds.half_extents().min_element().max(0.1);
            prop.spin = (normal.cross(along) / radius).clamp_length_max(TURN_SPEED);
        }
        // Resting contacts cancel gravity a little at a time: a slow body counts as touching.
        let slow = now.length() < SETTLE_SPEED && now.y.abs() < 1.0;
        let to = if slow {
            prop.spin = Vec3::ZERO;
            turned_towards(rotation, rest, TAU * dt)
        } else {
            Quat::from_scaled_axis(prop.spin * dt) * rotation
        };
        // In the air it turns about its middle; on something its lowest point stays.
        if self.turn_prop(id, to.normalize(), touched || slow, &allowed)
            && let Some(prop) = self.props.get_mut(&id)
        {
            prop.spin = Vec3::ZERO;
        }
    }
}

/// The speed above which a touch raises dust, and at which the dust is biggest, m/s
/// (`en_fMinCollisionSpeedFX` and the maximum: 3 and 8 in every retail prop).
const FX_SPEEDS: (f32, f32) = (3.0, 8.0);
/// The least seconds between two dusts of one prop.
const FX_GAP: f32 = 0.1;
/// A man-sized puppet's mass, kilograms (**stand-in**, for a puppet whose model is not read yet:
/// otherwise its mechanism's mass).
const PUPPET_MASS: f32 = 100.0;
/// The bounce of a prop off a puppet: the product of two default surfaces'.
const FOE_BOUNCE: f32 = 0.3;
/// A shove slower than this leaves the puppet where it is, and the fastest one, m/s
/// (**stand-ins**).
const SHOVE: (f32, f32) = (1.5, 10.0);

/// The velocity changes of a prop of `mass` kilograms and a puppet of `other` when they close
/// along `normal` (from the puppet to the prop) at `velocity`; `None` when they part.
fn collide(velocity: Vec3, normal: Vec3, mass: f32, other: f32) -> Option<(Vec3, Vec3)> {
    let closing = -velocity.dot(normal);
    if closing <= 0.0 || mass <= 0.0 || other <= 0.0 {
        return None;
    }
    let impulse = (1.0 + FOE_BOUNCE) * closing * mass * other / (mass + other);
    Some((normal * (impulse / mass), -normal * (impulse / other)))
}

/// How close two props' boxes are to count as touching, metres.
const BUMP_GAP: f32 = 0.1;
/// The least speed a prop goes into another with to push it, m/s.
const BUMP_SPEED: f32 = 0.5;

/// The way from prop `b` to prop `a` (level, unit, along the axis they overlap least on) when `a`,
/// going at `velocity`, runs into the side of `b`; `None` when they do not touch at the side
/// (apart, or one only lies on the other) or `a` goes away from `b`.
fn bump_normal(a: &Aabb, b: &Aabb, velocity: Vec3) -> Option<Vec3> {
    let (wide, near) = (a.expanded(BUMP_GAP), b);
    let apart = |lo: f32, hi: f32, lo2: f32, hi2: f32| hi < lo2 || hi2 < lo;
    if apart(wide.min.x, wide.max.x, near.min.x, near.max.x)
        || apart(wide.min.z, wide.max.z, near.min.z, near.max.z)
    {
        return None;
    }
    // Side by side, not one on the other: the boxes share some height of their own.
    if a.max.y.min(b.max.y) - a.min.y.max(b.min.y) <= 0.05 {
        return None;
    }
    let d = a.center() - b.center();
    let reach = a.half_extents() + b.half_extents();
    let normal = if d.x.abs() / reach.x.max(1.0e-4) >= d.z.abs() / reach.z.max(1.0e-4) {
        Vec3::new(d.x.signum(), 0.0, 0.0)
    } else {
        Vec3::new(0.0, 0.0, d.z.signum())
    };
    (-velocity.dot(normal) > BUMP_SPEED).then_some(normal)
}

impl GameplayWorld {
    /// Take the hard touches of props since the last call.
    pub fn take_prop_landings(&mut self) -> Vec<PropLanding> {
        std::mem::take(&mut self.prop_landings)
    }

    /// Something heavy ran into the walker `id`, which would go at `velocity` for it: it is thrown that way, a
    /// little up, unless that is too slow to move it off its feet.
    pub(super) fn shove(&mut self, id: EntityId, velocity: Vec3) {
        let shove = Vec3::new(velocity.x, 0.0, velocity.z).clamp_length_max(SHOVE.1);
        if shove.length() >= SHOVE.0 {
            let up = Vec3::Y * (shove.length() * 0.3);
            self.launch_puppet(id, shove + up, false);
        }
    }

    /// A prop that flew into the side of another (`flew`: each with where its middle was and how
    /// fast it went before the step) gives it its momentum, as it does a puppet (T09-124: a
    /// crate shoved into a stack of crates moves them). **Stand-in**: the bounce of
    /// [`FOE_BOUNCE`], no turning; the one hit is woken as a free body and what lay on it too.
    pub(super) fn bump_props(&mut self, flew: &[(EntityId, Vec3, Vec3)]) {
        for &(id, _, before) in flew {
            let Some((a, mass)) = self
                .props
                .get(&id)
                .and_then(|p| Some((bounds_of(p.hulls())?, p.mass)))
            else {
                continue;
            };
            let Some((other, normal)) = self
                .props
                .values()
                .filter(|p| p.entity != id && self.prop_is_free(p))
                .find_map(|p| Some((p.entity, bump_normal(&a, &bounds_of(p.hulls())?, before)?)))
            else {
                continue;
            };
            let Some(other_mass) = self.props.get(&other).map(|p| p.mass) else {
                continue;
            };
            let Some((own, their)) = collide(before, normal, mass, other_mass) else {
                continue;
            };
            // T09-814: the boxes round two turned props overlap where their hulls are apart. Only
            // one the step did stop ran into the other: the rest keeps its speed and gets no kick.
            let stopped =
                self.props.get(&id).and_then(|p| p.loose).is_some_and(|b| {
                    (b.velocity() - before).dot(normal) >= -0.5 * before.dot(normal)
                });
            if !stopped {
                continue;
            }
            let Some(prop) = self.props.get_mut(&id) else {
                continue;
            };
            if let Some(body) = prop.loose.as_mut() {
                // It was stopped by the other: what it kept along the way in is what it lost.
                body.kick(own + normal * before.dot(normal));
            }
            if let Some(body) = self.wake_prop(other) {
                body.kick(their);
                let moved: Vec<Aabb> = self
                    .props
                    .get(&other)
                    .and_then(|p| bounds_of(p.hulls()))
                    .into_iter()
                    .collect();
                self.wake_props_on(&moved);
            }
        }
    }

    /// The props that flew this step (each with where its middle was before it and how fast it
    /// went) meet the puppets and raise dust where they struck (T09-299).
    ///
    /// **What the original does.** A prop and a puppet are solid bodies of the physics: a thrown
    /// one bounces off and shoves by momentum. No damage was found for it, so there is none. A
    /// prop touching anything above 3 m/s spawns the `Dust` effect of the material, at most
    /// every 0.1 s, scaled up to 8 m/s. **Stand-ins**: the puppet's mass, its shove (a short
    /// arc), and a ball of the prop's least half extent against the hit volumes.
    pub(super) fn meet_with_props<S: SpatialQuery + ?Sized>(
        &mut self,
        physics: &S,
        flew: &[(EntityId, Vec3, Vec3)],
        dt: f32,
    ) {
        let gravity = self.gravity;
        for &(id, from, before) in flew {
            let Some(prop) = self.props.get_mut(&id) else {
                continue;
            };
            prop.touch_wait = (prop.touch_wait - dt).max(0.0);
            let (Some(bounds), Some(mut body)) = (bounds_of(prop.hulls()), prop.loose) else {
                continue;
            };
            let radius = bounds.half_extents().min_element().max(0.05);
            let size = bounds.half_extents().length() * 2.0;
            let delta = bounds.center() - from;
            let foes = QueryFilter {
                mask: PUPPET_LAYER,
                statics: false,
                ..QueryFilter::default()
            };
            let foe = prop
                .tumbling
                .then(|| physics.shapecast(&Shape::Sphere { radius }, from, delta, &foes))
                .and_then(|cast| cast.ok().flatten())
                .and_then(|hit| {
                    let (own, their) = {
                        let puppet = self
                            .puppets
                            .values()
                            .find(|p| hit.collider == Some(p.collider_id))?;
                        let size = puppet.hull.top / crate::hull::Hull::STAND_IN.top;
                        let other = puppet
                            .mass
                            .unwrap_or(PUPPET_MASS * size.powi(3))
                            .clamp(20.0, 5000.0);
                        collide(body.velocity(), hit.normal, prop.mass, other)?
                    };
                    Some((hit, own, their))
                });
            let (surface, point, normal) = if let Some((hit, own, their)) = foe {
                // Stop where it met the puppet and come off it.
                let at = from + delta.normalize_or_zero() * hit.distance + hit.normal * SKIN;
                body.kick(own);
                prop.loose = Some(body);
                prop.shift(at - bounds.center());
                self.items_revision += 1;
                let Some(puppet) = self
                    .puppets
                    .values()
                    .find(|p| hit.collider == Some(p.collider_id))
                else {
                    continue;
                };
                let (entity, params) = (puppet.entity, puppet.params_path.clone());
                if !self.is_in_flight(entity) {
                    self.shove(entity, their);
                }
                let Some(params) = params else { continue };
                (Surface::Puppet(params), hit.point, hit.normal)
            } else {
                let push = body.velocity() - (before + Vec3::NEG_Y * gravity * dt);
                if push.length() <= TOUCH || before.length() <= FX_SPEEDS.0 {
                    continue;
                }
                let Some(ray) = Ray::new(bounds.center(), -push) else {
                    continue;
                };
                let filter = solid_filter();
                let reach = bounds.half_extents().max_element() + 0.5;
                let Some(hit) = physics
                    .raycast(&ray, reach, &filter)
                    .filter(|h| h.collider.is_none())
                else {
                    continue;
                };
                (Surface::World(hit.material), hit.point, hit.normal)
            };
            let speed = before.length();
            let Some(prop) = self.props.get_mut(&id) else {
                continue;
            };
            if prop.effects_off || speed <= FX_SPEEDS.0 || prop.touch_wait > 0.0 {
                continue;
            }
            prop.touch_wait = FX_GAP;
            let strength = ((speed - FX_SPEEDS.0) / (FX_SPEEDS.1 - FX_SPEEDS.0)).min(1.0);
            self.prop_landings.push(PropLanding {
                surface,
                point,
                normal,
                stretch: (size * 0.05 + 1.0) * strength,
                strength,
            });
        }
    }
}

impl super::props_glue::PropRuntime {
    /// Stand the prop at `position` turned by `rotation`, its collision being `hulls`.
    pub(super) fn turn_to(
        &mut self,
        rotation: Quat,
        position: Vec3,
        hulls: Vec<crate::prop_hulls::PlacedHull>,
    ) {
        self.rotation = rotation;
        self.position = position;
        self.model_transform =
            Mat4::from_scale_rotation_translation(Vec3::splat(self.stretch), rotation, position);
        self.set_placed(hulls);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_thing_turns_no_further_than_it_may() {
        let turned = turned_towards(Quat::IDENTITY, Quat::from_rotation_y(2.0), 0.5);
        assert!((turned.angle_between(Quat::IDENTITY) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn a_stone_bounces_off_a_puppet_and_shoves_it_by_momentum() {
        let velocity = Vec3::new(0.0, 0.0, -20.0);
        let (own, their) = collide(velocity, Vec3::Z, 50.0, 100.0).expect("closing");
        assert!((velocity + own).z > 0.0 || (velocity + own).length() < 20.0);
        assert!(their.z < 0.0);
        assert!((own * 50.0 + their * 100.0).length() < 1e-3);
        assert!(collide(velocity, Vec3::NEG_Z, 50.0, 100.0).is_none());
    }

    #[test]
    fn the_view_s_turn_takes_the_way_ahead_to_where_it_looks() {
        for forward in [Vec3::X, Vec3::new(0.5, 0.5, -0.7).normalize()] {
            assert!((view_turn(forward) * Vec3::NEG_Z - forward).length() < 1e-4);
        }
    }
    #[test]
    fn a_prop_that_runs_into_the_side_of_another_has_a_way_from_it() {
        let a = Aabb::new(Vec3::new(1.05, 0.0, 0.0), Vec3::new(2.05, 1.0, 1.0));
        let b = Aabb::new(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0));
        let n = bump_normal(&a, &b, Vec3::new(-3.0, 0.0, 0.0)).expect("touching");
        assert_eq!(n, Vec3::X);
        assert!(
            bump_normal(&a, &b, Vec3::new(3.0, 0.0, 0.0)).is_none(),
            "going away"
        );
        assert!(
            bump_normal(&a, &b, Vec3::new(-0.2, 0.0, 0.0)).is_none(),
            "too slow"
        );
        let far = Aabb::new(Vec3::new(3.0, 0.0, 0.0), Vec3::new(4.0, 1.0, 1.0));
        assert!(
            bump_normal(&far, &b, Vec3::new(-3.0, 0.0, 0.0)).is_none(),
            "apart"
        );
        let on_top = Aabb::new(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1.0, 2.0, 1.0));
        assert!(
            bump_normal(&on_top, &b, Vec3::new(0.0, 0.0, -3.0)).is_none(),
            "lying on it"
        );
    }

    #[test]
    fn a_heavy_prop_moves_a_light_one_it_runs_into_more_than_itself() {
        let (own, their) =
            collide(Vec3::new(-4.0, 0.0, 0.0), Vec3::X, 100.0, 20.0).expect("closing");
        assert!(their.x < 0.0 && their.x.abs() > own.x.abs());
        assert!((own * 100.0 + their * 20.0).length() < 1e-3);
    }
}
