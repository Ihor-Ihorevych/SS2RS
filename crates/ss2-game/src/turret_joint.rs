//! How far a turret's gun may tilt, read from its model's mechanism (roadmap T09-245).
//!
//! The original's turret hangs its gun on joints of the model's default mechanism template and
//! limits the up-down one (the instance members `tpe_fUpJointLimitEul` and `tpe_fDnJointLimitEul`
//! are only where the turret's step stores what the joint says: the placed values are 0). The
//! cannon turns on two hinges (`GunLR` and `GunUD`, the second tilts); the other turrets' `Gun`
//! hangs on one wheel joint whose second pair of limits is the tilt. Both pairs are degrees,
//! lowest first, and read here as the way the gun looks: positive up.
//!
//! The retail turrets, for the record: the machine gun -30 to 30, its CTF variant -5 to 30, the
//! plasma and the automatic turrets -15 to 15, the cannon -5 to 20.
//!
//! **Chosen:** the sign (positive is up) was not checked against a turret turned in the original;
//! the model of the cannon turns its hinge about a side axis, so a reading of the joint
//! alone leaves it open.

use ss2_meta::{Container, Decoded, Value};

/// The parts whose joint tilts the gun, the first the model has (the same names as the bones,
/// [`crate::rides::GUN_BONES`]).
const TILT_PARTS: [&str; 2] = ["GunUD", "Gun"];

/// How deep the tree of parts is followed.
const MAX_DEPTH: usize = 16;

fn member<'v>(d: &Decoded, value: &'v Value, owner: &str, name: &str) -> Option<&'v Value> {
    d.types.member(value.as_struct()?, owner, name)
}

fn degrees(
    d: &Decoded,
    joint: &Value,
    owner: &str,
    (low, high): (&str, &str),
) -> Option<(f32, f32)> {
    let read = |name: &str| {
        member(d, joint, owner, name)
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
    };
    let (low, high) = (read(low)?, read(high)?);
    (low <= high).then_some((low.to_radians(), high.to_radians()))
}

/// The limits of the joint `part` hangs on, radians, lowest first, when it is a tilting one.
fn joint_limits(d: &Decoded, part: &Value) -> Option<(f32, f32)> {
    let id = member(d, part, "CMechanismPartTemplate", "4")?.as_ref_id()?;
    let object = d.object(id)?;
    match d.types.type_name(object.type_id)? {
        "CHingeJointTemplate" => degrees(d, &object.value, "CHingeJointTemplate", ("1", "2")),
        "CWheelJointTemplate" => degrees(d, &object.value, "CWheelJointTemplate", ("3", "4")),
        _ => None,
    }
}

/// The part called `name` below `part` (or `part` itself) and its joint's limits.
fn find(
    c: &Container<'_>,
    d: &Decoded,
    part: &Value,
    name: &str,
    depth: usize,
) -> Option<(f32, f32)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let named = matches!(member(d, part, "CMechanismPartTemplate", "1"),
        Some(Value::Ident(i)) if c.ident(*i).is_some_and(|n| n.eq_ignore_ascii_case(name)));
    if named && let Some(limits) = joint_limits(d, part) {
        return Some(limits);
    }
    let Some(Value::List(children)) = member(d, part, "CMechanismPartTemplate", "6") else {
        return None;
    };
    children
        .iter()
        .find_map(|child| find(c, d, child, name, depth + 1))
}

/// How far the gun of a turret model may tilt: down and up, radians (down negative), from the
/// model file's default mechanism template; `None` when the model has no such joint (a model
/// that is not a turret's, or whose joint is not one of the two kinds above).
#[must_use]
pub fn pitch_limits(mdl: &[u8]) -> Option<(f32, f32)> {
    let c = Container::parse(mdl).ok()?;
    if c.header.format_version != 8 {
        return None;
    }
    let d = c.decode_objects().ok()?;
    let holder = d
        .objects
        .iter()
        .find(|o| d.types.type_name(o.type_id) == Some("CMechanismTemplateHolder"))?;
    let Value::List(templates) = member(&d, &holder.value, "CMechanismTemplateHolder", "1")? else {
        return None;
    };
    let templates: Vec<&Value> = templates
        .iter()
        .filter_map(Value::as_ref_id)
        .filter_map(|id| d.object(id))
        .map(|o| &o.value)
        .collect();
    let chosen = templates
        .iter()
        .find(|t| {
            matches!(member(&d, t, "CMechanismTemplate", "1"),
                Some(Value::Ident(i)) if c.ident(*i) == Some("Default"))
        })
        .or_else(|| templates.first())?;
    let root = member(&d, chosen, "CMechanismTemplate", "3")?;
    TILT_PARTS
        .iter()
        .find_map(|name| find(&c, &d, root, name, 0))
}
