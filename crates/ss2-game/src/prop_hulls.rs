//! A prop's hulls (T09-145): what a placed crate, barrel or platform collides with.
//!
//! **What the original does.** When a level starts, a prop makes its mechanism anew from the
//! template of its model that its record names (`en_idMechanismName`: `Default` in nearly all):
//! a tree of parts, each static or carried by a body, each with primitive hulls (sphere, box,
//! capsule, cylinder; full sizes, `docs/re/wld-geometry.md`). The prop's stretch scales the
//! placements of the parts and of the hulls and the hulls' sizes. A part that has the name of a
//! bone of the model is then moved to where that bone is, in the first frame of the prop's "appear
//! pose animation" if its record names one (the dead skeleton's `Pose01`), else at rest (T09-154).
//! Read in the decompiled engine and game code, and checked against the data: the mechanisms stored
//! in the retail worlds carry the hulls this module computes
//! (`crates/ss2-game/tests/prop_hulls.rs`). A model without the named template gets no mechanism,
//! so such a prop collides with nothing.
//!
//! **What this module is.** [`PropMechanism::read`] reads that template out of a `.mdl` (or the
//! `.mch` it names, the way [`crate::hull::Hull::from_model`] does for a puppet), keeping every
//! hull where it is and how it is turned; [`TemplateHull::place`] puts one at a prop's live
//! placement and stretch as a [`PlacedHull`], whose [`PlacedHull::shape`] is the moving collider.
//!
//! **Stand-ins, labelled.** There is no rigid-body solver: a prop's hulls move together, as one
//! free body ([`crate::free_body`]), never part against part.

use ss2_core::math::{Mat4, Quat, Vec2, Vec3};
use ss2_meta::{Container, Decoded, Struct, Value};
use ss2_physics::geometry::Aabb;
use ss2_physics::query::Shape;

use crate::free_body::Surface;

/// The mechanism a prop whose record names none uses.
pub const DEFAULT_MECHANISM: &str = "Default";

/// A turned shape within this cosine of the world's axes is given as the upright shape.
const ALIGNED: f32 = 0.999_99;
/// The deepest a tree of parts is followed.
const DEPTH: usize = 16;

/// A primitive hull's kind and size (metres, at stretch 1).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum HullKind {
    /// A ball.
    Sphere {
        /// Its radius.
        radius: f32,
    },
    /// A box.
    Box {
        /// Half its size along its own axes.
        half: Vec3,
    },
    /// A capsule along its own Y axis.
    Capsule {
        /// Half its whole length, caps included.
        half_length: f32,
        /// Its radius.
        radius: f32,
    },
    /// A cylinder along its own Y axis.
    Cylinder {
        /// Half its length.
        half_length: f32,
        /// Its radius.
        radius: f32,
    },
}

impl HullKind {
    /// The shape with its sizes along its own X, Y and Z multiplied by `k`.
    fn stretched(self, k: Vec3) -> Self {
        let round = k.x.max(k.z);
        match self {
            Self::Sphere { radius } => Self::Sphere {
                radius: radius * k.max_element(),
            },
            Self::Box { half } => Self::Box { half: half * k },
            Self::Capsule {
                half_length,
                radius,
            } => Self::Capsule {
                half_length: half_length * k.y,
                radius: radius * round,
            },
            Self::Cylinder {
                half_length,
                radius,
            } => Self::Cylinder {
                half_length: half_length * k.y,
                radius: radius * round,
            },
        }
    }
}

/// One hull of a mechanism template, in the model's space.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TemplateHull {
    /// Its kind and size.
    pub kind: HullKind,
    /// Its centre.
    pub position: Vec3,
    /// How it is turned.
    pub rotation: Quat,
    /// The name of its part (the bone the part moves).
    pub part: String,
    /// Its part has a body: the original can move it. A part without one is fixed.
    pub body: bool,
    /// Its part hangs on the template's hinge ([`PropMechanism::hinge`]), or on a part that does.
    pub hinged: bool,
}

