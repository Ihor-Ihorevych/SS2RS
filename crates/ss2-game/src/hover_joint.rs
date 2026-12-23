//! The spring joint under a hovercraft's body, as its model stores it (roadmap T09-435).
//!
//! The root part of the hover fighter's and the saucer's default mechanism carries a hover joint
//! template: a frame (where the joint is on the model, and its axes), two downward rays and the
//! steepest tilt it still pushes at. Each ray starts on the joint's own front axis at its own
//! **offset** and reaches its own **length** down the joint's down axis. Where a ray meets ground
//! closer than its length, its spring is squeezed by the difference and pushes the body up; a ray
//! that meets nothing pushes nothing. So the craft stands where the spring's push balances
//! gravity (a sag below the rays' length: [`Joint::rest_height`]), and the two rays at their
//! offsets, one ahead of the joint and one behind, tilt it to a slope ([`Joint::incline`]).
//!
//! Sim-safe: no clock, no hash maps.

use ss2_core::math::{Quat, Vec3};
use ss2_meta::{Decoded, Struct, Value};

/// One ray of the joint.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Ray {
    /// Where it starts along the joint's front axis, metres from the joint.
    pub offset: f32,
    /// How far it reaches, metres; also the distance at which its spring is at rest.
    pub length: f32,
}

/// What a model's hover joint says.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Joint {
    /// Where the joint is, in model space.
    pub at: Vec3,
    /// The two rays: the one at the joint's lower front offset first.
    pub rays: [Ray; 2],
    /// How far from level the body may lean before the joint stops pushing, radians.
    pub max_tilt: f32,
    /// The joint's front axis in model space (the rays' offsets lie along it).
    pub front: Vec3,
    /// How hard the body is to pitch: its moment of inertia about the side axis through its
    /// middle, per unit of mass, m^2 ([`crate::hull::inertia_about`], T09-428). `None` when the
    /// mechanism has no shapes.
    #[serde(default)]
    pub inertia: Option<f32>,
    /// The body's centre of mass in model space, the point it pitches and banks about
    /// ([`crate::hull::mass_centre`], T09-796). `None` when the mechanism has no shapes.
    #[serde(default)]
    pub centre: Option<Vec3>,
}

