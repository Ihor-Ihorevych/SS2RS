//! The moving-animation scheme (`.mas`, or the one in a model's custom data): which animation a
//! character shows for its pose, moving direction and speed (`docs/re/puppet-moving-anim.md`).
//!
//! The "all" animations, the upper-body overrides (the second list: the arms and the chest for a
//! held weapon, over whatever the legs play) and the pose transitions are read.

use ss2_core::Result;
use ss2_meta::{Container, Decoded, ObjectRef, Struct, Value};

use crate::{MAX_DEPTH, RawModelCustom, SchemeRef, bad, decode, ident, root_id, scheme_ref};

/// A selector value that matches anything (the shield selector's is -1).
pub const MOVING_ANY: i32 = -2;

/// One "all" animation of a scheme: what to play and when.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MovingAnimation {
    /// The animation identifier: a clip, or a term of the model's animation scheme.
    pub animation: String,
    /// The identifier is a term to resolve through the animation scheme.
    pub term: bool,
    /// The speed over the ground the clip is made for, metres per second; not above 0 for none.
    pub nominal: f32,
    /// Play the clip backwards.
    pub reverse: bool,
    /// `MovingAnimationPose`.
    pub pose: i32,
    /// `MovingAnimationDirection`.
    pub direction: i32,
    /// `MovingAnimationSpeed`.
    pub speed: i32,
    /// The tools the character has to hold (`<Any>` for any one).
    pub tools: Vec<String>,
    /// `MovingAnimationReadiness`.
    pub readiness: i32,
    /// `CharacterShieldStatus`.
    pub shield: i32,
    /// `CharacterEmotion`.
    pub emotion: i32,
    /// `ama_bDisableBodyOverride`: no upper-body override is laid over this animation.
    pub no_body: bool,
}

/// One upper-body override of a scheme (`CBodyMovingAnimation`): what the arms and the chest play
/// over the "all" animation for the tools held.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct BodyOverride {
    /// The animation identifier (a clip of the model).
    pub animation: String,
    /// The tools the character has to hold (`<Any>` for any one).
    pub tools: Vec<String>,
    /// `MovingAnimationPose`.
    pub pose: i32,
    /// `MovingAnimationReadiness`.
    pub readiness: i32,
    /// `CharacterShieldStatus`.
    pub shield: i32,
    /// `CharacterEmotion`.
    pub emotion: i32,
}

/// One pose transition: what to play on the way from one pose into another.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PoseTransition {
    /// The animation identifier.
    pub animation: String,
    /// Play the clip backwards.
    pub reverse: bool,
    /// The pose it starts from.
    pub from: i32,
    /// The pose it ends in.
    pub to: i32,
    /// `MovingAnimationDirection`.
    pub direction: i32,
    /// `MovingAnimationSpeed`.
    pub speed: i32,
    /// The tools the character has to hold.
    pub tools: Vec<String>,
    /// `MovingAnimationReadiness`.
    pub readiness: i32,
    /// `CharacterShieldStatus`.
    pub shield: i32,
    /// `CharacterEmotion`.
    pub emotion: i32,
}

/// A moving-animation scheme.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct MovingAnimationScheme {
    /// The "all" animations in file order.
    pub animations: Vec<MovingAnimation>,
    /// The upper-body overrides in file order.
    pub bodies: Vec<BodyOverride>,
    /// The pose transitions in file order.
    pub transitions: Vec<PoseTransition>,
    /// The scheme searched after this one.
    pub base: SchemeRef<MovingAnimationScheme>,
}