/// The hinge of a template: a body that turns about one axis against its fixed parent part.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HingeTemplate {
    /// The name of the part on the hinge.
    pub part: String,
    /// A point of the axis, model space.
    pub pivot: Vec3,
    /// The axis, model space (the joint frame's Y).
    pub axis: Vec3,
    /// The limits of the angle, radians.
    pub min: f32,
    /// See [`Self::min`].
    pub max: f32,
}

/// The slider joint of a template whose root part is a body: it moves along one line only (a
/// weight plate, [`crate::weights`]).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SliderTemplate {
    /// The line, model space (the joint frame's X).
    pub axis: Vec3,
    /// How far it can go along it from where the template has it, metres (zero or less).
    pub min: f32,
    /// See [`Self::min`] (zero or more).
    pub max: f32,
}

/// A mechanism template's hulls (module docs).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PropMechanism {
    /// Every primitive hull of every part.
    pub hulls: Vec<TemplateHull>,
    /// The hinge of a template whose root part is fixed and has hulls and whose child part is a
    /// body on a hinge: the hanging platform's shape.
    pub hinge: Option<HingeTemplate>,
    /// The slider the root body is on.
    pub slider: Option<SliderTemplate>,
    /// The mass of the whole mechanism at stretch 1, kilograms.
    pub mass: f32,
}

/// Why a model gives a prop no hull.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum NoHull {
    /// The file cannot be read as a model.
    Unreadable,
    /// The model has no mechanism templates.
    NoTemplates,
    /// It has templates, none of the name the prop asks for.
    NoSuchName,
    /// The template has no primitive hull.
    NoPrimitive,
}

/// A rotation and a translation.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pose {
    rotation: Quat,
    translation: Vec3,
}

impl Pose {
    const IDENTITY: Self = Self {
        rotation: Quat::IDENTITY,
        translation: Vec3::ZERO,
    };

    /// The pose of a bone's model-space matrix, its scale dropped.
    pub(crate) fn of_bone(matrix: Mat4) -> Option<Self> {
        let (_, rotation, translation) = matrix.to_scale_rotation_translation();
        (rotation.is_finite() && translation.is_finite()).then_some(Self {
            rotation,
            translation,
        })
    }

    fn read(value: &Value) -> Option<Self> {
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
        let translation = Vec3::new(t[0], t[1], t[2]);
        (rotation.is_finite() && translation.is_finite() && rotation.length_squared() > 0.5).then(
            || Self {
                rotation: rotation.normalize(),
                translation,
            },
        )
    }

    /// This pose, then `inner` inside it.
    fn then(&self, inner: &Self) -> Self {
        Self {
            rotation: (self.rotation * inner.rotation).normalize(),
            translation: self.translation + self.rotation * inner.translation,
        }
    }
}

fn primitive(desc: &Struct) -> Option<HullKind> {
    let kind = desc.values.first().and_then(Value::as_i64)?;
    let size = |i: usize| {
        desc.values
            .get(i)
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v >= 0.0)
    };
    // Full sizes: a ball's diameter; a box's width, height and depth; a capsule's or a
    // cylinder's diameter and length.
    Some(match kind {
        0 => HullKind::Sphere {
            radius: size(1)? * 0.5,
        },
        1 => HullKind::Box {
            half: Vec3::new(size(1)?, size(2)?, size(3)?) * 0.5,
        },
        2 => HullKind::Capsule {
            half_length: size(2)? * 0.5,
            radius: size(1)? * 0.5,
        },
        3 => HullKind::Cylinder {
            half_length: size(2)? * 0.5,
            radius: size(1)? * 0.5,
        },
        _ => return None,
    })
}

