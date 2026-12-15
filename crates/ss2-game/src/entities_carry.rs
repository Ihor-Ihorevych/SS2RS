//! How a prop that the player has had in its hands turns (roadmap T09-176, the keys and the
//! taking itself in [`super::plates_glue`]).
//!
//! **What the original does** (`docs/re/puppet-carry-rides.md` 1.4 and 1.5): the manipulator
//! joint turns a thing lighter than the player's carrying limit with the view, at up to 4π rad/s,
//! keeping the way it was held when taken; a heavier one gets no torque.
//!
//! **Stand-ins, labelled.** The body has no rotation of its own ([`crate::free_body`]): a thing
//! let go that touches something rolls with its speed along it, and lays itself on the nearest of
//! its sides as it comes to rest.

use std::f32::consts::{PI, TAU};

use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::geometry::Ray;
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};
use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::combat_fx::{PropLanding, Surface};
use crate::free_body::{Motion, solid_filter};
use crate::hull::{PUPPET_LAYER, SKIN};
use crate::prop_hulls::bounds_of;
use crate::weights::ObjectManipulation;

/// The fastest a prop turns, radians per second.
pub(super) const TURN_SPEED: f32 = 4.0 * PI;
/// Below this speed a tumbling prop that touches something lays itself flat, m/s.
const SETTLE_SPEED: f32 = 3.0;
/// A change of velocity, over what gravity gave it in a tick, that says the body met something,
/// m/s.
const TOUCH: f32 = 0.75;

/// The turn of the view that looks along `forward` (heading, then pitch).
fn view_turn(forward: Vec3) -> Quat {
    Quat::from_rotation_y((-forward.x).atan2(-forward.z))
        * Quat::from_rotation_x(forward.y.clamp(-1.0, 1.0).asin())
}

/// The turn that lays the side of `rotation` that is nearest to level flat.
fn flattened(rotation: Quat) -> Quat {
    let up = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .flat_map(|a| [rotation * a, rotation * -a])
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap_or(Vec3::Y);
    (Quat::from_rotation_arc(up.normalize(), Vec3::Y) * rotation).normalize()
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
    /// point stays where it is.
    fn turn_prop(&mut self, id: EntityId, rotation: Quat, on_floor: bool) {
        let Some(prop) = self.props.get_mut(&id) else {
            return;
        };
        if rotation.angle_between(prop.rotation) < 1.0e-3 || !rotation.is_finite() {
            return;
        }
        let Some(Ok(mechanism)) = prop
            .model_path
            .clone()
            .and_then(|m| self.prop_mechanisms.get(&(m, prop.mechanism.clone())))
        else {
            return;
        };
        let mut hulls: Vec<_> = mechanism
            .hulls
            .iter()
            .map(|h| h.place(prop.position, rotation, prop.stretch))
            .collect();
        let (Some(old), Some(new)) = (bounds_of(prop.hulls()), bounds_of(&hulls)) else {
            return;
        };
        let mut by = old.center() - new.center();
        if on_floor {
            by.y = old.min.y - new.min.y;
        }
        for hull in &mut hulls {
            hull.position += by;
        }
        prop.turn_to(rotation, prop.position + by, hulls);
        self.items_revision += 1;
    }

    /// Turn the carried prop with the view that looks along `forward`.
    pub(super) fn turn_carried(&mut self, id: EntityId, forward: Vec3, dt: f32) {
        let view = view_turn(forward);
        let Some(prop) = self.props.get_mut(&id) else {
            return;
        };
        if prop.mass >= ObjectManipulation::PLAYER.max_carrying_mass {
            return;
        }
        let grip = *prop.grip.get_or_insert(view.inverse() * prop.rotation);
        let to = turned_towards(prop.rotation, view * grip, TURN_SPEED * dt.max(0.0));
        self.turn_prop(id, to, false);
    }

    /// One tick of the turning of the prop `id`, let go by the player: its velocity was `before`
    /// the tick's step.
    pub(super) fn tumble_prop(&mut self, id: EntityId, before: Vec3, dt: f32) {
        let gravity = self.gravity;
        let Some(prop) = self.props.get_mut(&id).filter(|p| p.tumbling) else {
            return;
        };
        let Some(body) = prop.loose else { return };
        let Some(bounds) = bounds_of(prop.hulls()) else {
            return;
        };
        let rotation = prop.rotation;
        if !body.is_awake() || matches!(body.motion(), Motion::Resting { .. }) {
            prop.tumbling = false;
            prop.spin = Vec3::ZERO;
            self.turn_prop(id, flattened(rotation), true);
            return;
        }
        let now = body.velocity();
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
            turned_towards(rotation, flattened(rotation), TAU * dt)
        } else {
            Quat::from_scaled_axis(prop.spin * dt) * rotation
        };
        self.turn_prop(id, to.normalize(), true);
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

impl GameplayWorld {
    /// Take the hard touches of props since the last call.
    pub fn take_prop_landings(&mut self) -> Vec<PropLanding> {
        std::mem::take(&mut self.prop_landings)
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
                let shove = Vec3::new(their.x, 0.0, their.z).clamp_length_max(SHOVE.1);
                if shove.length() >= SHOVE.0 && !self.is_in_flight(entity) {
                    let up = Vec3::Y * (shove.length() * 0.3);
                    self.launch_puppet(entity, shove + up, false);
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
            if speed <= FX_SPEEDS.0 || prop.touch_wait > 0.0 {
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
    fn a_thing_lays_itself_on_its_nearest_side() {
        let tilted = Quat::from_rotation_z(0.3) * Quat::from_rotation_y(1.0);
        let flat = flattened(tilted);
        assert!((flat * Vec3::Y).dot(Vec3::Y) > 0.999);
        assert!(flat.angle_between(tilted) < 0.31);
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
}
