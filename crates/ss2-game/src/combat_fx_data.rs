//! What the data says the effects of a fight look like (roadmap T04-054): device-free readers that turn the names of
//! [`crate::combat_fx`]'s events into `.pfx` files. Presentation data only; nothing here is part of the game's rules.
//!
//! **Where each effect comes from** (read in the decompiled game module and checked against the data; where it
//! differs from the roadmap's wording, this is what the code and the data say):
//!
//! * **A projectile's trail and explosion** are the events `Flying` and `Explosion` of the particle scheme in its
//!   **model's** custom data (`CBaseProjectileEntity::GetTrailEffect` and `SpawnExplosion`; both names are fixed in
//!   the code). `bp_idEffectType` does **not** select them: it names the event of the touched surface's material
//!   that a bursting projectile also plays (`CollisionCheck`; `Dust` in 3 files, empty in the rest).
//! * **A hitscan pellet** plays the `BulletHit` event of the material it meets (`hitscan-shot.md` section 5.1): the
//!   physical material of the level's collision surface, or of a puppet's default mechanism.
//! * **An exploding death** (`CPuppetEntity::DoExplode`) plays the event `Explode` of the puppet model's particle
//!   scheme (no retail puppet model has it) and destroys the entity, which plays the effects of the model's
//!   destruction configuration: its particle effects and its pieces' trails are read here, and the pieces themselves are thrown by
//!   the app's debris view.
//! * **A burning puppet** carries the global parameters' `ffp_pefPuppetFlame` on its bones (`CFlameEntity::AddFlame`),
//!   each flame sized `graph(puppet size) x random(min, max)`.

use std::collections::BTreeMap;

use ss2_core::math::{Quat, Vec3};
use ss2_format_ep::{EntityParams, ParamValue};
use ss2_format_mat::{ParticleScheme, PhysicalMaterial, SchemeRef};
use ss2_format_rsc::{Graph, ResourceDatabase};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

use crate::level_files;
use crate::weapon_data::{nth_member, player_weapon_indices, weapon_params_path};

/// The event of a projectile model's particle scheme that is its trail.
pub const TRAIL_EVENT: &str = "Flying";
/// The event that is its explosion.
pub const EXPLOSION_EVENT: &str = "Explosion";
/// The event of a puppet model's particle scheme played when it explodes.
pub const DEATH_EVENT: &str = "Explode";
/// The event of a surface material a pellet plays.
pub const BULLET_HIT_EVENT: &str = "BulletHit";

/// Where the projectile parameter files are.
const PROJECTILE_ROOT: &str = "Content/SeriousSam2/Databases/GenericProjectiles";
/// The disappear effect of a sinking corpse (`ggp_pcscCorpseSinkConfig`).
pub const CORPSE_DISAPPEAR: &str = "Content/SeriousSam2/Effects/Generic/Death/CorpseDisappear.pfx";
/// Its sound.
pub const CORPSE_DISAPPEAR_SOUND: &str = "Content/SeriousSam2/Sounds/Enemies/Common/Disappear.wav";
/// The global game parameters (the flames').
const GLOBAL_PARAMS: &str = "Content/SeriousSam2/Databases/GlobalGameParameters.rsc";
/// Deepest chain of base schemes followed.
const MAX_BASES: usize = 8;

/// One effect an event may play.
#[derive(Clone, Debug, PartialEq)]
pub struct Weighted {
    /// Relative probability.
    pub weight: i64,
    /// The `.pfx` file.
    pub effect: String,
    /// The stretch it is played at.
    pub scale: f32,
}

/// One of `alternatives` by weight, `roll` choosing; `None` when there is none with a weight.
#[must_use]
pub fn pick(alternatives: &[Weighted], roll: u64) -> Option<&Weighted> {
    let weight = |a: &Weighted| u64::try_from(a.weight).unwrap_or(0);
    let total: u64 = alternatives.iter().map(weight).sum();
    let mut left = roll.checked_rem(total)?;
    for a in alternatives {
        if left < weight(a) {
            return Some(a);
        }
        left -= weight(a);
    }
    None
}

fn read(vfs: &dyn Vfs, path: &str) -> Result<Vec<u8>, String> {
    let vpath = VfsPath::new(path).map_err(|e| format!("{path}: {e}"))?;
    vfs.read(&vpath).map_err(|e| format!("{path}: {e}"))
}

