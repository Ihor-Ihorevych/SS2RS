//! The sounds a model asks for (T06-024): a weapon's own fire sound is **not** named in its weapon file; the model's "Fire" animation carries a
//! sound event (`CSamSoundAnimEvent.ssae_idSound`), and the event's name selects among the weighted alternatives of the **sound scheme in the
//! model's custom data** (`CModelConfiguration.16` to `CSamCustomModelData.2`; `docs/re/mat.md` "Models", `docs/re/ans.md` "Events"). The original's
//! weapon entity does exactly that when its animation reaches the event: look the event up in the model's scheme (then in the scheme's base),
//! pick one alternative by weight, and play it with the alternative's volume and pitch (the pitch randomly varied by the alternative's variation).
//!
//! * [`weapon_cues`] reads one weapon's **Fire cues**: for the model's `Fire` animation (or the first `Fire...` one that has a sound event), each
//!   sound event of it as a delay after the shot and the alternatives of the event it names.
//! * The model's scheme is read here with `ss2-meta` (the scheme types are `ss2-format-mat`'s, whose own reader only starts from a `.scs` or `.mat`
//!   file); an external `.scs` (a model whose scheme is a file, or a scheme's base) is read with `ss2_format_mat::SoundScheme`.
//!
//! The same holds for the weapon's "Reload", "Boring" and "Idle" animations, and an event may be the plain sound class, the
//! puppets' (the double shotgun's unloading and loading) or a stand-alone effect that names its file (the Serious Bomb).
//!
//! Not here: what the weapon file itself names (the minigun's and the saw's sounds) and the particle events.

use ss2_audio_api::PlayParams;
use ss2_core::{Error, Result};
use ss2_format_ans::{AnimEvent, AnimSet, Animation, EventValue};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_mat::{SchemeRef, SoundAlternative, SoundEvent, SoundScheme};
use ss2_format_mdl::{AnimSetSource, Model};
use ss2_game::weapon_data::{nth_member, weapon_paths};
use ss2_meta::{Container, Decoded, MetaDeserialize, ObjectRef};
use ss2_vfs::{Vfs, VfsPath};

use crate::game_sound::vary_pitch;

/// The platform bit of an `EPlatform` mask that the PC build plays.
const PC: u32 = 1;
/// The bit of a scheme alternative's `SndFlags` that makes it loop.
const LOOPING: u32 = 1;
/// `SndFlags`: centred while the listener is inside the hot spot (`docs/re/audio.md`).
const FRONT_BLEND: u32 = 4;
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
    /// A sound that goes on until it is stopped, for who asks for it that way
    /// (`crate::world_sound::SchemeBook::draw_source`).
    pub looped: bool,
    /// The alternative's `SndFlags` bit 4: inside the hot spot it is heard from straight ahead (T06-066).
    pub front_blend: bool,
}

impl Alternative {
    /// How to play it: its volume, its pitch varied by `u` (0 to 1) and its own flag 4, which counts once the sound is
    /// placed in the world. The priority and whether it loops are the caller's.
    pub(crate) fn params(&self, u: f32) -> PlayParams {
        let mut params = PlayParams::sfx()
            .with_volume(self.volume)
            .with_pitch(vary_pitch(self.pitch, self.variation, u).clamp(0.1, 4.0));
        params.front_blend = self.front_blend;
        params
    }
}

