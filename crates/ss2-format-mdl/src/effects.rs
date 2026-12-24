//! What a model says about the effects played on it (roadmap T04-054): the **particle effects of its destruction
//! configurations** (`CModelConfiguration.14`, `docs/re/destruction.md`; what bursts when a puppet that explodes
//! dies) and the **physical material of its default mechanism** (`CMechanismTemplate.4`: what a shot that meets the
//! model's hull plays), since T06-030 the **sounds** of those configurations and since T09-160 their **debris** and
//! how each effect is spread. The rest of a destruction configuration (shakers, the substitute model) is not read
//! here.

use std::collections::BTreeSet;

use ss2_core::math::{Quat, Vec3};
use ss2_core::{Error, Result};
use ss2_meta::{Container, Decoded, MetaDeserialize, ObjectRef, Value};

const WHAT: &str = ".mdl effects";

/// One weighted alternative of a particle effect of a destruction configuration (`CWeightedParticlesEffect`).
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedParticles {
    /// Relative probability (`.1`).
    pub weight: i64,
    /// The `.pfx` file (`.2`); `None` for an empty slot.
    pub effect: Option<String>,
    /// The stretch the effect is played at (`.3`).
    pub scale: f32,
}

/// How many times, and where around its placement, an effect of a destruction configuration is made
/// (`CDFXDistribution` and its subclasses). Lengths are the model's own, angles in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Spread {
    /// Once, at the placement.
    #[default]
    Point,
    /// `count` places anywhere in a box of `size` centred on the placement.
    Box {
        /// The box's sides.
        size: Vec3,
        /// How many.
        count: u32,
    },
    /// `count` places evenly along the placement's X axis, `length` long and centred on it, each up to `radius` off
    /// the line.
    Line {
        /// The line's length.
        length: f32,
        /// The farthest off the line.
        radius: f32,
        /// How many.
        count: u32,
    },
    /// `count` places around the placement, at a distance, heading and pitch within the ranges.
    Sphere {
        /// Distance from the centre.
        radius: [f32; 2],
        /// Heading.
        heading: [f32; 2],
        /// Pitch.
        pitch: [f32; 2],
        /// How many.
        count: u32,
    },
}

/// The most places one effect is made at (the retail distributions have up to 30).
const MAX_SPREAD: u32 = 64;

/// One weighted alternative of a debris effect (`CWeightedModel`): a model thrown from the placement.
#[derive(Clone, Debug, PartialEq)]
pub struct WeightedDebris {
    /// Relative probability (`.1`).
    pub weight: i64,
    /// The `.mdl` (`.2`).
    pub model: String,
    /// The range of its size factor (`.53`, `.54`).
    pub stretch: [f32; 2],
    /// The range of its speed, metres a second (`.8`, `.9`).
    pub speed: [f32; 2],
    /// Which way it flies, in the placement's frame (`.55`).
    pub direction: Vec3,
    /// Whether `direction` is used also by a spread of several places (`.56`); otherwise each piece flies away from
    /// the middle.
    pub fixed_direction: bool,
    /// How far off that way it may start: ranges of heading, pitch and bank, degrees (`.57`).
    pub disturbance: [[f32; 2]; 3],
    /// The range of its turning rate about each axis, degrees a second (`.10`, `.11`).
    pub spin: [f32; 2],
    /// The range of the seconds it stays (`.13`, `.14`).
    pub life: [f32; 2],
    /// The `.pfx` it trails as it flies (blood behind a flesh chunk, smoke behind metal), if any.
    pub trail: Option<String>,
    /// `DebrisToughness` (`.21`): 0 breaks on any touch, 1 to 3 on a harder and harder one, 4 never breaks by a touch.
    pub toughness: u32,
    /// Whether the piece breaks when its time is up (`.40`).
    pub explode_on_timer: bool,
    /// `DebrisCollision` (`.20`): 0 meets nothing, 1 solids only, 2 (obsolete, unused) characters until it
    /// stops, 3 everything. 0 when the file has none.
    pub collision: u32,
}