/// The members of the templates are read by name: older files leave some out, so a member's place
/// in the structure says nothing.
struct Walk<'a> {
    decoded: &'a Decoded,
    container: &'a Container<'a>,
    out: PropMechanism,
    /// The material of each hull of `out`, in its order: whether the hull is on a body, and the
    /// `.mat` its shape names, else its part, else the template ([`body_material`]).
    materials: Vec<(bool, Option<HullMaterial>)>,
    /// The template's own material.
    material: Option<HullMaterial>,
    /// Where the model's bone of a name is, if it has one.
    bones: Bones<'a>,
}

impl<'a> Walk<'a> {
    fn member(&self, s: &'a Struct, owner: &str, name: &str) -> Option<&'a Value> {
        self.decoded.types.member(s, owner, name)
    }

    /// The structure of the object `value` refers to, if its class is `class`.
    fn object(&self, value: Option<&Value>, class: &str) -> Option<&'a Struct> {
        let object = self.decoded.object(value?.as_ref_id()?)?;
        (self.decoded.types.type_name(object.type_id) == Some(class))
            .then(|| object.value.as_struct())
            .flatten()
    }

    /// The material `value` refers to: one the file holds itself, or a `.mat` file.
    fn material_of(&self, value: Option<&Value>) -> Option<HullMaterial> {
        let id = value?.as_ref_id()?;
        if let Some(own) = self.decoded.object(id).and_then(|o| o.value.as_struct()) {
            let number = |name: &str| {
                self.member(own, "CMaterialAttributes", name)
                    .and_then(Value::as_f64)
                    .map(|v| v as f32)
                    .filter(|v| v.is_finite() && *v >= 0.0)
            };
            return Some(HullMaterial::Own(Surface {
                friction: number("2")?,
                bounce: number("3")?,
                density: number("1").unwrap_or(Surface::DEFAULT.density),
            }));
        }
        self.container
            .external_objects
            .iter()
            .find(|e| e.object_id == id)
            .and_then(|e| self.container.files.get(e.file_ref as usize))
            .map(|f| f.path.to_string())
            .filter(|p| p.to_ascii_lowercase().ends_with(".mat"))
            .map(HullMaterial::File)
    }