/// The effects event `name` plays in `scheme` or in its bases (a `.scp` file is read through `vfs`).
fn event_effects(
    vfs: &dyn Vfs,
    scheme: &SchemeRef<ParticleScheme>,
    name: &str,
    depth: usize,
) -> Vec<Weighted> {
    if depth > MAX_BASES {
        return Vec::new();
    }
    let file;
    let scheme = match scheme {
        SchemeRef::None => return Vec::new(),
        SchemeRef::Embedded(s) => s.as_ref(),
        SchemeRef::External(path) => {
            match read(vfs, path)
                .and_then(|b| ParticleScheme::from_bytes(&b).map_err(|e| format!("{path}: {e}")))
            {
                Ok(s) => {
                    file = s;
                    &file
                }
                Err(e) => {
                    tracing::warn!("particle scheme: {e}");
                    return Vec::new();
                }
            }
        }
    };
    match scheme.event(name) {
        Some(e) => e
            .alternatives
            .iter()
            .filter_map(|a| {
                Some(Weighted {
                    weight: a.weight,
                    effect: a.effect.clone()?,
                    scale: 1.0,
                })
            })
            .collect(),
        None => event_effects(vfs, &scheme.base, name, depth + 1),
    }
}

/// The effects event `name` of the particle scheme of the model file `bytes` plays (a weapon's or a puppet's
/// animation asks for it by name); empty when the model has no such event.
///
/// # Errors
/// The model's scheme does not decode.
pub fn model_effects(vfs: &dyn Vfs, bytes: &[u8], name: &str) -> Result<Vec<Weighted>, String> {
    Ok(ModelEffects::read(bytes)?.event(vfs, name))
}

/// The particle scheme of a model file, for whoever asks it for more than one event ([`model_effects`]).
#[derive(Clone, Debug)]
pub struct ModelEffects(SchemeRef<ParticleScheme>);

impl ModelEffects {
    /// Read it from the model file `bytes`.
    ///
    /// # Errors
    /// The model's scheme does not decode.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        ParticleScheme::of_model(bytes)
            .map(Self)
            .map_err(|e| format!("particle scheme: {e}"))
    }

    /// The effects the event `name` plays; empty when the model has no such event.
    #[must_use]
    pub fn event(&self, vfs: &dyn Vfs, name: &str) -> Vec<Weighted> {
        event_effects(vfs, &self.0, name, 0)
    }
}

/// What one projectile parameter file's projectile looks like.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectileVisual {
    /// The projectile's model.
    pub model: String,
    /// Its trail (empty: none).
    pub trail: Vec<Weighted>,
    /// Its explosion (empty: none).
    pub explosion: Vec<Weighted>,
    /// The model's stretch at fire power 0 and 1 (`bp_fStretch`, `bp_fStretchMax`): the trail is stretched by it.
    pub stretch: (f32, f32),
    /// `bp_idEffectType`: the event of the touched surface's material it also plays; empty for none.
    pub surface_event: String,
    /// `bp_bUpwardProjectile`: a steering projectile's model keeps its up upwards.
    pub upward: bool,
    /// `bp_bHorizontalProjectile`: the model is level whatever the launch's pitch.
    pub horizontal: bool,
    /// `bp_vMinRandomRotation` and `Max`: the bounds of the random spin, degrees per second as heading, pitch and
    /// bank.
    pub spin: (Vec3, Vec3),
}

impl ProjectileVisual {
    /// The trail's stretch at fire power `power`.
    #[must_use]
    pub fn stretch_at(&self, power: f32) -> f32 {
        let (zero, one) = self.stretch;
        let s = zero + (one - zero) * power.clamp(0.0, 1.0);
        if s.is_finite() && s > 0.0 { s } else { 1.0 }
    }
}