/// One `CDFXDebris` of a destruction configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct DestructionDebris {
    /// The alternatives (`CDFXDebris.1`).
    pub alternatives: Vec<WeightedDebris>,
    /// The distribution's placement relative to the model.
    pub translation: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// The bone the distribution is placed on (`CDFXDistribution.3`); empty for none. The placement is then
    /// relative to the bone, as it is now posed.
    pub bone: String,
    /// How it is spread.
    pub spread: Spread,
    /// Whether the pieces keep the velocity of the thing that broke (`CBaseDFX.bde_bTransferVelocity`; on when the
    /// file has no such member, as the class makes it).
    pub transfer_velocity: bool,
}

/// One `CDFXParticles` of a destruction configuration: one of the alternatives, played at the distribution's
/// placement.
#[derive(Clone, Debug, PartialEq)]
pub struct DestructionParticles {
    /// The alternatives (`CDFXParticles.1`).
    pub alternatives: Vec<WeightedParticles>,
    /// The distribution's placement relative to the model (`CDFXDistribution.1`).
    pub translation: Vec3,
    /// Its rotation.
    pub rotation: Quat,
    /// The bone the distribution is placed on (`CDFXDistribution.3`); empty for none.
    pub bone: String,
    /// How it is spread.
    pub spread: Spread,
}

/// One `CDFXSound` of a destruction configuration: a sound that plays as the model breaks.
#[derive(Clone, Debug, PartialEq)]
pub struct DestructionSound {
    /// The `.wav` (`CDFXSound.1`).
    pub sound: String,
    /// Volume (`.2`).
    pub volume: f32,
    /// Pitch (`.3`).
    pub pitch: f32,
    /// Random pitch variation (`.11`).
    pub variation: f32,
    /// Full volume to here, metres (`.4`).
    pub hot_spot: f32,
    /// Silent from here, metres (`.5`).
    pub fall_off: f32,
}

/// One `CDFXShaker` of a destruction configuration: the camera shake a break starts (`CShakingParams`, the numbers
/// of `docs/re/environment.md`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DestructionShaker {
    /// Metres at full strength (`.1`).
    pub hot_spot: f32,
    /// Metres beyond which there is no shake (`.2`).
    pub fall_off: f32,
    /// Decay per second (`.3`).
    pub damping: f32,
    /// Up shake, metres (`.4`).
    pub y_intensity: f32,
    /// Depth shake, metres (`.5`).
    pub z_intensity: f32,
    /// Roll, degrees (`.6`).
    pub b_intensity: f32,
    /// Up shake, cycles a second (`.7`).
    pub y_freq: f32,
    /// Depth shake, cycles a second (`.8`).
    pub z_freq: f32,
    /// Roll, cycles a second (`.9`).
    pub b_freq: f32,
    /// Seconds the strength is held (`.10`).
    pub const_period: f32,
}

/// The particle effects, sounds and debris of one destruction configuration (`CDestructionConfig`).
#[derive(Clone, Debug, PartialEq)]
pub struct DestructionConfig {
    /// The `EPlatform` mask (`.9`; bit 0: PC). All bits when the file has none.
    pub platform_mask: u32,
    /// Its particle effects, in file order.
    pub particles: Vec<DestructionParticles>,
    /// Its sounds, in file order.
    pub sounds: Vec<DestructionSound>,
    /// Its debris, in file order.
    pub debris: Vec<DestructionDebris>,
    /// Its camera shakers, in file order.
    pub shakers: Vec<DestructionShaker>,
}

impl DestructionConfig {
    /// `true` if a PC plays this configuration.
    #[must_use]
    pub fn is_for_pc(&self) -> bool {
        self.platform_mask & 1 != 0
    }
}

