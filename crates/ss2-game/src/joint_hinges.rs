//! The joints of a level that are hinges (T09-915): which way their axis points and how far they
//! turn.
//!
//! A joint entity of the level (`CTestJointEntity`) has a template that says what kind of joint
//! it is. The ball template has no numbers; the hinge template (`CHingeJointTemplate`) has a frame
//! (a turn and a move, inside the joint entity's own placement) and two limits in **degrees**. As
//! for the hinges of a prop's mechanism ([`crate::prop_hulls::HingeTemplate`]), the axis is the Y of
//! the frame, here the joint's placement followed by the template's frame. The one hinge the
//! shipped levels hang a body from by its whole self is the swing over the prison pit of
//! `1_6_inside_temple`: its placement turns half a revolution about a slanting axis and its frame a quarter about X, which
//! leaves the axis along X, across the swing's two ropes, as it has to be, and its limits are -30 and
//! 30 degrees.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_meta::Value;
use ss2_sim::wld_records::ParsedWld;

/// A hinge joint of a level.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct JointHinge {
    /// The axis, world, unit.
    pub axis: Vec3,
    /// The lower limit, radians (not above 0 for a joint that the level hangs from its middle).
    pub low: f32,
    /// The upper limit, radians.
    pub high: f32,
}

impl JointHinge {
    /// The hinge of a joint placed with the turn `placement`, whose template has the frame `frame` and the limits
    /// `low` and `high` degrees. `None` when a number is not finite or the limits are the wrong way round.
    #[must_use]
    pub fn new(placement: Quat, frame: Quat, low: f32, high: f32) -> Option<Self> {
        let axis = ((placement.normalize() * frame.normalize()) * Vec3::Y).try_normalize()?;
        (low.is_finite() && high.is_finite() && low <= high).then(|| Self {
            axis,
            low: low.to_radians(),
            high: high.to_radians(),
        })
    }
}

/// A turn and a move as the file stores them (four numbers and three), the turn only.
fn turn_of(pose: &Value) -> Option<Quat> {
    let both = pose.as_struct()?;
    let parts: Vec<f32> = both
        .values
        .first()?
        .as_struct()?
        .values
        .iter()
        .map(|f| f.as_f64().map(|f| f as f32))
        .collect::<Option<_>>()?;
    let [x, y, z, w] = parts[..] else {
        return None;
    };
    let q = Quat::from_xyzw(x, y, z, w);
    (q.is_finite() && q.length_squared() > 0.5).then(|| q.normalize())
}

/// The hinge joints of a world, by the id of their entity ([`ss2_sim::Record::id`]).
#[must_use]
pub fn read(wld: &ParsedWld<'_>) -> BTreeMap<u32, JointHinge> {
    let decoded = &wld.decoded;
    let mut out = BTreeMap::new();
    for properties in decoded.objects.iter().chain(&decoded.extra) {
        if decoded.types.type_name(properties.type_id) != Some("CTestJointProperties") {
            continue;
        }
        let Some(own) = properties.value.as_struct() else {
            continue;
        };
        let member = |owner: &str, name: &str| decoded.types.member(own, owner, name);
        let (Some(entity), Some(template)) = (
            member("CEntityProperties", "2").and_then(Value::as_ref_id),
            member("CTestJointProperties", "5")
                .and_then(Value::as_ref_id)
                .and_then(|id| decoded.object(id)),
        ) else {
            continue;
        };
        if decoded.types.type_name(template.type_id) != Some("CHingeJointTemplate") {
            continue;
        }
        let Some(template) = template.value.as_struct() else {
            continue;
        };
        let number = |name: &str| {
            decoded
                .types
                .member(template, "CHingeJointTemplate", name)
                .and_then(Value::as_f64)
                .map(|v| v as f32)
        };
        let hinge = (|| {
            let placement = turn_of(member("CEntityProperties", "3")?)?;
            let frame = turn_of(decoded.types.member(template, "CJointTemplate", "1")?)?;
            JointHinge::new(placement, frame, number("1")?, number("2")?)
        })();
        if let Some(hinge) = hinge {
            out.insert(entity, hinge);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers of the swing of `1_6_inside_temple`.
    #[test]
    fn the_swings_hinge_turns_about_x_between_30_degrees_each_side() {
        let placement = Quat::from_xyzw(0.707_106_95, 4.371_175e-8, 0.707_106_65, 9.639_53e-8);
        let frame = Quat::from_xyzw(0.706_984_64, 0.0, 0.0, 0.707_228_9);
        let hinge = JointHinge::new(placement, frame, -30.0, 30.0).unwrap();
        assert!(hinge.axis.x.abs() > 0.999, "{:?}", hinge.axis);
        assert!((hinge.high - 30f32.to_radians()).abs() < 1e-6);
        assert!((hinge.low + 30f32.to_radians()).abs() < 1e-6);
        assert!(JointHinge::new(placement, frame, 10.0, -10.0).is_none());
        assert!(JointHinge::new(placement, frame, f32::NAN, 10.0).is_none());
    }
}