/// What the projectile of the parameter file at `path` looks like.
///
/// # Errors
/// The file or its model cannot be read or decoded, or it names no model.
pub fn projectile_visual(vfs: &dyn Vfs, path: &str) -> Result<ProjectileVisual, String> {
    const OWNER: &str = "SBaseProjectileParams";
    let ep = EntityParams::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?;
    let member = |pos| nth_member(&ep.root, OWNER, pos);
    let model = member(0)
        .and_then(ParamValue::as_file)
        .ok_or_else(|| format!("{path}: no bp_pmcModel"))?
        .to_string();
    let number = |pos, default: f32| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .map_or(default, |v| v as f32)
    };
    let zero = number(7, 1.0);
    // A maximum of 0 is "the same" (the data's pairs, `projectile-classes.md` section 4).
    let one = Some(number(8, zero)).filter(|v| *v > 0.0).unwrap_or(zero);
    let surface_event = match member(41) {
        Some(ParamValue::Ident(i)) => i.clone(),
        _ => String::new(),
    };
    let flag = |pos| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .is_some_and(|v| v != 0.0)
    };
    let vector = |pos| {
        let Some(ParamValue::Object(v)) = member(pos) else {
            return Vec3::ZERO;
        };
        let axis = |i: usize| {
            let value = v.members.get(i).and_then(|m| m.value.as_f64());
            value.map_or(0.0, |a| a as f32)
        };
        Vec3::new(axis(0), axis(1), axis(2))
    };
    let scheme = ParticleScheme::of_model(&read(vfs, &model)?)
        .map_err(|e| format!("{model}: particle scheme: {e}"))?;
    Ok(ProjectileVisual {
        trail: event_effects(vfs, &scheme, TRAIL_EVENT, 0),
        explosion: event_effects(vfs, &scheme, EXPLOSION_EVENT, 0),
        model,
        stretch: (zero, one),
        surface_event,
        upward: flag(29),
        horizontal: flag(4),
        spin: (vector(5), vector(6)),
    })
}

/// How far a sound is heard: full volume to `hot_spot`, silent from `fall_off`, metres.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SoundRange {
    /// Full volume to here.
    pub hot_spot: f32,
    /// Silent from here.
    pub fall_off: f32,
}

/// How far a puppet's own sounds, its moving sounds and its footsteps are heard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PuppetSoundRanges {
    /// The puppet's own sounds (shots, cries, swings).
    pub puppet: SoundRange,
    /// Its footsteps.
    pub step: SoundRange,
    /// Its moving and not-moving loops.
    pub moving: SoundRange,
}

/// What one puppet parameter file says of those ranges (`SPuppetEffectParams`); what it does not
/// say is the global parameters' (`docs/re/puppet-record-members.md` section 6.2).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PuppetSoundOverrides {
    /// Hot spot and fall-off of the puppet sounds.
    pub puppet: [Option<f32>; 2],
    /// Hot spot and fall-off of the step sounds.
    pub step: [Option<f32>; 2],
    /// Hot spot and fall-off of the moving sounds.
    pub moving: [Option<f32>; 2],
}

impl PuppetSoundOverrides {
    /// The ranges of an `evil` puppet (`gpp_psr`) or any other (`gpp_psrOther`).
    #[must_use]
    pub fn ranges(&self, evil: bool) -> PuppetSoundRanges {
        let of = |over: [Option<f32>; 2], hot_spot: f32, fall_off: f32| SoundRange {
            hot_spot: over[0].unwrap_or(hot_spot),
            fall_off: over[1].unwrap_or(fall_off),
        };
        let (fall_off, step_hot_spot) = if evil { (150.0, 1.0) } else { (50.0, 5.0) };
        PuppetSoundRanges {
            puppet: of(self.puppet, 10.0, fall_off),
            step: of(self.step, step_hot_spot, 25.0),
            moving: if evil {
                of(self.moving, 5.0, 125.0)
            } else {
                of(self.moving, 10.0, 50.0)
            },
        }
    }
}

/// The sound ranges the puppet parameter file at `params_path` sets (a negative value is "the
/// global default"); none when it cannot be read.
#[must_use]
pub fn puppet_sound_overrides(vfs: &dyn Vfs, params_path: &str) -> PuppetSoundOverrides {
    let Ok(ep) = level_files::params(vfs, params_path) else {
        return PuppetSoundOverrides::default();
    };
    let number = |name: &str| {
        deep_member(&ep.root, name)
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .filter(|v| *v >= 0.0)
    };
    PuppetSoundOverrides {
        puppet: [
            number("pfx_fPuppetSoundsHotSpot"),
            number("pfx_fPuppetSoundsFallOff"),
        ],
        step: [
            number("pfx_fStepSoundsHotSpot"),
            number("pfx_fStepSoundsFallOff"),
        ],
        moving: [
            number("pfx_fMovingSoundsHotSpot"),
            number("pfx_fMovingSoundsFallOff"),
        ],
    }
}