#[derive(MetaDeserialize)]
#[meta(class = "CModelConfiguration")]
struct RawModel {
    #[meta(owner = "CModelConfiguration", name = "14", default)]
    destruction: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CDestructionHolder")]
struct RawHolder {
    #[meta(owner = "CDestructionHolder", name = "1")]
    configs: Vec<ObjectRef>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CDestructionConfig")]
struct RawConfig {
    #[meta(owner = "CDestructionConfig", name = "3", default)]
    effects: Vec<ObjectRef>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CDFXParticles")]
struct RawParticles {
    #[meta(owner = "CDFXParticles", name = "1")]
    alternatives: Vec<RawWeighted>,
    #[meta(owner = "CBaseDFX", name = "2", default)]
    distribution: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CDFXSound")]
struct RawSound {
    #[meta(owner = "CDFXSound", name = "1")]
    sound: ObjectRef,
    #[meta(owner = "CDFXSound", name = "2")]
    volume: f32,
    #[meta(owner = "CDFXSound", name = "3")]
    pitch: f32,
    #[meta(owner = "CDFXSound", name = "11", default)]
    variation: f32,
    #[meta(owner = "CDFXSound", name = "4")]
    hot_spot: f32,
    #[meta(owner = "CDFXSound", name = "5")]
    fall_off: f32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CWeightedParticlesEffect")]
struct RawWeighted {
    #[meta(name = "1")]
    weight: i64,
    #[meta(name = "2")]
    effect: ObjectRef,
    #[meta(name = "3")]
    scale: f32,
}

fn bad(detail: impl Into<String>) -> Error {
    Error::invalid(WHAT, detail)
}

fn decode(bytes: &[u8]) -> Result<(Container<'_>, Decoded)> {
    let container = Container::parse(bytes)?;
    if container.header.format_version != 8 {
        return Err(bad(format!(
            "format version {}",
            container.header.format_version
        )));
    }
    let decoded = container.decode_objects()?;
    Ok((container, decoded))
}

fn external(c: &Container<'_>, id: u32) -> Option<String> {
    c.external_objects
        .iter()
        .find(|e| e.object_id == id)
        .and_then(|e| c.files.get(e.file_ref as usize))
        .map(|f| f.path.to_string())
}

/// The member `owner.name` of the struct value `value`.
fn member<'v>(d: &Decoded, value: &'v Value, owner: &str, name: &str) -> Option<&'v Value> {
    d.types.member(value.as_struct()?, owner, name)
}

fn number(d: &Decoded, value: &Value, owner: &str, name: &str) -> f32 {
    member(d, value, owner, name)
        .and_then(Value::as_f64)
        .map_or(0.0, |v| v as f32)
}

/// A `Vector3f` value; zero when it is not finite.
fn vector(d: &Decoded, v: &Value) -> Vec3 {
    let v = Vec3::new(
        number(d, v, "Vector3f", "1"),
        number(d, v, "Vector3f", "2"),
        number(d, v, "Vector3f", "3"),
    );
    if v.is_finite() { v } else { Vec3::ZERO }
}

/// How a distribution object spreads its effect.
fn spread(d: &Decoded, value: &Value, class: &str) -> Spread {
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let read = |name: &str| finite(number(d, value, class, name));
    let count = |name: &str| {
        member(d, value, class, name)
            .and_then(Value::as_i64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(0)
            .min(MAX_SPREAD)
    };
    match class {
        "CDFXDistributionBox" => Spread::Box {
            size: member(d, value, class, "2").map_or(Vec3::ZERO, |v| vector(d, v)),
            count: count("3"),
        },
        "CDFXDistributionLine" => Spread::Line {
            length: read("1"),
            radius: read("4"),
            count: count("2"),
        },
        "CDFXDistributionSphere" => Spread::Sphere {
            radius: [read("2"), read("3")],
            heading: [read("4"), read("5")],
            pitch: [read("6"), read("7")],
            count: count("9"),
        },
        _ => Spread::Point,
    }
}

/// The placement, bone and spread of a distribution object (`CDFXDistribution` or one of its subclasses).
fn distribution(c: &Container<'_>, d: &Decoded, id: Option<u32>) -> (Vec3, Quat, String, Spread) {
    let none = (Vec3::ZERO, Quat::IDENTITY, String::new(), Spread::Point);
    let Some(object) = id.and_then(|id| d.object(id)) else {
        return none;
    };
    let value = &object.value;
    let spread = spread(
        d,
        value,
        d.types.type_name(object.type_id).unwrap_or_default(),
    );
    let bone = member(d, value, "CDFXDistribution", "3")
        .and_then(|v| match v {
            Value::Ident(i) => c.ident(*i),
            _ => None,
        })
        .unwrap_or_default()
        .to_string();
    let Some(placement) = member(d, value, "CDFXDistribution", "1") else {
        return (Vec3::ZERO, Quat::IDENTITY, bone, spread);
    };
    let (mut translation, mut rotation) = (Vec3::ZERO, Quat::IDENTITY);
    if let Some(q) = member(d, placement, "QuatVect", "1") {
        let q = Quat::from_xyzw(
            number(d, q, "Quaternion4f", "1"),
            number(d, q, "Quaternion4f", "2"),
            number(d, q, "Quaternion4f", "3"),
            number(d, q, "Quaternion4f", "4"),
        );
        if q.is_finite() && q.length_squared() > 1e-6 {
            rotation = q.normalize();
        }
    }
    if let Some(v) = member(d, placement, "QuatVect", "2") {
        translation = vector(d, v);
    }
    (translation, rotation, bone, spread)
}

/// The alternatives of the `CDFXDebris` value `effect`; one without a model file is left out.
fn weighted_debris(c: &Container<'_>, d: &Decoded, effect: &Value) -> Vec<WeightedDebris> {
    let Some(Value::List(list)) = member(d, effect, "CDFXDebris", "1") else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|item| {
            let model = member(d, item, "CWeightedModel", "2")
                .and_then(Value::as_ref_id)
                .and_then(|id| external(c, id))?;
            let read = |name: &str| {
                let v = number(d, item, "CWeightedModel", name);
                if v.is_finite() { v } else { 0.0 }
            };
            let off = member(d, item, "CWeightedModel", "57");
            let turn = |from: &str, to: &str| {
                off.map_or([0.0; 2], |v| {
                    [from, to].map(|name| {
                        let v = number(d, v, "CDisturbOrientation", name);
                        if v.is_finite() { v } else { 0.0 }
                    })
                })
            };
            Some(WeightedDebris {
                weight: member(d, item, "CWeightedModel", "1")
                    .and_then(Value::as_i64)
                    .unwrap_or(1),
                model,
                stretch: [read("53"), read("54")],
                speed: [read("8"), read("9")],
                direction: member(d, item, "CWeightedModel", "55")
                    .map_or(Vec3::NEG_Z, |v| vector(d, v)),
                fixed_direction: member(d, item, "CWeightedModel", "56")
                    .and_then(Value::as_i64)
                    .is_some_and(|v| v != 0),
                disturbance: [turn("2", "3"), turn("4", "5"), turn("6", "7")],
                spin: [read("10"), read("11")],
                life: [read("13"), read("14")],
                trail: (1..=64)
                    .filter_map(|n| member(d, item, "CWeightedModel", &n.to_string()))
                    .filter_map(Value::as_ref_id)
                    .filter_map(|id| external(c, id))
                    .find(|path| path.to_ascii_lowercase().ends_with(".pfx")),
                collision: member(d, item, "CWeightedModel", "20")
                    .and_then(Value::as_i64)
                    .map_or(0, |v| u32::try_from(v).unwrap_or(0)),
                toughness: member(d, item, "CWeightedModel", "21")
                    .and_then(Value::as_i64)
                    .map_or(4, |v| u32::try_from(v).unwrap_or(4)),
                explode_on_timer: member(d, item, "CWeightedModel", "40")
                    .and_then(Value::as_i64)
                    .is_some_and(|v| v != 0),
            })
        })
        .collect()
}

/// The particle effects of every destruction configuration of a model (`.mdl` bytes), in file order; empty for a
/// model that cannot break.
///
/// # Errors
/// [`Error::Invalid`] for a file that is not a format-8 `.mdl` or whose destruction data does not decode.
pub fn destruction_particles(bytes: &[u8]) -> Result<Vec<DestructionConfig>> {
    let (c, d) = decode(bytes)?;
    // The model's own configuration (substitute models embedded in the file have their own).
    let configurations = || {
        d.objects
            .iter()
            .filter(|o| d.types.type_name(o.type_id) == Some("CModelConfiguration"))
    };
    let main = configurations()
        .find(|o| member(&d, &o.value, "CResource", "1").and_then(Value::as_i64) == Some(1))
        .or_else(|| configurations().next())
        .ok_or_else(|| bad("no CModelConfiguration"))?;
    let model: RawModel = d.typed(main.id)?;
    let Some(holder) = model.destruction.0.filter(|id| d.object(*id).is_some()) else {
        return Ok(Vec::new());
    };
    let holder: RawHolder = d.typed(holder)?;
    let mut out = Vec::new();
    for id in holder.configs.iter().filter_map(|r| r.0) {
        let Some(object) = d.object(id) else { continue };
        let platform_mask = member(&d, &object.value, "CDestructionConfig", "9")
            .and_then(Value::as_i64)
            .map_or(u32::MAX, |m| m as u32);
        let config: RawConfig = d.typed(id)?;
        let mut particles = Vec::new();
        let mut sounds = Vec::new();
        let mut debris = Vec::new();
        let mut shakers = Vec::new();
        for effect in config.effects.iter().filter_map(|r| r.0) {
            if let Some(o) = d.object(effect)
                && d.types.type_name(o.type_id) == Some("CDFXDebris")
            {
                let at = member(&d, &o.value, "CBaseDFX", "2").and_then(Value::as_ref_id);
                let (translation, rotation, bone, spread) = distribution(&c, &d, at);
                debris.push(DestructionDebris {
                    alternatives: weighted_debris(&c, &d, &o.value),
                    translation,
                    rotation,
                    bone,
                    spread,
                    transfer_velocity: member(&d, &o.value, "CBaseDFX", "bde_bTransferVelocity")
                        .and_then(Value::as_i64)
                        .is_none_or(|v| v != 0),
                });
            }
            if let Some(o) = d.object(effect)
                && d.types.type_name(o.type_id) == Some("CDFXShaker")
                && let Some(params) = member(&d, &o.value, "CDFXShaker", "dfxs_spShakingParams")
            {
                let read = |name: &str| {
                    let v = number(&d, params, "CShakingParams", name);
                    if v.is_finite() { v } else { 0.0 }
                };
                shakers.push(DestructionShaker {
                    hot_spot: read("sp_fHotSpot"),
                    fall_off: read("sp_fFallOff"),
                    damping: read("sp_fDamping"),
                    y_intensity: read("sp_fYIntensity"),
                    z_intensity: read("sp_fZIntensity"),
                    b_intensity: read("sp_fBIntensity"),
                    y_freq: read("sp_fYFreq"),
                    z_freq: read("sp_fZFreq"),
                    b_freq: read("sp_fBFreq"),
                    const_period: read("sp_fConstIntensityPeriod"),
                });
            }
            if d.object(effect)
                .is_some_and(|o| d.types.type_name(o.type_id) == Some("CDFXSound"))
            {
                let raw: RawSound = d.typed(effect)?;
                if let Some(sound) = raw.sound.0.and_then(|id| external(&c, id)) {
                    sounds.push(DestructionSound {
                        sound,
                        volume: raw.volume,
                        pitch: raw.pitch,
                        variation: raw.variation,
                        hot_spot: raw.hot_spot,
                        fall_off: raw.fall_off,
                    });
                }
            }
            let is_particles = d
                .object(effect)
                .is_some_and(|o| d.types.type_name(o.type_id) == Some("CDFXParticles"));
            if !is_particles {
                continue;
            }
            let raw: RawParticles = d.typed(effect)?;
            let (translation, rotation, bone, spread) = distribution(&c, &d, raw.distribution.0);
            particles.push(DestructionParticles {
                alternatives: raw
                    .alternatives
                    .iter()
                    .map(|a| WeightedParticles {
                        weight: a.weight,
                        effect: a.effect.0.and_then(|id| external(&c, id)),
                        scale: a.scale,
                    })
                    .collect(),
                translation,
                rotation,
                bone,
                spread,
            });
        }
        out.push(DestructionConfig {
            platform_mask,
            particles,
            sounds,
            debris,
            shakers,
        });
    }
    Ok(out)
}

/// The material of the default mechanism template of the template holder in `d` (the template named `Default`, else
/// the first).
fn template_material(c: &Container<'_>, d: &Decoded) -> Option<String> {
    let holder = d
        .objects
        .iter()
        .find(|o| d.types.type_name(o.type_id) == Some("CMechanismTemplateHolder"))?;
    let Value::List(templates) = member(d, &holder.value, "CMechanismTemplateHolder", "1")? else {
        return None;
    };
    let templates = || {
        templates
            .iter()
            .filter_map(|t| t.as_ref_id())
            .filter_map(|id| d.object(id))
    };
    let named_default = |value: &Value| {
        matches!(member(d, value, "CMechanismTemplate", "1"),
            Some(Value::Ident(i)) if c.ident(*i) == Some("Default"))
    };
    let chosen = templates()
        .find(|t| named_default(&t.value))
        .or_else(|| templates().next())?;
    let mat =
        |id: Option<u32>| external(c, id?).filter(|p| p.to_ascii_lowercase().ends_with(".mat"));
    mat(member(d, &chosen.value, "CMechanismTemplate", "4").and_then(Value::as_ref_id)).or_else(
        || {
            let root = member(d, &chosen.value, "CMechanismTemplate", "3")?;
            part_material(c, d, root, 0, &mut BTreeSet::new())
        },
    )
}

/// The value `v` itself, or the object it points to.
fn resolved<'v>(d: &'v Decoded, v: &'v Value) -> Option<&'v Value> {
    match v {
        Value::Ref(id) => d.object(id.as_ref().copied()?).map(|o| &o.value),
        other => Some(other),
    }
}

/// How deep the parts of a template are followed (the bone trees have at most a handful of levels).
const MAX_PART_DEPTH: usize = 16;

/// The first physical material of a mechanism part, its shapes or its child parts (depth first): the part's own
/// first, then each shape's, then those of the children.
fn part_material(
    c: &Container<'_>,
    d: &Decoded,
    part: &Value,
    depth: usize,
    seen: &mut BTreeSet<u32>,
) -> Option<String> {
    if depth > MAX_PART_DEPTH {
        return None;
    }
    // A part is read once: parts that name each other would else be walked once for every path to them.
    if let Value::Ref(Some(id)) = part
        && !seen.insert(*id)
    {
        return None;
    }
    let part = resolved(d, part)?;
    let mat =
        |id: Option<u32>| external(c, id?).filter(|p| p.to_ascii_lowercase().ends_with(".mat"));
    if let Some(m) = mat(member(d, part, "CMechanismPartTemplate", "10").and_then(Value::as_ref_id))
    {
        return Some(m);
    }
    if let Some(Value::List(shapes)) = member(d, part, "CMechanismPartTemplate", "5") {
        for shape in shapes {
            let Some(shape) = resolved(d, shape) else {
                continue;
            };
            let id = member(d, shape, "CMechanismShapeTemplate", "6").and_then(Value::as_ref_id);
            if let Some(m) = mat(id) {
                return Some(m);
            }
        }
    }
    let Some(Value::List(children)) = member(d, part, "CMechanismPartTemplate", "6") else {
        return None;
    };
    children
        .iter()
        .find_map(|child| part_material(c, d, child, depth + 1, seen))
}

/// The material of the default mechanism template of the external template holder (`.mch`) the file names.
fn external_template_material(
    c: &Container<'_>,
    read: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Option<String> {
    let holder = c
        .external_objects
        .iter()
        .find(|e| c.external_type_name(e.type_id) == Some("CMechanismTemplateHolder"))?;
    let path = c.files.get(holder.file_ref as usize)?.path.to_string();
    let bytes = read(&path)?;
    let (c, d) = decode(&bytes).ok()?;
    template_material(&c, &d)
}

/// The physical material (`.mat` path) a hit on a model's hull meets: that of the default mechanism template
/// (`.mdl` bytes; of the model's own template holder, else of the external one it names, read through `read`), and
/// when that has none the first material of a part, a shape or a child part of that template (the original gives a
/// hull the material of its shape, else its part's; **chosen**: which hull was hit is not known, so the first one
/// found stands for the model) and last the first physical material the model file refers to. `None` when there is none at all.
#[must_use]
pub fn mechanism_material(bytes: &[u8], read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Option<String> {
    let (c, d) = decode(bytes).ok()?;
    template_material(&c, &d)
        .or_else(|| external_template_material(&c, read))
        .or_else(|| {
            c.external_objects
                .iter()
                .filter_map(|e| c.files.get(e.file_ref as usize))
                .map(|f| f.path.to_string())
                .find(|p| p.to_ascii_lowercase().ends_with(".mat"))
        })
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod tests;