    fn name_of(&self, value: Option<&Value>) -> &'a str {
        match value {
            Some(Value::Ident(id)) => self.container.ident(*id).unwrap_or(""),
            _ => "",
        }
    }

    /// The hinge of the part `name` at `place`, whose joint refers to `joint`.
    fn hinge(&self, joint: Option<&Value>, name: &str, place: Pose) -> Option<HingeTemplate> {
        let joint = self.object(joint, "CHingeJointTemplate")?;
        let frame = Pose::read(self.member(joint, "CJointTemplate", "1")?)?;
        let radians = |member: &str| {
            self.member(joint, "CHingeJointTemplate", member)
                .and_then(Value::as_f64)
                .map(|v| (v as f32).to_radians())
        };
        let at = place.then(&frame);
        Some(HingeTemplate {
            part: name.to_string(),
            pivot: at.translation,
            axis: at.rotation * Vec3::Y,
            min: radians("1")?,
            max: radians("2")?,
        })
    }

    /// The slider of the root part at `place`, whose joint refers to `joint`.
    fn slider(&self, joint: Option<&Value>, place: Pose) -> Option<SliderTemplate> {
        let joint = self.object(joint, "CSliderJointTemplate")?;
        let frame = Pose::read(self.member(joint, "CJointTemplate", "1")?)?;
        let limit = |member: &str| {
            self.member(joint, "CSliderJointTemplate", member)
                .and_then(Value::as_f64)
                .map(|v| v as f32)
        };
        let (min, max) = (limit("1")?, limit("2")?);
        (min <= max).then(|| SliderTemplate {
            axis: place.then(&frame).rotation * Vec3::X,
            min,
            max,
        })
    }

    /// One part and its children.
    fn part(
        &mut self,
        part: &'a Struct,
        parent: Pose,
        parent_fixed: bool,
        on_hinge: bool,
        depth: usize,
    ) -> Option<()> {
        const OWNER: &str = "CMechanismPartTemplate";
        let name = self.name_of(self.member(part, OWNER, "1"));
        let place = parent.then(&Pose::read(self.member(part, OWNER, "2")?)?);
        let body = self
            .member(part, OWNER, "3")
            .and_then(Value::as_ref_id)
            .and_then(|id| self.decoded.object(id))
            .is_some();
        // The hanging shape: a body hinged on the fixed root part.
        let hinge = (depth == 1 && parent_fixed && body && self.out.hinge.is_none())
            .then(|| self.hinge(self.member(part, OWNER, "4"), name, place))
            .flatten();
        let hinged = on_hinge || hinge.is_some();
        if depth == 0 && body {
            self.out.slider = self.slider(self.member(part, OWNER, "4"), place);
        }
        if hinge.is_some() {
            self.out.hinge = hinge;
        }
        let mut own_hulls = false;
        if let Some(Value::List(shapes)) = self.member(part, OWNER, "5") {
            for shape in shapes.iter().filter_map(Value::as_struct) {
                let Some(hull) = self.object(
                    self.member(shape, "CMechanismShapeTemplate", "4"),
                    "CPrimitiveHullTemplate",
                ) else {
                    continue;
                };
                let Some(own) = self.member(hull, "CHullTemplate", "1").and_then(Pose::read) else {
                    continue;
                };
                let Some(kind) = self
                    .member(hull, "CPrimitiveHullTemplate", "1")
                    .and_then(Value::as_struct)
                    .and_then(primitive)
                else {
                    continue;
                };
                // The part is moved to its bone and takes its hulls along; what hangs on it in
                // the template stays composed from the template's places.
                let at = (self.bones)(name).unwrap_or(place).then(&own);
                own_hulls = true;
                let material = hull_material(
                    self.material_of(self.member(shape, "CMechanismShapeTemplate", "6")),
                    self.material_of(self.member(part, OWNER, "10")),
                    self.material.as_ref(),
                );
                self.materials.push((body, material));
                self.out.hulls.push(TemplateHull {
                    kind,
                    position: at.translation,
                    rotation: at.rotation,
                    part: name.to_string(),
                    body,
                    hinged,
                });
            }
        }
        if depth < DEPTH
            && let Some(Value::List(children)) = self.member(part, OWNER, "6")
        {
            let fixed_root = depth == 0 && !body && own_hulls;
            for child in children.iter().filter_map(Value::as_struct) {
                self.part(child, place, fixed_root, hinged, depth + 1)?;
            }
        }
        Some(())
    }
}

/// The material the original gives a hull it makes from a template: the shape's own, else the
/// part's, else the template's.
fn hull_material(
    shape: Option<HullMaterial>,
    part: Option<HullMaterial>,
    template: Option<&HullMaterial>,
) -> Option<HullMaterial> {
    shape.or(part).or_else(|| template.cloned())
}

/// A template's hulls and the material its body meets things with ([`body_material`]).
fn from_templates(bytes: &[u8], name: &str, bones: Bones<'_>) -> TemplateRead {
    let container = Container::parse(bytes).map_err(|_| NoHull::Unreadable)?;
    let decoded = container.decode_objects().map_err(|_| NoHull::Unreadable)?;
    let holder = decoded
        .objects
        .iter()
        .find(|o| decoded.types.type_name(o.type_id) == Some("CMechanismTemplateHolder"))
        .and_then(|o| o.value.as_struct())
        .ok_or(NoHull::NoTemplates)?;
    from_holder(&container, &decoded, holder, name, bones)
}