/// A sound a weapon plays when it fires: `delay` seconds after the shot, one of `alternatives`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Cue {
    /// The scheme event the animation event names (`Fire`).
    pub event: String,
    /// Seconds after the shot (the event's frame, counted from the animation's first frame).
    pub delay: f32,
    /// How long that animation is, seconds.
    pub length: f32,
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
    // Most models have none: no scheme inside and no file of one named (T06-069).
    if !container.types.iter().any(|t| t.name == "CSoundScheme")
        && !container
            .files
            .iter()
            .any(|f| f.path.to_ascii_lowercase().ends_with(".scs"))
    {
        return Ok(SchemeRef::None);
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

/// `scheme` with what its file and those of its base schemes hold in it: looking an event up in it reads nothing.
pub(crate) fn whole(
    vfs: &dyn Vfs,
    scheme: SchemeRef<SoundScheme>,
    depth: usize,
) -> SchemeRef<SoundScheme> {
    let mut scheme = match scheme {
        SchemeRef::None => return SchemeRef::None,
        SchemeRef::Embedded(scheme) => scheme,
        SchemeRef::External(path) => {
            let read = VfsPath::new(&path)
                .and_then(|p| vfs.read(&p))
                .and_then(|b| SoundScheme::from_bytes(&b));
            match read {
                Ok(scheme) => Box::new(scheme),
                Err(e) => {
                    tracing::warn!("sound scheme {path}: {e}");
                    return SchemeRef::None;
                }
            }
        }
    };
    scheme.base = if depth < MAX_BASES {
        whole(vfs, scheme.base, depth + 1)
    } else {
        SchemeRef::None
    };
    SchemeRef::Embedded(scheme)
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

/// The weight of `event`'s empty slots, following the scheme's base as [`event_alternatives`]
/// does: how often the event plays nothing.
pub(crate) fn event_silence(vfs: &dyn Vfs, scheme: &SchemeRef<SoundScheme>, event: &str) -> u32 {
    silence(vfs, scheme, event, 0)
}

fn silence(vfs: &dyn Vfs, scheme: &SchemeRef<SoundScheme>, event: &str, depth: usize) -> u32 {
    if depth > MAX_BASES {
        return 0;
    }
    let loaded;
    let scheme = match scheme {
        SchemeRef::None => return 0,
        SchemeRef::Embedded(s) => s.as_ref(),
        SchemeRef::External(path) => {
            let read = VfsPath::new(path)
                .and_then(|p| vfs.read(&p))
                .and_then(|b| SoundScheme::from_bytes(&b));
            match read {
                Ok(s) => {
                    loaded = s;
                    &loaded
                }
                Err(_) => return 0,
            }
        }
    };
    match scheme.event(event) {
        Some(e) if !e.alternatives.is_empty() => e
            .alternatives
            .iter()
            .filter(|a| a.platform_mask & PC != 0 && a.sound.is_none())
            .map(|a| u32::try_from(a.weight.max(0)).unwrap_or(0))
            .sum(),
        _ => silence(vfs, &scheme.base, event, depth + 1),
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
                    looped: a.flags & LOOPING != 0,
                    front_blend: a.flags & FRONT_BLEND != 0,
                })
            })
            .collect(),
        _ => lookup(vfs, &scheme.base, event, depth + 1),
    }
}

/// What an animation event asks to be heard.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum AnimCue {
    /// This event of the model's sound scheme.
    Scheme(String),
    /// This event of the scheme, said by the puppet itself: it comes from the one source its cries come from, so either cuts
    /// the other (T06-090; `psae_psstSoundSourceType` 0).
    Voice(String),
    /// A foot comes down (`SAnimEventStep`, `CAnimEventStep`): the ground's step sound, at the
    /// attachment slot of the model the event names (T06-035).
    Step(Option<String>),
}

/// A sound of an animation: `delay` seconds into `clip`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AnimSound {
    pub clip: String,
    pub delay: f32,
    pub cue: AnimCue,
    /// Heard in the first pass of a looping play only (`AnimEventFlags` bit 1).
    pub first_pass_only: bool,
    /// Heard when the clip plays forwards (not `AnimEventFlags` bit 4), and when it plays backwards, as a door's does while it
    /// shuts (not bit 2).
    pub forwards: bool,
    pub backwards: bool,
    /// How long the clip is, seconds.
    pub length: f32,
}

/// How long `animation` is, first frame to last, seconds.
fn length_of(animation: &Animation) -> f32 {
    ((animation.last_frame - animation.first_frame) as f32 * animation.seconds_per_frame).max(0.0)
}