impl MovingAnimationScheme {
    /// Read a `.mas` file.
    ///
    /// # Errors
    /// [`ss2_core::Error::Invalid`] naming what is wrong.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ss2_meta::read_file(bytes, Self::read_bytes)
    }

    fn read_bytes(bytes: &[u8]) -> Result<Self> {
        let (container, decoded) = decode(bytes)?;
        let root = root_id(&decoded, "CMovingAnimationScheme")?;
        Self::from_object(&container, &decoded, root, 0)
    }

    /// The moving-animation scheme in a model's custom data (`.mdl` bytes): none, an external
    /// `.mas`, or the scheme itself.
    ///
    /// # Errors
    /// [`ss2_core::Error::Invalid`] for a file that is not a format-8 `.mdl` or whose scheme does
    /// not decode.
    pub fn of_model(bytes: &[u8]) -> Result<SchemeRef<Self>> {
        let (container, decoded) = decode(bytes)?;
        let root = root_id(&decoded, "CModelConfiguration")?;
        let model: RawModelCustom = decoded.typed(root)?;
        let Some(custom) = model.custom.0 else {
            return Ok(SchemeRef::None);
        };
        let custom = object(&decoded, custom)?;
        let Some(&Value::Ref(moving)) = decoded.types.member(custom, "CSamCustomModelData", "4")
        else {
            return Ok(SchemeRef::None);
        };
        scheme_ref(&container, &decoded, ObjectRef(moving), |c, d, id| {
            Self::from_object(c, d, id, 0)
        })
    }

    fn from_object(c: &Container<'_>, d: &Decoded, id: u32, depth: usize) -> Result<Self> {
        if depth > MAX_DEPTH {
            return Err(bad("base schemes are nested too deeply"));
        }
        let scheme = object(d, id)?;
        let member = |name: &str| {
            d.types
                .member(scheme, "CMovingAnimationScheme", name)
                .ok_or_else(|| bad(format!("a moving scheme has no member {name}")))
        };
        // Both lists are read by position: one class has two members with the same name.
        let animations = records(member("1")?, 11)?
            .into_iter()
            .map(|v| {
                Ok(MovingAnimation {
                    animation: name(c, &v[0])?,
                    term: number(&v[1])? != 0,
                    nominal: float(&v[2])?,
                    reverse: number(&v[3])? != 0,
                    pose: number(&v[4])?,
                    direction: number(&v[5])?,
                    speed: number(&v[6])?,
                    tools: names(c, &v[7])?,
                    readiness: number(&v[8])?,
                    shield: number(&v[9])?,
                    emotion: number(&v[10])?,
                    no_body: v.get(11).map(number).transpose()?.is_some_and(|x| x != 0),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // A scheme written without the second list (a test's) has no overrides.
        let bodies = match member("2")? {
            list @ Value::List(_) => records(list, 6)?
                .into_iter()
                .map(|v| {
                    Ok(BodyOverride {
                        animation: name(c, &v[0])?,
                        tools: names(c, &v[1])?,
                        pose: number(&v[2])?,
                        readiness: number(&v[3])?,
                        shield: number(&v[4])?,
                        emotion: number(&v[5])?,
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            _ => Vec::new(),
        };
        let transitions = records(member("3")?, 10)?
            .into_iter()
            .map(|v| {
                Ok(PoseTransition {
                    animation: name(c, &v[0])?,
                    reverse: number(&v[1])? != 0,
                    from: number(&v[2])?,
                    to: number(&v[3])?,
                    direction: number(&v[4])?,
                    speed: number(&v[5])?,
                    tools: names(c, &v[6])?,
                    readiness: number(&v[7])?,
                    shield: number(&v[8])?,
                    emotion: number(&v[9])?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let base = match member("4")? {
            &Value::Ref(base) => scheme_ref(c, d, ObjectRef(base), |c, d, id| {
                Self::from_object(c, d, id, depth + 1)
            })?,
            _ => return Err(bad("a moving scheme's base is not a reference")),
        };
        Ok(Self {
            animations,
            bodies,
            transitions,
            base,
        })
    }
}

fn object(d: &Decoded, id: u32) -> Result<&Struct> {
    match d.object(id).map(|o| &o.value) {
        Some(Value::Struct(s)) => Ok(s),
        _ => Err(bad(format!("object {id} is not a class instance"))),
    }
}

/// The member values of every record of a list, each with at least `least` members.
fn records(list: &Value, least: usize) -> Result<Vec<&[Value]>> {
    let Value::List(items) = list else {
        return Err(bad("a moving scheme's list is not an array"));
    };
    items
        .iter()
        .map(|item| match item {
            Value::Struct(s) if s.values.len() >= least => Ok(s.values.as_slice()),
            _ => Err(bad("a moving animation record is too short")),
        })
        .collect()
}

/// A flag, an integer or an enumeration as a signed 32-bit number.
fn number(v: &Value) -> Result<i32> {
    match *v {
        Value::U8(x) => Ok(i32::from(x)),
        Value::U32(x) => Ok(x as i32),
        Value::I32(x) => Ok(x),
        Value::Enum { value, .. } => Ok(value as i32),
        _ => Err(bad("a moving animation selector is not a number")),
    }
}

fn float(v: &Value) -> Result<f32> {
    match *v {
        Value::F32(x) => Ok(x),
        _ => Err(bad("a moving animation speed is not a float")),
    }
}

fn name(c: &Container<'_>, v: &Value) -> Result<String> {
    match *v {
        Value::Ident(id) => ident(c, id),
        _ => Err(bad("an animation name is not an identifier")),
    }
}

/// The tool identifiers of a record, the empty ones left out.
fn names(c: &Container<'_>, v: &Value) -> Result<Vec<String>> {
    let Value::List(items) = v else {
        return Err(bad("a tool list is not an array"));
    };
    let all = items
        .iter()
        .map(|i| name(c, i))
        .collect::<Result<Vec<_>>>()?;
    Ok(all.into_iter().filter(|n| !n.is_empty()).collect())
}

#[cfg(test)]
mod tests {
    use ss2_testkit::fixtures::ctsemeta::{MetaBuilder, ObjectBytes, TypeBlock};

    use super::*;

    /// A scheme with one "all" animation (needing a tool) and one transition, base external.
    fn scheme_file() -> Vec<u8> {
        scheme_file_with(false)
    }

    /// [`scheme_file`], with `bodies`: the retail layout, whose "all" records end with the
    /// "no body override" flag (set) and whose second list holds one upper-body override.
    fn scheme_file_with(bodies: bool) -> Vec<u8> {
        let mut b = MetaBuilder::new();
        let base = b.file_ref("Content/Test/Models/Base.mas", 0);
        b.external_type(102, "CMovingAnimationScheme");
        b.type_block(TypeBlock::primitive(0, "SLONG", 4, 4));
        b.type_block(TypeBlock::primitive(1, "FLOAT", 4, 4));
        b.type_block(TypeBlock::primitive(2, "IDENT", 4, 4));
        b.type_block(TypeBlock::enumeration(3, "Selector", 4));
        b.type_block(TypeBlock::short(4, "CStaticArray<IDENT>", 0, 6, 2));
        let mut all: Vec<(&str, u32)> = vec![
            ("1", 2),
            ("9", 0),
            ("7", 1),
            ("11", 0),
            ("2", 3),
            ("3", 3),
            ("4", 3),
            ("10", 4),
            ("6", 3),
            ("7", 3),
            ("8", 3),
        ];
        if bodies {
            all.push(("ama_bDisableBodyOverride", 0));
            let body: Vec<(&str, u32)> =
                vec![("1", 2), ("7", 4), ("3", 3), ("4", 3), ("5", 3), ("6", 3)];
            b.type_block(TypeBlock::class(
                14,
                "CBodyMovingAnimation",
                1,
                5,
                None,
                &body,
            ));
            b.type_block(TypeBlock::short(
                15,
                "CStaticArray<CBodyMovingAnimation>",
                0,
                6,
                14,
            ));
        }
        b.type_block(TypeBlock::class(5, "CAllMovingAnimation", 1, 5, None, &all));
        b.type_block(TypeBlock::short(
            6,
            "CStaticArray<CAllMovingAnimation>",
            0,
            6,
            5,
        ));
        let pose: Vec<(&str, u32)> = vec![
            ("1", 2),
            ("11", 0),
            ("2", 3),
            ("3", 3),
            ("4", 3),
            ("5", 3),
            ("10", 4),
            ("7", 3),
            ("8", 3),
            ("9", 3),
        ];
        b.type_block(TypeBlock::class(
            7,
            "CPoseTransitionAnimation",
            1,
            5,
            None,
            &pose,
        ));
        b.type_block(TypeBlock::short(
            8,
            "CStaticArray<CPoseTransitionAnimation>",
            0,
            6,
            7,
        ));
        b.type_block(TypeBlock::pointer(9, "CMovingAnimationScheme*", 10));
        b.type_block(TypeBlock::class(
            10,
            "CMovingAnimationScheme",
            1,
            5,
            None,
            &[
                ("1", 6),
                ("2", if bodies { 15 } else { 0 }),
                ("3", 8),
                ("4", 9),
            ],
        ));
        let strafe = b.identifier("StrafeLeft");
        let down = b.identifier("Knockdown");
        let club = b.identifier("Club");
        let arms = b.identifier("Body_Club");
        b.external_object(12, base, 1, 102);
        let any = MOVING_ANY as u32;
        let mut bytes = ObjectBytes::new()
            .array_header(b"STAR", 1)
            .u32(strafe)
            .i32(0)
            .f32(4.5)
            .i32(1)
            .u32(0)
            .u32(2)
            .u32(0)
            .array_header(b"STAR", 1)
            .u32(club)
            .u32(any)
            .u32(u32::MAX)
            .u32(1);
        bytes = if bodies {
            bytes
                .i32(1)
                .array_header(b"STAR", 1)
                .u32(arms)
                .array_header(b"STAR", 1)
                .u32(club)
                .u32(3)
                .u32(any)
                .u32(u32::MAX)
                .u32(any)
        } else {
            bytes.i32(0)
        };
        b.object(
            0,
            10,
            bytes
                .array_header(b"STAR", 1)
                .u32(down)
                .i32(0)
                .u32(any)
                .u32(7)
                .u32(1)
                .u32(any)
                .array_header(b"STAR", 0)
                .u32(any)
                .u32(u32::MAX)
                .u32(any)
                .object_ref(Some(12))
                .finish(),
        );
        b.build().unwrap()
    }

    #[test]
    fn reads_the_animations_the_transitions_and_the_base() {
        let s = MovingAnimationScheme::from_bytes(&scheme_file()).unwrap();
        let a = &s.animations[0];
        assert_eq!(a.animation, "StrafeLeft");
        assert_eq!((a.term, a.reverse, a.nominal), (false, true, 4.5));
        assert_eq!((a.pose, a.direction, a.speed), (0, 2, 0));
        assert_eq!(a.tools, ["Club"]);
        assert_eq!((a.readiness, a.shield, a.emotion), (-2, -1, 1));
        let t = &s.transitions[0];
        assert_eq!(t.animation, "Knockdown");
        assert_eq!((t.from, t.to, t.direction, t.speed), (-2, 7, 1, -2));
        assert!(t.tools.is_empty());
        assert_eq!(
            s.base,
            SchemeRef::External("Content/Test/Models/Base.mas".into())
        );
        assert!(!a.no_body);
        assert!(s.bodies.is_empty());
    }

    #[test]
    fn reads_the_upper_body_overrides_and_their_switch() {
        let s = MovingAnimationScheme::from_bytes(&scheme_file_with(true)).unwrap();
        assert!(s.animations[0].no_body);
        assert_eq!(s.animations[0].tools, ["Club"]);
        let body = &s.bodies[0];
        assert_eq!(body.animation, "Body_Club");
        assert_eq!(body.tools, ["Club"]);
        assert_eq!(
            (body.pose, body.readiness, body.shield, body.emotion),
            (3, MOVING_ANY, -1, MOVING_ANY)
        );
        assert_eq!(s.transitions[0].animation, "Knockdown");
    }
}