/// [`from_templates`] for one holder of templates of a decoded file.
fn from_holder<'a>(
    container: &'a Container<'a>,
    decoded: &'a Decoded,
    holder: &'a Struct,
    name: &str,
    bones: Bones<'a>,
) -> TemplateRead {
    let mut walk = Walk {
        decoded,
        container,
        out: PropMechanism::default(),
        materials: Vec::new(),
        material: None,
        bones,
    };
    let Some(Value::List(templates)) = walk.member(holder, "CMechanismTemplateHolder", "1") else {
        return Err(NoHull::NoTemplates);
    };
    let template = templates
        .iter()
        .filter_map(|t| walk.object(Some(t), "CMechanismTemplate"))
        .find(|s| walk.name_of(walk.member(s, "CMechanismTemplate", "1")) == name)
        .ok_or(if templates.is_empty() {
            NoHull::NoTemplates
        } else {
            NoHull::NoSuchName
        })?;
    let root = walk
        .member(template, "CMechanismTemplate", "3")
        .and_then(Value::as_struct)
        .ok_or(NoHull::NoPrimitive)?;
    walk.out.mass = walk
        .member(template, "CMechanismTemplate", "2")
        .and_then(Value::as_f64)
        .map(|m| m as f32)
        .filter(|m| m.is_finite() && *m > 0.0)
        .unwrap_or(0.0);
    walk.material = walk.material_of(walk.member(template, "CMechanismTemplate", "4"));
    walk.part(root, Pose::IDENTITY, false, false, 0)
        .ok_or(NoHull::Unreadable)?;
    if walk.out.hulls.is_empty() {
        return Err(NoHull::NoPrimitive);
    }
    let material = walk
        .materials
        .iter()
        .find(|(body, _)| *body)
        .or_else(|| walk.materials.first())
        .and_then(|(_, material)| material.clone());
    Ok((walk.out, material))
}

/// The templates of the model file `bytes`, or of the `.mch` file it names for them.
fn read_templates(
    bytes: &[u8],
    name: &str,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
    bones: Bones<'_>,
) -> TemplateRead {
    match from_templates(bytes, name, bones) {
        Err(NoHull::NoTemplates) => {
            let container = Container::parse(bytes).map_err(|_| NoHull::Unreadable)?;
            let path = container
                .external_objects
                .iter()
                .find(|e| {
                    container.external_type_name(e.type_id) == Some("CMechanismTemplateHolder")
                })
                .and_then(|e| container.files.get(e.file_ref as usize))
                .ok_or(NoHull::NoTemplates)?
                .path
                .to_string();
            from_templates(&read(&path).ok_or(NoHull::NoTemplates)?, name, bones)
        }
        other => other,
    }
}

/// A physical material a mechanism template names.
#[derive(Clone, Debug, PartialEq)]
pub enum HullMaterial {
    /// A `.mat` file.
    File(String),
    /// One the template's file holds itself: its contact numbers.
    Own(Surface),
}

type TemplateRead = Result<(PropMechanism, Option<HullMaterial>), NoHull>;

/// Where the bone of a name is in the model's space.
type Bones<'a> = &'a dyn Fn(&str) -> Option<Pose>;

/// A template read as it is.
fn no_bone(_: &str) -> Option<Pose> {
    None
}