/// Seconds from the first frame of `animation` to `event`.
fn delay_of(animation: &Animation, event: &AnimEvent) -> f32 {
    ((event.frame - animation.first_frame as f32) * animation.seconds_per_frame).max(0.0)
}

/// What `event` asks to be heard; `None` when it is no sound event.
fn cue_of(event: &AnimEvent) -> Option<AnimCue> {
    if event.class.ends_with("AnimEventStep") {
        let slot = event.name_param("aes_idAttachment");
        return Some(AnimCue::Step(slot.map(str::to_owned)));
    }
    let name = event
        .name_param("ssae_idSound")
        .filter(|_| event.class.ends_with("SoundAnimEvent"))?
        .to_owned();
    // T06-090: 0 is the puppet's voice, 1 the source of its moving loop, 2 any free one.
    let own_voice = event.param("psae_psstSoundSourceType") == Some(&EventValue::Int(0));
    Some(if own_voice {
        AnimCue::Voice(name)
    } else {
        AnimCue::Scheme(name)
    })
}

/// Every sound and footstep event in the animations of the model file `model` (T06-030,
/// T06-016: what a puppet's or a static model's animations sound like).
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
                let Some(cue) = cue_of(event) else {
                    continue;
                };
                out.push(AnimSound {
                    clip: animation.name.clone(),
                    delay: delay_of(animation, event),
                    cue,
                    first_pass_only: event.flags & 1 != 0,
                    forwards: event.flags & 4 == 0,
                    backwards: event.flags & 2 == 0,
                    length: length_of(animation),
                });
            }
        }
    }
    Ok(out)
}

/// Which of a weapon's animations is asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WeaponClip {
    Fire,
    Reload,
    Boring,
    /// While nothing is done with it: the bomb bird blinks (T06-069).
    Idle,
}

/// The cues of one animation of weapon `index` (module docs): empty when the weapon has no files, no model, no such animation or no sound
/// event in it.
pub(crate) fn weapon_cues(vfs: &dyn Vfs, index: u16, which: WeaponClip) -> Vec<Cue> {
    match try_weapon_cues(vfs, index, which) {
        Ok(cues) => cues,
        Err(why) => {
            tracing::warn!(weapon = index, ?which, "no weapon sound: {why}");
            Vec::new()
        }
    }
}

/// The file a stand-alone effect event names, as how to play it.
fn own_sound(event: &AnimEvent) -> Option<Alternative> {
    let number = |name, default: f32| match event.param(name) {
        Some(EventValue::Float(v)) => *v,
        _ => default,
    };
    match event.param("ae_pbsSound")? {
        EventValue::File(path) => Some(Alternative {
            path: path.clone(),
            weight: 1,
            volume: number("ae_fVolume", 1.0).clamp(0.0, 1.0),
            pitch: number("ae_fPitch", 1.0),
            variation: number("ae_fPitchRnd", 0.0),
            looped: false,
            front_blend: false,
        }),
        _ => None,
    }
}

/// The animation of `set` that is `which`.
fn weapon_animation(set: &AnimSet, which: WeaponClip) -> Option<&Animation> {
    let prefix = match which {
        WeaponClip::Fire => "fire",
        WeaponClip::Reload => "reload",
        WeaponClip::Boring => "boring",
        WeaponClip::Idle => "idle",
    };
    let named = || {
        set.animations
            .iter()
            .filter(|a| a.name.to_ascii_lowercase().starts_with(prefix))
    };
    if which != WeaponClip::Fire {
        // The one the view model plays: the first of the name.
        return named().next();
    }
    // The animation called `Fire`, else the first `Fire...` that has a sound event (the Colt's `Fire01` and `Fire02`; the plasma rifle's
    // `FireStart` and `FireEnd` have none, its sound is in `Fire`), else the first.
    let has_sound = |a: &&Animation| a.events.iter().any(|e| e.class == "CSamSoundAnimEvent");
    named()
        .find(|a| a.name.eq_ignore_ascii_case("fire"))
        .or_else(|| named().find(has_sound))
        .or_else(|| named().next())
}