/// The size of the splash a puppet's step makes (`pfx_fStepEffectStretch`, T07-065): the parameter file's, or
/// 1 when it sets none (a negative value means "the global default", which is not read: **stand-in**, 1).
#[must_use]
pub fn puppet_step_stretch(vfs: &dyn Vfs, params_path: &str) -> f32 {
    puppet_number(vfs, params_path, "pfx_fStepEffectStretch")
        .filter(|v| *v >= 0.0)
        .unwrap_or(1.0)
}

/// The scheme events of a puppet model that play while it lives (`SpawnAlliveEffects`): `Alive` at the model, and
/// `Alive01` to `Alive05` each at the model's attachment of that name.
pub const ALIVE_EVENTS: [&str; 6] = [
    "Alive", "Alive01", "Alive02", "Alive03", "Alive04", "Alive05",
];

/// How big the effect `Alive` of a living puppet is: `pfx_fAliveEffectStretch` and `pfx_fAliveEffectPower` of its
/// parameter file (1 each when it sets none, or one that is not a positive number: **stand-in**, the original's
/// negative "global default" is not read).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AliveLook {
    /// How much the effect is stretched.
    pub stretch: f32,
    /// Its power; the particle system has no such knob yet, so nothing plays by it.
    pub power: f32,
}

impl Default for AliveLook {
    fn default() -> Self {
        Self {
            stretch: 1.0,
            power: 1.0,
        }
    }
}

/// The alive effect's size for the puppet of the parameter file at `params_path`.
#[must_use]
pub fn puppet_alive_look(vfs: &dyn Vfs, params_path: &str) -> AliveLook {
    let mut ep = None;
    let mut number = |name: &str| {
        let ep = ep.get_or_insert_with(|| level_files::params(vfs, params_path).ok());
        ep.as_ref()
            .and_then(|ep| deep_member(&ep.root, name))
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(1.0)
    };
    AliveLook {
        stretch: number("pfx_fAliveEffectStretch"),
        power: number("pfx_fAliveEffectPower"),
    }
}

/// A finite number member of a puppet's parameter file.
fn puppet_number(vfs: &dyn Vfs, params_path: &str, name: &str) -> Option<f32> {
    level_files::params(vfs, params_path)
        .ok()
        .and_then(|ep| {
            deep_member(&ep.root, name)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
        })
        .filter(|v| v.is_finite())
}

/// The member called `name` of `object` or of an object it holds.
fn deep_member<'a>(object: &'a ss2_format_ep::ParamObject, name: &str) -> Option<&'a ParamValue> {
    object.find(name).or_else(|| {
        object.members.iter().find_map(|m| match &m.value {
            ParamValue::Object(inner) => deep_member(inner, name),
            _ => None,
        })
    })
}

/// The global defaults of a projectile's flying sound (`ggp_fProjectileDefFlyingSound*`).
const FLYING_RANGE: SoundRange = SoundRange {
    hot_spot: 1.0,
    fall_off: 30.0,
};
/// The global defaults of its explosion's (`ggp_fProjectileDefExplodeSound*`).
const EXPLODE_RANGE: SoundRange = SoundRange {
    hot_spot: 1.0,
    fall_off: 90.0,
};

/// What one projectile parameter file's projectile sounds like (T06-030): the events [`TRAIL_EVENT`] (a loop
/// while it flies) and [`EXPLOSION_EVENT`] of the **sound** scheme of `model`, heard as far as the file says.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectileSounds {
    /// The projectile's model.
    pub model: String,
    /// The flying loop's range.
    pub flying: SoundRange,
    /// The explosion's range.
    pub explosion: SoundRange,
    /// `bp_idEffectType`: the event of the touched surface's material it also plays; empty for none.
    pub surface_event: String,
}

/// What the projectile of the parameter file at `path` sounds like.
///
/// # Errors
/// The file cannot be read or decoded, or it names no model.
pub fn projectile_sounds(vfs: &dyn Vfs, path: &str) -> Result<ProjectileSounds, String> {
    const OWNER: &str = "SBaseProjectileParams";
    let ep = EntityParams::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?;
    let member = |pos| nth_member(&ep.root, OWNER, pos);
    let model = member(0)
        .and_then(ParamValue::as_file)
        .ok_or_else(|| format!("{path}: no bp_pmcModel"))?
        .to_string();
    // A negative value is "the global default".
    let number = |pos, default: f32| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .map(|v| v as f32)
            .filter(|v| *v >= 0.0)
            .unwrap_or(default)
    };
    let range = |fall_off, hot_spot, default: SoundRange| SoundRange {
        fall_off: number(fall_off, default.fall_off),
        hot_spot: number(hot_spot, default.hot_spot),
    };
    Ok(ProjectileSounds {
        model,
        flying: range(42, 43, FLYING_RANGE),
        explosion: range(44, 45, EXPLODE_RANGE),
        surface_event: match member(41) {
            Some(ParamValue::Ident(i)) => i.clone(),
            _ => String::new(),
        },
    })
}