/// The physical material of the body the template `name` of the model file `bytes`
/// makes (T09-252): the original gives each hull it makes the material of its shape, else its
/// part's, else the template's. A free body here is one ball, so its first hull on a body stands
/// for all of them (**stand-in**). `None` when the model gives no hull or that hull names none.
#[must_use]
pub fn body_material(
    bytes: &[u8],
    name: &str,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Option<HullMaterial> {
    read_templates(bytes, name, read, &no_bone).ok()?.1
}

impl PropMechanism {
    /// The template named `name` of the model file `bytes`: from the model itself, or from the
    /// `.mch` file it names for its templates (`read` fetches a file by its path).
    ///
    /// # Errors
    /// Why the model gives no hull.
    pub fn read(
        bytes: &[u8],
        name: &str,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
    ) -> Result<Self, NoHull> {
        read_templates(bytes, name, read, &no_bone).map(|(mechanism, _)| mechanism)
    }

    /// [`Self::read`] as a prop makes it: each part that has the name of a bone of the model is
    /// where `bones` says that bone is (module docs).
    pub(crate) fn read_posed(
        bytes: &[u8],
        name: &str,
        read: &dyn Fn(&str) -> Option<Vec<u8>>,
        bones: &dyn Fn(&str) -> Option<Pose>,
    ) -> Result<Self, NoHull> {
        read_templates(bytes, name, read, bones).map(|(mechanism, _)| mechanism)
    }

    /// The template named `name` of the model configuration `configuration` stored in a world
    /// file (T09-154), already decoded: the holder of templates it refers to inside the world (a
    /// holder in a `.mch` file is not followed; no retail world needs it).
    ///
    /// # Errors
    /// Why the model gives no hull.
    pub fn read_in_world(
        container: &Container<'_>,
        decoded: &Decoded,
        configuration: u32,
        name: &str,
    ) -> Result<Self, NoHull> {
        let refers = decoded
            .object(configuration)
            .and_then(|o| o.value.as_struct())
            .ok_or(NoHull::Unreadable)?;
        let holder = refers
            .values
            .iter()
            .filter_map(Value::as_ref_id)
            .filter_map(|id| decoded.object(id))
            .find(|o| decoded.types.type_name(o.type_id) == Some("CMechanismTemplateHolder"))
            .and_then(|o| o.value.as_struct())
            .ok_or(NoHull::NoTemplates)?;
        from_holder(container, decoded, holder, name, &no_bone).map(|(mechanism, _)| mechanism)
    }
}

/// A hull in the world.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlacedHull {
    /// Its kind and size, stretched.
    pub kind: HullKind,
    /// Its centre.
    pub position: Vec3,
    /// How it is turned.
    pub rotation: Quat,
    /// The original can move it ([`TemplateHull::body`]).
    pub body: bool,
    /// It hangs on the hinge ([`TemplateHull::hinged`]).
    pub hinged: bool,
}

impl TemplateHull {
    /// The hull of a prop standing at `translation`, turned by `rotation`, with the uniform
    /// `stretch`.
    #[must_use]
    pub fn place(&self, translation: Vec3, rotation: Quat, stretch: f32) -> PlacedHull {
        self.place_stretched(translation, rotation, Vec3::splat(stretch))
    }

    /// [`Self::place`] with a stretch for each axis of the model (a door's): the centre moves with
    /// it, and each size grows by the stretch's length along the hull's own axis. The round shapes
    /// stay round and take the wider of their two cross axes.
    #[must_use]
    pub fn place_stretched(&self, translation: Vec3, rotation: Quat, stretch: Vec3) -> PlacedHull {
        let along = |axis: Vec3| (self.rotation * axis * stretch).length();
        let size = Vec3::new(along(Vec3::X), along(Vec3::Y), along(Vec3::Z));
        PlacedHull {
            kind: self.kind.stretched(size),
            position: translation + rotation * (self.position * stretch),
            rotation: (rotation * self.rotation).normalize(),
            body: self.body,
            hinged: self.hinged,
        }
    }
}

impl PlacedHull {
    /// The hull after the rigid motion that turns by `turn` about `pivot` and then moves by
    /// `shift`.
    #[must_use]
    pub fn moved(&self, turn: Quat, pivot: Vec3, shift: Vec3) -> Self {
        Self {
            position: pivot + turn * (self.position - pivot) + shift,
            rotation: (turn * self.rotation).normalize(),
            ..*self
        }
    }

    /// The hull's own X, Y and Z axes in the world.
    fn axes(&self) -> [Vec3; 3] {
        [Vec3::X, Vec3::Y, Vec3::Z].map(|a| self.rotation * a)
    }

