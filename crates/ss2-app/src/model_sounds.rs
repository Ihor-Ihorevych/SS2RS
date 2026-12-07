//! The sounds a model asks for (T06-024): a weapon's own fire sound is **not** named in its weapon file; the model's "Fire" animation carries a
//! sound event (`CSamSoundAnimEvent.ssae_idSound`), and the event's name selects among the weighted alternatives of the **sound scheme in the
//! model's custom data** (`CModelConfiguration.16` to `CSamCustomModelData.2`; `docs/re/mat.md` "Models", `docs/re/ans.md` "Events"). The original's
//! weapon entity does exactly that when its animation reaches the event: look the event up in the model's scheme (then in the scheme's base),
//! pick one alternative by weight, and play it with the alternative's volume and pitch (the pitch randomly varied by the alternative's variation).
//!
//! * [`fire_cues`] reads one weapon's **Fire cues**: for the model's `Fire` animation (or the first `Fire...` one that has a sound event), each
//!   sound event of it as a delay after the shot and the alternatives of the event it names.
//! * The model's scheme is read here with `ss2-meta` (the scheme types are `ss2-format-mat`'s, whose own reader only starts from a `.scs` or `.mat`
//!   file); an external `.scs` (a model whose scheme is a file, or a scheme's base) is read with `ss2_format_mat::SoundScheme`.
//!
//! Not here: what the weapon file itself names (the minigun's and the saw's sounds), the reload and the other events of other animations, and
//! the particle events (T06-016 covers the rest of the hooks).

use ss2_core::{Error, Result};
use ss2_format_ans::AnimSet;
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_mat::{SchemeRef, SoundAlternative, SoundEvent, SoundScheme};
use ss2_format_mdl::{AnimSetSource, Model};
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_meta::{Container, Decoded, MetaDeserialize, ObjectRef};
use ss2_vfs::{Vfs, VfsPath};

/// The platform bit of an `EPlatform` mask that the PC build plays.
const PC: u32 = 1;
/// Deepest chain of base schemes followed.
const MAX_BASES: usize = 8;

/// One sound a cue may play: the file and how to play it (`CWeightedSoundInScheme`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Alternative {
    /// The `.wav`.
    pub path: String,
    /// Relative probability.
    pub weight: u32,
    /// Volume, 0 to 1.
    pub volume: f32,
    /// Pitch multiplier.
    pub pitch: f32,
    /// Random pitch variation (see `crate::game_sound::vary_pitch`).
    pub variation: f32,
}

/// A sound a weapon plays when it fires: `delay` seconds after the shot, one of `alternatives`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cue {
    /// The scheme event the animation event names (`Fire`).
    pub event: String,
    /// Seconds after the shot (the event's frame, counted from the animation's first frame).
    pub delay: f32,
    /// What may play.
    pub alternatives: Vec<Alternative>,
}