/// Every projectile parameter file there is: those under the projectile database folder and those the player's
/// weapons name, each once, sorted.
#[must_use]
pub fn projectile_files(vfs: &dyn Vfs) -> Vec<String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    let mut add = |path: &str| {
        found
            .entry(path.to_ascii_lowercase())
            .or_insert_with(|| path.to_string());
    };
    let mut folders: Vec<VfsPath> = VfsPath::new(PROJECTILE_ROOT).into_iter().collect();
    while let Some(folder) = folders.pop() {
        for entry in vfs.list(&folder).unwrap_or_default() {
            let Ok(path) = folder.join(&entry.name) else {
                continue;
            };
            if entry.kind == EntryKind::Dir {
                folders.push(path);
            } else if path.extension() == Some("ep") {
                add(path.as_str());
            }
        }
    }
    for index in player_weapon_indices() {
        for deathmatch in [false, true] {
            let Some(path) = weapon_params_path(index, deathmatch) else {
                continue;
            };
            let Some(ep) = vfs
                .read(&path)
                .ok()
                .and_then(|b| EntityParams::from_bytes(&b).ok())
            else {
                continue;
            };
            if let Some(projectile) =
                nth_member(&ep.root, "SBaseWeaponParams", 21).and_then(ParamValue::as_file)
            {
                add(projectile);
            }
        }
    }
    found.into_values().collect()
}

/// What the events of a physical material play.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SurfaceEffects {
    /// Event name (lower case) to its effects.
    events: BTreeMap<String, Vec<Weighted>>,
}

impl SurfaceEffects {
    /// The effects of a material given by hand: each event and what it plays.
    #[must_use]
    pub fn from_events<'a>(events: impl IntoIterator<Item = (&'a str, Vec<Weighted>)>) -> Self {
        Self {
            events: events
                .into_iter()
                .map(|(name, effects)| (name.to_ascii_lowercase(), effects))
                .collect(),
        }
    }

    /// What `event` plays (empty: nothing; names compare without regard to case).
    #[must_use]
    pub fn event(&self, event: &str) -> &[Weighted] {
        self.events
            .get(&event.to_ascii_lowercase())
            .map_or(&[], Vec::as_slice)
    }

    /// Every effect file any event names.
    pub fn files(&self) -> impl Iterator<Item = &str> {
        self.events.values().flatten().map(|w| w.effect.as_str())
    }
}

/// What the physical material at `path` (`.mat`) plays.
///
/// # Errors
/// The material cannot be read or decoded.
pub fn surface_effects(vfs: &dyn Vfs, path: &str) -> Result<SurfaceEffects, String> {
    let material =
        PhysicalMaterial::from_bytes(&read(vfs, path)?).map_err(|e| format!("{path}: {e}"))?;
    let mut names = Vec::new();
    collect_events(vfs, &material.particle_scheme, &mut names, 0);
    let events = names
        .into_iter()
        .map(|n| {
            let effects = event_effects(vfs, &material.particle_scheme, &n, 0);
            (n.to_ascii_lowercase(), effects)
        })
        .collect();
    Ok(SurfaceEffects { events })
}

/// The physical material (`.mat` path) that a hit on the model file `model_path` meets (a prop, a door or a
/// mover's part): that of its default mechanism template ([`ss2_format_mdl::mechanism_material`]). `None` when the
/// model names none or cannot be read.
#[must_use]
pub fn model_surface(vfs: &dyn Vfs, model_path: &str) -> Option<String> {
    let bytes = read(vfs, model_path).ok()?;
    ss2_format_mdl::mechanism_material(&bytes, &|path| read(vfs, path).ok())
}