    /// The moving collider's shape (centred on [`Self::position`]): the upright or axis-aligned
    /// one where the turn allows it, else the turned one.
    #[must_use]
    pub fn shape(&self) -> Shape {
        let [x, y, z] = self.axes();
        let upright = y.y.abs() >= ALIGNED;
        match self.kind {
            HullKind::Sphere { radius } => Shape::Sphere { radius },
            HullKind::Box { half } => {
                let aligned = [x, y, z].iter().all(|a| a.abs().max_element() >= ALIGNED);
                if aligned {
                    Shape::Box {
                        half_extents: x.abs() * half.x + y.abs() * half.y + z.abs() * half.z,
                    }
                } else {
                    Shape::TurnedBox {
                        half_extents: half,
                        rotation: self.rotation,
                    }
                }
            }
            HullKind::Capsule {
                half_length,
                radius,
            } => {
                let half_height = (half_length - radius).max(0.0);
                if upright {
                    Shape::Capsule {
                        half_height,
                        radius,
                    }
                } else {
                    Shape::TurnedCapsule {
                        half_height,
                        radius,
                        rotation: self.rotation,
                    }
                }
            }
            HullKind::Cylinder {
                half_length,
                radius,
            } => Shape::Cylinder {
                half_height: half_length,
                radius,
                rotation: self.rotation,
            },
        }
    }

    /// How far `point` is from the hull's surface (negative inside).
    #[must_use]
    pub fn distance(&self, point: Vec3) -> f32 {
        let local = self.rotation.inverse() * (point - self.position);
        match self.kind {
            HullKind::Sphere { radius } => local.length() - radius,
            HullKind::Box { half } => Aabb::new(-half, half).signed_distance(local),
            HullKind::Capsule {
                half_length,
                radius,
            } => {
                let straight = (half_length - radius).max(0.0);
                (local - Vec3::Y * local.y.clamp(-straight, straight)).length() - radius
            }
            HullKind::Cylinder {
                half_length,
                radius,
            } => {
                let out = Vec2::new(
                    Vec2::new(local.x, local.z).length() - radius,
                    local.y.abs() - half_length,
                );
                out.max(Vec2::ZERO).length() + out.x.max(out.y).min(0.0)
            }
        }
    }

    /// The volume of the hull, cubic metres.
    #[must_use]
    pub fn volume(&self) -> f32 {
        use std::f32::consts::PI;
        match self.kind {
            HullKind::Sphere { radius } => 4.0 / 3.0 * PI * radius.powi(3),
            HullKind::Box { half } => 8.0 * half.x * half.y * half.z,
            HullKind::Capsule {
                half_length,
                radius,
            } => {
                let straight = 2.0 * (half_length - radius).max(0.0);
                PI * radius * radius * straight + 4.0 / 3.0 * PI * radius.powi(3)
            }
            HullKind::Cylinder {
                half_length,
                radius,
            } => PI * radius * radius * 2.0 * half_length,
        }
    }

    /// The axis-aligned box around the hull.
    #[must_use]
    pub fn bounds(&self) -> Aabb {
        let [x, y, z] = self.axes();
        let reach = match self.kind {
            HullKind::Sphere { radius } => Vec3::splat(radius),
            HullKind::Box { half } => x.abs() * half.x + y.abs() * half.y + z.abs() * half.z,
            HullKind::Capsule {
                half_length,
                radius,
            } => y.abs() * (half_length - radius).max(0.0) + Vec3::splat(radius),
            HullKind::Cylinder {
                half_length,
                radius,
            } => {
                let across = (Vec3::ONE - y * y).max(Vec3::ZERO);
                y.abs() * half_length
                    + Vec3::new(across.x.sqrt(), across.y.sqrt(), across.z.sqrt()) * radius
            }
        };
        Aabb::from_center_half(self.position, reach)
    }
}

/// The box around all of `hulls`; `None` for none.
#[must_use]
pub fn bounds_of(hulls: &[PlacedHull]) -> Option<Aabb> {
    hulls
        .iter()
        .map(PlacedHull::bounds)
        .reduce(|a, b| a.union(&b))
}

/// The volume of all of `hulls` together (overlaps counted twice), cubic metres.
#[must_use]
pub fn volume_of(hulls: &[PlacedHull]) -> f32 {
    hulls.iter().map(PlacedHull::volume).sum()
}

#[cfg(test)]
#[path = "prop_hulls_tests.rs"]
pub(crate) mod tests;