#[derive(MetaDeserialize)]
#[meta(class = "CModelConfiguration")]
struct RawModel {
    #[meta(owner = "CModelConfiguration", name = "16")]
    custom: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CSamCustomModelData")]
struct RawCustom {
    #[meta(owner = "CSamCustomModelData", name = "2")]
    sounds: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CSoundScheme")]
struct RawScheme {
    #[meta(name = "1")]
    events: Vec<RawEvent>,
    #[meta(name = "2")]
    base: ObjectRef,
}

#[derive(MetaDeserialize)]
#[meta(class = "CSoundInScheme")]
struct RawEvent {
    #[meta(name = "1")]
    event: u32,
    #[meta(name = "2")]
    alternatives: Vec<RawAlternative>,
    #[meta(name = "3")]
    platform: u32,
}

#[derive(MetaDeserialize)]
#[meta(class = "CWeightedSoundInScheme")]
struct RawAlternative {
    #[meta(name = "1")]
    weight: i64,
    #[meta(name = "2")]
    sound: ObjectRef,
    #[meta(name = "3")]
    flags: u32,
    #[meta(name = "4")]
    pitch: f32,
    #[meta(name = "5")]
    variation: f32,
    #[meta(name = "6")]
    volume: f32,
    #[meta(name = "7")]
    platform: u32,
}

fn bad(why: impl Into<String>) -> Error {
    Error::invalid("model sound scheme", why)
}

fn external(c: &Container<'_>, id: u32) -> Result<String> {
    c.external_objects
        .iter()
        .find(|e| e.object_id == id)
        .and_then(|e| c.files.get(e.file_ref as usize))
        .map(|f| f.path.to_string())
        .ok_or_else(|| bad(format!("object {id} is not an external file")))
}

fn scheme_ref(
    c: &Container<'_>,
    d: &Decoded,
    reference: ObjectRef,
    depth: usize,
) -> Result<SchemeRef<SoundScheme>> {
    Ok(match reference.0 {
        None => SchemeRef::None,
        Some(id) if d.object(id).is_some() => {
            if depth > MAX_BASES {
                return Err(bad("base schemes are nested too deeply"));
            }
            SchemeRef::Embedded(Box::new(scheme(c, d, id, depth)?))
        }
        Some(id) => SchemeRef::External(external(c, id)?),
    })
}

fn scheme(c: &Container<'_>, d: &Decoded, id: u32, depth: usize) -> Result<SoundScheme> {
    let raw: RawScheme = d.typed(id)?;
    let mut events = Vec::with_capacity(raw.events.len());
    for e in &raw.events {
        let mut alternatives = Vec::with_capacity(e.alternatives.len());
        for a in &e.alternatives {
            alternatives.push(SoundAlternative {
                weight: a.weight,
                sound: a.sound.0.map(|id| external(c, id)).transpose()?,
                flags: a.flags,
                pitch: a.pitch,
                variation: a.variation,
                volume: a.volume,
                platform_mask: a.platform,
            });
        }
        events.push(SoundEvent {
            name: c
                .ident(e.event)
                .ok_or_else(|| bad(format!("event name {} is not in the identifiers", e.event)))?
                .to_owned(),
            alternatives,
            platform_mask: e.platform,
        });
    }
    Ok(SoundScheme {
        events,
        base: scheme_ref(c, d, raw.base, depth + 1)?,
    })
}

/// The sound scheme in a model's custom data (`.mdl` bytes): none, an external `.scs`, or the scheme itself.
///
/// # Errors
/// [`Error::Invalid`] for a file that is not a format-8 `.mdl` or whose scheme does not decode.
pub(crate) fn model_scheme(bytes: &[u8]) -> Result<SchemeRef<SoundScheme>> {
    let container = Container::parse(bytes)?;
    if container.header.format_version != 8 {
        return Err(bad(format!(
            "format version {}",
            container.header.format_version
        )));
    }
    let decoded = container.decode_objects()?;
    let root = decoded
        .objects
        .iter()
        .find(|o| decoded.types.type_name(o.type_id) == Some("CModelConfiguration"))
        .map(|o| o.id)
        .ok_or_else(|| bad("no CModelConfiguration"))?;
    let model: RawModel = decoded.typed(root)?;
    let Some(custom) = model.custom.0 else {
        return Ok(SchemeRef::None);
    };
    let custom: RawCustom = decoded.typed(custom)?;
    scheme_ref(&container, &decoded, custom.sounds, 0)
}

/// What an event of `scheme` plays, following the scheme's base (a `.scs` file is read through `vfs`); the alternatives for the PC build.
pub(crate) fn event_alternatives(
    vfs: &dyn Vfs,
    scheme: &SchemeRef<SoundScheme>,
    event: &str,
) -> Vec<Alternative> {
    lookup(vfs, scheme, event, 0)
}

fn lookup(
    vfs: &dyn Vfs,
    scheme: &SchemeRef<SoundScheme>,
    event: &str,
    depth: usize,
) -> Vec<Alternative> {
    if depth > MAX_BASES {
        return Vec::new();
    }
    match scheme {
        SchemeRef::None => Vec::new(),
        SchemeRef::Embedded(s) => in_scheme(vfs, s, event, depth),
        SchemeRef::External(path) => {
            let loaded = VfsPath::new(path)
                .and_then(|p| vfs.read(&p))
                .and_then(|b| SoundScheme::from_bytes(&b));
            match loaded {
                Ok(s) => in_scheme(vfs, &s, event, depth),
                Err(e) => {
                    tracing::warn!("sound scheme {path}: {e}");
                    Vec::new()
                }
            }
        }
    }
}

fn in_scheme(vfs: &dyn Vfs, scheme: &SoundScheme, event: &str, depth: usize) -> Vec<Alternative> {
    match scheme.event(event) {
        Some(e) if !e.alternatives.is_empty() => e
            .alternatives
            .iter()
            .filter(|a| a.platform_mask & PC != 0)
            .filter_map(|a| {
                Some(Alternative {
                    path: a.sound.clone()?,
                    weight: u32::try_from(a.weight.max(0)).unwrap_or(0),
                    volume: a.volume.clamp(0.0, 1.0),
                    pitch: a.pitch,
                    variation: a.variation,
                })
            })
            .collect(),
        _ => lookup(vfs, &scheme.base, event, depth + 1),
    }
}

/// A sound event of an animation: `delay` seconds into `clip`, the model's scheme event `event`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AnimSound {
    pub clip: String,
    pub delay: f32,
    pub event: String,
}

/// Every sound event in the animations of the model file `model` (T06-030: what a puppet's
/// animations sound like).
pub(crate) fn anim_sounds(
    vfs: &dyn Vfs,
    model: &str,
) -> std::result::Result<Vec<AnimSound>, String> {
    let path = VfsPath::new(model).map_err(|e| e.to_string())?;
    let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
    let model = Model::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?;
    let mut out = Vec::new();
    for source in &model.anim_sets {
        let set = match source {
            AnimSetSource::Embedded(set) => set.clone(),
            AnimSetSource::External(path) => {
                let path = VfsPath::new(path).map_err(|e| e.to_string())?;
                let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
                AnimSet::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => continue,
        };
        for animation in &set.animations {
            for event in &animation.events {
                if !event.class.ends_with("SoundAnimEvent") {
                    continue;
                }
                let Some(name) = event.name_param("ssae_idSound") else {
                    continue;
                };
                let frames = event.frame - animation.first_frame as f32;
                out.push(AnimSound {
                    clip: animation.name.clone(),
                    delay: (frames * animation.seconds_per_frame).max(0.0),
                    event: name.to_owned(),
                });
            }
        }
    }
    Ok(out)
}

/// The Fire cues of weapon `index` (module docs): empty when the weapon has no files, no model, no "Fire" animation or no sound event in it.
pub(crate) fn fire_cues(vfs: &dyn Vfs, index: u16) -> Vec<Cue> {
    match try_fire_cues(vfs, index) {
        Ok(cues) => cues,
        Err(why) => {
            tracing::warn!(weapon = index, "no fire sound: {why}");
            Vec::new()
        }
    }
}

fn try_fire_cues(vfs: &dyn Vfs, index: u16) -> std::result::Result<Vec<Cue>, String> {
    let (params_path, _) = weapon_paths(index).ok_or("no parameter files")?;
    let params = EntityParams::from_bytes(
        &vfs.read(&params_path)
            .map_err(|e| format!("{params_path}: {e}"))?,
    )
    .map_err(|e| format!("{params_path}: {e}"))?;
    let model_path = nth_member(&params.root, "SBaseWeaponParams", 0)
        .and_then(ParamValue::as_file)
        .ok_or("no first-person model")?;
    let model_path = VfsPath::new(model_path).map_err(|e| e.to_string())?;
    let bytes = vfs
        .read(&model_path)
        .map_err(|e| format!("{model_path}: {e}"))?;
    let model = Model::from_bytes(&bytes).map_err(|e| format!("{model_path}: {e}"))?;
    let scheme = model_scheme(&bytes).map_err(|e| format!("{model_path}: {e}"))?;

    for source in &model.anim_sets {
        let set = match source {
            AnimSetSource::Embedded(set) => set.clone(),
            AnimSetSource::External(path) => {
                let path = VfsPath::new(path).map_err(|e| e.to_string())?;
                let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
                AnimSet::from_bytes(&bytes).map_err(|e| format!("{path}: {e}"))?
            }
            AnimSetSource::Unreadable(_) | AnimSetSource::None => continue,
        };
        // The animation called `Fire`, else the first `Fire...` that has a sound event (the Colt's `Fire01` and `Fire02`; the plasma rifle's
        // `FireStart` and `FireEnd` have none, its sound is in `Fire`), else the first.
        let fires = || {
            set.animations
                .iter()
                .filter(|a| a.name.to_ascii_lowercase().starts_with("fire"))
        };
        let has_sound = |a: &&ss2_format_ans::Animation| {
            a.events.iter().any(|e| e.class == "CSamSoundAnimEvent")
        };
        let Some(fire) = fires()
            .find(|a| a.name.eq_ignore_ascii_case("fire"))
            .or_else(|| fires().find(has_sound))
            .or_else(|| fires().next())
        else {
            continue;
        };
        let mut cues = Vec::new();
        for event in fire
            .events
            .iter()
            .filter(|e| e.class == "CSamSoundAnimEvent")
        {
            let Some(name) = event.name_param("ssae_idSound") else {
                continue;
            };
            let alternatives = event_alternatives(vfs, &scheme, name);
            if alternatives.is_empty() {
                continue;
            }
            cues.push(Cue {
                event: name.to_owned(),
                delay: ((event.frame - fire.first_frame as f32) * fire.seconds_per_frame).max(0.0),
                alternatives,
            });
        }
        return Ok(cues);
    }
    Ok(Vec::new())
}