/// The event names of `scheme` and its embedded bases.
fn collect_events(
    vfs: &dyn Vfs,
    scheme: &SchemeRef<ParticleScheme>,
    out: &mut Vec<String>,
    depth: usize,
) {
    if depth > MAX_BASES {
        return;
    }
    let mut of = |s: &ParticleScheme| {
        out.extend(s.events.iter().map(|e| e.name.clone()));
        collect_events(vfs, &s.base, out, depth + 1);
    };
    match scheme {
        SchemeRef::None => {}
        SchemeRef::Embedded(s) => of(s),
        SchemeRef::External(path) => {
            if let Ok(s) = read(vfs, path)
                .and_then(|b| ParticleScheme::from_bytes(&b).map_err(|e| e.to_string()))
            {
                of(&s);
            }
        }
    }
}

/// One effect of an exploding death: one of the alternatives, at a placement in the model.
#[derive(Clone, Debug, PartialEq)]
pub struct BurstEffect {
    /// What may play, each with its stretch.
    pub alternatives: Vec<Weighted>,
    /// Where in the model.
    pub translation: Vec3,
    /// Turned how.
    pub rotation: Quat,
    /// How it is spread round that placement (T04-058: a point, or a box, a line or a sphere of places).
    pub spread: ss2_format_mdl::Spread,
}

/// What a puppet looks like when shot and when it explodes.
#[derive(Clone, Debug, PartialEq)]
pub struct PuppetEffects {
    /// Its model.
    pub model: String,
    /// The physical material of its default mechanism (what a pellet meets).
    pub surface: Option<String>,
    /// What plays when it explodes.
    pub death: Vec<BurstEffect>,
    /// Its model's `UnderWaterBubbles` effects (T09-410).
    pub bubbles: Vec<Weighted>,
    /// Its model's `Drown` effects.
    pub drown: Vec<Weighted>,
    /// What trails the pieces it bursts into.
    pub trails: Vec<String>,
    /// How high over its feet its model's box ends at stretch 1, metres: what the flames' size grows
    /// with (T09-350; not how tall the box is, which may begin above or below the feet).
    pub top: f32,
}

/// What the puppet of the parameter file at `params_path` looks like when shot and when it explodes.
///
/// # Errors
/// The file names no readable model.
pub fn puppet_effects(vfs: &dyn Vfs, params_path: &str) -> Result<PuppetEffects, String> {
    let model = crate::model_clips::puppet_model_path(vfs, params_path)
        .ok_or_else(|| format!("{params_path}: no puppet model"))?;
    let bytes = read(vfs, &model)?;
    let surface = ss2_format_mdl::mechanism_material(&bytes, &|path| read(vfs, path).ok());
    let mut death = Vec::new();
    let (mut bubbles, mut drown) = (Vec::new(), Vec::new());
    match ParticleScheme::of_model(&bytes) {
        Ok(scheme) => {
            bubbles = event_effects(vfs, &scheme, "UnderWaterBubbles", 0);
            drown = event_effects(vfs, &scheme, "Drown", 0);
            let alternatives = event_effects(vfs, &scheme, DEATH_EVENT, 0);
            if !alternatives.is_empty() {
                death.push(BurstEffect {
                    alternatives,
                    translation: Vec3::ZERO,
                    rotation: Quat::IDENTITY,
                    spread: ss2_format_mdl::Spread::Point,
                });
            }
        }
        Err(e) => tracing::warn!(model, "particle scheme: {e}"),
    }
    let configs = ss2_format_mdl::destruction_particles(&bytes)
        .map_err(|e| format!("{model}: destruction: {e}"))?;
    let mut trails = Vec::new();
    if let Some(config) = configs.into_iter().find(|c| c.is_for_pc()) {
        trails.extend(
            config
                .debris
                .iter()
                .flat_map(|d| &d.alternatives)
                .filter_map(|a| a.trail.clone()),
        );
        // A distribution on a bone is played at its offset from the model: no enemy or animal model has one.
        death.extend(config.particles.into_iter().filter_map(|p| {
            let alternatives: Vec<Weighted> = p
                .alternatives
                .into_iter()
                .filter_map(|a| {
                    Some(Weighted {
                        weight: a.weight,
                        effect: a.effect?,
                        scale: a.scale,
                    })
                })
                .collect();
            (!alternatives.is_empty()).then_some(BurstEffect {
                alternatives,
                translation: p.translation,
                rotation: p.rotation,
                spread: p.spread,
            })
        }));
    }
    let top = crate::props::read_model(&bytes).map_or(0.0, |m| box_top(m.max));
    Ok(PuppetEffects {
        model,
        surface,
        death,
        bubbles,
        drown,
        trails,
        top,
    })
}

