//! What a model says about the effects played on it (roadmap T04-054): the **particle effects of its destruction
//! configurations** (`CModelConfiguration.14`, `docs/re/destruction.md`; what bursts when a puppet that explodes
//! dies) and the **physical material of its default mechanism** (`CMechanismTemplate.4`: what a shot that meets the
//! model's hull plays), and since T06-030 the **sounds** of those configurations. The rest of a destruction
//! configuration (debris, shakers, the substitute model) is not read here.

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

/// The particle effects and sounds of one destruction configuration (`CDestructionConfig`).
#[derive(Clone, Debug, PartialEq)]
pub struct DestructionConfig {
    /// The `EPlatform` mask (`.9`; bit 0: PC). All bits when the file has none.
    pub platform_mask: u32,
    /// Its particle effects, in file order (debris and shakers are left out).
    pub particles: Vec<DestructionParticles>,
    /// Its sounds, in file order.
    pub sounds: Vec<DestructionSound>,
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

/// The placement and bone of a distribution object (`CDFXDistribution` or one of its subclasses).
fn distribution(c: &Container<'_>, d: &Decoded, id: Option<u32>) -> (Vec3, Quat, String) {
    let none = (Vec3::ZERO, Quat::IDENTITY, String::new());
    let Some(object) = id.and_then(|id| d.object(id)) else {
        return none;
    };
    let value = &object.value;
    let bone = member(d, value, "CDFXDistribution", "3")
        .and_then(|v| match v {
            Value::Ident(i) => c.ident(*i),
            _ => None,
        })
        .unwrap_or_default()
        .to_string();
    let Some(placement) = member(d, value, "CDFXDistribution", "1") else {
        return (Vec3::ZERO, Quat::IDENTITY, bone);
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
        let v = Vec3::new(
            number(d, v, "Vector3f", "1"),
            number(d, v, "Vector3f", "2"),
            number(d, v, "Vector3f", "3"),
        );
        if v.is_finite() {
            translation = v;
        }
    }
    (translation, rotation, bone)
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
        for effect in config.effects.iter().filter_map(|r| r.0) {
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
            let (translation, rotation, bone) = distribution(&c, &d, raw.distribution.0);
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
            });
        }
        out.push(DestructionConfig {
            platform_mask,
            particles,
            sounds,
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
    let material = member(d, &chosen.value, "CMechanismTemplate", "4")?.as_ref_id()?;
    external(c, material).filter(|p| p.to_ascii_lowercase().ends_with(".mat"))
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
/// when that has none (**chosen**: the material of a single part or shape is not looked for) the first physical
/// material the model file refers to. `None` when there is none at all.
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