impl Joint {
    /// The joint of the root part of the default mechanism of the model file `bytes` (its own or,
    /// when it names an external `.mch`, that file's: `read` fetches a file by its path). `None`
    /// when the model has no hover joint.
    #[must_use]
    pub fn from_model(bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<Self> {
        let mut joint = Self::from_template_bytes(bytes).or_else(|| {
            Self::from_template_bytes(&crate::hull::external_templates(bytes, read)?)
        })?;
        let shapes = crate::hull::primitives_from_model(bytes, read);
        joint.inertia = crate::hull::inertia_about(&shapes, Vec3::Y.cross(joint.front));
        joint.centre = crate::hull::mass_centre(&shapes);
        Some(joint)
    }

    /// [`Self::from_model`] without the external file.
    #[must_use]
    pub fn from_template_bytes(bytes: &[u8]) -> Option<Self> {
        crate::hull::with_default_template(bytes, |decoded, template, _| {
            let root = template.values.get(2)?.as_struct()?;
            read_joint(decoded, root)
        })
    }

    /// The point of the model the body pitches and banks about: its centre of mass, else (no
    /// shapes) the joint's place. The joint itself pins no point of the body: it holds only its
    /// heading and its bank, and pushes (`docs/re/puppet-vehicle-classes.md`).
    #[must_use]
    pub fn pivot(&self) -> Vec3 {
        self.centre.unwrap_or(self.at)
    }

    /// What to add to the origin of the model turned by `yaw` alone, when it is drawn turned by
    /// `rotation` (heading, pitch and bank) instead, so that [`Self::pivot`] stays where it is.
    #[must_use]
    pub fn shift(&self, yaw: f32, rotation: Quat) -> Vec3 {
        Quat::from_rotation_y(yaw) * self.pivot() - rotation * self.pivot()
    }

    /// The distance from the joint to the floor when the spring holds the craft still against
    /// gravity `gravity` (positive, m/s^2) with spring `spring` (per unit of mass): each ray is
    /// squeezed by `gravity / (rays * spring)` below its length.
    #[must_use]
    pub fn rest_distance(&self, spring: f32, gravity: f32) -> f32 {
        let length = 0.5 * (self.rays[0].length + self.rays[1].length);
        length - gravity.abs() / (2.0 * spring.max(1e-3))
    }

    /// How high the model's origin stands above flat ground at rest.
    #[must_use]
    pub fn rest_height(&self, spring: f32, gravity: f32) -> f32 {
        self.rest_distance(spring, gravity) - self.at.y
    }

    /// Where the two rays start, in the world, for a model whose origin is at `origin` and that
    /// is turned by `yaw` (the model turned about the vertical axis, as it is drawn).
    #[must_use]
    pub fn starts(&self, origin: Vec3, yaw: f32) -> [Vec3; 2] {
        let turn = Quat::from_rotation_y(yaw);
        [0, 1].map(|i| origin + turn * (self.at + self.front * self.rays[i].offset))
    }

    /// The normal of the ground the two rays see, as the craft's pitch follows it: `starts` are
    /// the rays' start points ([`Self::starts`]), `hits` the height of the ground each met (a ray
    /// that met none counts as meeting ground at its full length, its spring unsqueezed); `yaw`
    /// is the model's turn. The zero vector when neither met anything or the rays share a place.
    /// The pitch is held to the joint's steepest tilt. There is no ray to the sides, so the
    /// craft does not roll to the ground.
    #[must_use]
    pub fn incline(&self, yaw: f32, starts: [Vec3; 2], hits: [Option<f32>; 2]) -> Vec3 {
        if hits.iter().all(Option::is_none) {
            return Vec3::ZERO;
        }
        let along = self.rays[0].offset - self.rays[1].offset;
        if along.abs() < 1e-3 {
            return Vec3::ZERO;
        }
        let height = |i: usize| hits[i].unwrap_or(starts[i].y - self.rays[i].length);
        let slope = (height(0) - height(1)) / along;
        let limit = self.max_tilt.clamp(0.0, 1.5).tan();
        let slope = slope.clamp(-limit, limit);
        let front = Quat::from_rotation_y(yaw) * self.front;
        let front = Vec3::new(front.x, 0.0, front.z).normalize_or_zero();
        let normal = (Vec3::Y - front * slope).normalize_or_zero();
        if (normal - Vec3::Y).length_squared() < 1e-8 {
            Vec3::ZERO
        } else {
            normal
        }
    }
}

/// A rotation and a translation, as the model stores them.
fn pose(value: &Value) -> Option<(Quat, Vec3)> {
    let both = value.as_struct()?;
    let floats = |v: &Value| -> Option<Vec<f32>> {
        v.as_struct()?
            .values
            .iter()
            .map(|f| f.as_f64().map(|f| f as f32))
            .collect()
    };
    let q = floats(both.values.first()?)?;
    let t = floats(both.values.get(1)?)?;
    if q.len() != 4 || t.len() != 3 {
        return None;
    }
    let rotation = Quat::from_xyzw(q[0], q[1], q[2], q[3]);
    (rotation.is_finite() && rotation.length_squared() > 0.5)
        .then(|| (rotation.normalize(), Vec3::new(t[0], t[1], t[2])))
}

/// The hover joint of the part `part` (a part is `(name, placement, body, joint, hulls, ...)`).
fn read_joint(decoded: &Decoded, part: &Struct) -> Option<Joint> {
    let joint = decoded.object(part.values.get(3)?.as_ref_id()?)?;
    if decoded.types.type_name(joint.type_id) != Some("CHovercraftJointTemplate") {
        return None;
    }
    let joint = joint.value.as_struct()?;
    let (part_turn, part_at) = pose(part.values.get(1)?)?;
    let (frame_turn, frame_at) = pose(decoded.types.member(joint, "CJointTemplate", "1")?)?;
    // The members after the frame, in the template's order: the first ray's length and offset,
    // the second's, and the steepest tilt in degrees.
    let number = |at: usize| {
        joint
            .values
            .get(at)
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
    };
    let turn = part_turn * frame_turn;
    let ray = |length: usize, offset: usize| {
        Some(Ray {
            offset: number(offset)?,
            length: number(length)?.max(0.0),
        })
    };
    Some(Joint {
        at: part_at + part_turn * frame_at,
        rays: [ray(1, 2)?, ray(3, 4)?],
        max_tilt: number(5)?.to_radians(),
        front: turn * Vec3::Z,
        inertia: None,
        centre: None,
    })
}

#[cfg(test)]
#[path = "hover_joint_tests.rs"]
mod tests;