/// What `event` of weapon `index`'s own model scheme plays, for a sound the weapon's code asks for by name and no animation carries (the sniper's
/// "Zoom", T09-015m): empty when the weapon has no files, no model or the scheme has no such event.
pub(crate) fn weapon_scheme_sound(vfs: &dyn Vfs, index: u16, event: &str) -> Vec<Alternative> {
    let read = || -> std::result::Result<Vec<Alternative>, String> {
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
        let scheme = model_scheme(&bytes).map_err(|e| format!("{model_path}: {e}"))?;
        Ok(event_alternatives(vfs, &scheme, event))
    };
    read().unwrap_or_else(|why| {
        tracing::warn!(weapon = index, event, "no weapon scheme sound: {why}");
        Vec::new()
    })
}

fn try_weapon_cues(
    vfs: &dyn Vfs,
    index: u16,
    which: WeaponClip,
) -> std::result::Result<Vec<Cue>, String> {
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
        let Some(animation) = weapon_animation(&set, which) else {
            continue;
        };
        let mut cues = Vec::new();
        for event in &animation.events {
            let (name, alternatives) = if event.class.ends_with("SoundAnimEvent") {
                let Some(name) = event.name_param("ssae_idSound") else {
                    continue;
                };
                (name.to_owned(), event_alternatives(vfs, &scheme, name))
            } else {
                (String::new(), own_sound(event).into_iter().collect())
            };
            if alternatives.is_empty() {
                continue;
            }
            cues.push(Cue {
                event: name,
                delay: delay_of(animation, event),
                length: length_of(animation),
                alternatives,
            });
        }
        return Ok(cues);
    }
    Ok(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T06-090: a sound event of source type 0 is the puppet's own voice, any other is not.
    #[test]
    fn a_sound_event_of_the_voice_source_is_the_puppet_s_voice() {
        use ss2_format_ans::EventParam;
        let event = |source: Option<i64>| {
            let param = |owner: &str, name: &str, value| EventParam {
                owner: owner.into(),
                name: name.into(),
                value,
            };
            let mut params = vec![param(
                "CSamSoundAnimEvent",
                "ssae_idSound",
                EventValue::Name("Roar".into()),
            )];
            params.extend(source.map(|s| {
                param(
                    "SPuppetSoundAnimEvent",
                    "psae_psstSoundSourceType",
                    EventValue::Int(s),
                )
            }));
            AnimEvent {
                class: "SPuppetSoundAnimEvent".into(),
                frame: 1.0,
                flags: 0,
                only_in_first_loop: false,
                params,
            }
        };
        let roar = || "Roar".to_owned();
        assert_eq!(cue_of(&event(Some(0))), Some(AnimCue::Voice(roar())));
        for other in [Some(1), Some(2), None] {
            assert_eq!(cue_of(&event(other)), Some(AnimCue::Scheme(roar())));
        }
    }

    /// T06-066: an alternative's flag 4 goes into how it is played.
    #[test]
    fn an_alternatives_flag_4_is_played_as_the_front_blend() {
        let alternative = |flags| SoundAlternative {
            weight: 1,
            sound: Some("Sounds/a.wav".into()),
            flags,
            pitch: 1.0,
            variation: 0.0,
            volume: 0.5,
            platform_mask: PC,
        };
        let scheme = SoundScheme {
            events: vec![SoundEvent {
                name: "BulletHit".into(),
                alternatives: vec![alternative(2), alternative(6)],
                platform_mask: PC,
            }],
            base: SchemeRef::None,
        };
        let vfs = ss2_vfs::MemoryVfs::new();
        let heard: Vec<bool> = in_scheme(&vfs, &scheme, "BulletHit", 0)
            .iter()
            .map(|a| a.params(0.5).front_blend)
            .collect();
        assert_eq!(heard, [false, true]);
    }
}