/// [`PuppetEffects::top`] of a model whose stored box has its upper corner at `max`.
fn box_top(max: Vec3) -> f32 {
    if max.y.is_finite() {
        max.y.max(0.0)
    } else {
        0.0
    }
}

/// How the flames on a burning puppet look (`ggp_ffpFlamerFlameParams`).
#[derive(Clone, Debug, PartialEq)]
pub struct FlameLook {
    /// `ffp_pefPuppetFlame`.
    pub effect: String,
    /// `ffp_pefModelFlame`: the flame where a flame touched what is not a puppet (T09-328).
    pub model_effect: Option<String>,
    /// `ffp_fMinFlameSize`.
    pub min_size: f32,
    /// `ffp_fMaxFlameSize`.
    pub max_size: f32,
    /// The value of `ffp_ghFlameSizeMultiplierOverPuppetSize`.
    pub multiplier: f32,
    /// The points of its graph over the puppet's size.
    pub graph: Vec<[f32; 2]>,
}

impl FlameLook {
    /// The stretch of a flame on a puppet whose box ends `size` metres up, `roll` (0 to 1) choosing between the smallest and the
    /// largest. The graph is a step-up graph (`CStepUpGraph`): a straight ramp from its first point to its second,
    /// flat before the first and after the second; points beyond those two are not read (T09-328, read in the
    /// original's evaluation, which uses the first two only).
    #[must_use]
    pub fn size(&self, size: f32, roll: f32) -> f32 {
        let graph = match self.graph.as_slice() {
            [] => 1.0,
            [only] => only[1],
            [[x0, y0], [x1, y1], ..] => {
                if size >= *x1 {
                    *y1
                } else if size > *x0 && x1 > x0 {
                    y0 + (y1 - y0) * (size - x0) / (x1 - x0)
                } else {
                    *y0
                }
            }
        };
        let own = self.min_size + (self.max_size - self.min_size) * roll.clamp(0.0, 1.0);
        let s = self.multiplier * graph * own;
        if s.is_finite() && s > 0.0 { s } else { 1.0 }
    }
}

/// How the flames look, from the global game parameters.
///
/// # Errors
/// The file cannot be read or has no flame parameters.
pub fn flame_look(vfs: &dyn Vfs) -> Result<FlameLook, String> {
    const OWNER: &str = "CFlamerFlameParams";
    let db = ResourceDatabase::from_bytes(&read(vfs, GLOBAL_PARAMS)?)
        .map_err(|e| format!("{GLOBAL_PARAMS}: {e}"))?;
    let flame = db
        .root
        .find("ggp_ffpFlamerFlameParams")
        .and_then(ParamValue::as_object)
        .ok_or("no ggp_ffpFlamerFlameParams")?;
    let member = |pos| nth_member(flame, OWNER, pos);
    let number = |pos, default: f32| {
        member(pos)
            .and_then(ParamValue::as_f64)
            .map_or(default, |v| v as f32)
    };
    let holder = member(5).and_then(ParamValue::as_object);
    Ok(FlameLook {
        effect: member(0)
            .and_then(ParamValue::as_file)
            .ok_or("no ffp_pefPuppetFlame")?
            .to_string(),
        model_effect: member(1).and_then(ParamValue::as_file).map(str::to_string),
        min_size: number(3, 1.0),
        max_size: number(4, 1.0),
        multiplier: holder
            .and_then(|h| h.find("gh_fValue"))
            .and_then(ParamValue::as_f64)
            .map_or(1.0, |v| v as f32),
        graph: holder
            .and_then(|h| h.find("gh_pgrGraph"))
            .and_then(Graph::from_value)
            .map(|g| g.points)
            .unwrap_or_default(),
    })
}

/// The burning sound of a flame entity, `ffp_pbsFlameBurning` of the global parameters (T09-015l): started with
/// the entity on its puppet and stopped when it is deleted. `None` when the file cannot be read or names none.
#[must_use]
pub fn flame_sound(vfs: &dyn Vfs) -> Option<String> {
    let db = ResourceDatabase::from_bytes(&read(vfs, GLOBAL_PARAMS).ok()?).ok()?;
    let flame = db
        .root
        .find("ggp_ffpFlamerFlameParams")
        .and_then(ParamValue::as_object)?;
    nth_member(flame, "CFlamerFlameParams", 2)
        .and_then(ParamValue::as_file)
        .map(str::to_string)
}

#[cfg(test)]
#[path = "combat_fx_data_tests.rs"]
mod tests;
