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
use ss2_sim::EntityId;

use super::GameplayWorld;
use crate::free_body::Motion;
use crate::prop_hulls::bounds_of;
use crate::weights::ObjectManipulation;

/// The fastest a prop turns, radians per second.
const TURN_SPEED: f32 = 4.0 * PI;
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
    fn the_view_s_turn_takes_the_way_ahead_to_where_it_looks() {
        for forward in [Vec3::X, Vec3::new(0.5, 0.5, -0.7).normalize()] {
            assert!((view_turn(forward) * Vec3::NEG_Z - forward).length() < 1e-4);
        }
    }
}
