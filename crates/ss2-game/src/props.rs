//! Placed props that break (T09-084): what a prop's model says about its destruction, and the rules
//! that turn damage into a break.
//!
//! A prop (`SPropEntity`, 1,726 placed in 32 worlds: crates, barrels, ...) is a free physical
//! object whose **health lives in its model**, not in its record: the model's destruction holder
//! (`CModelConfiguration.14`, `destruction.md`) lists configurations, the first one that applies to
//! the PC carries `CModelDestructionCustomData` (`mdcd_slHealth`, `mdcd_mbtBodyType`) and
//! optionally a **substitute model** the prop turns into when it breaks (a chain of phases such as
//! `phase_01`, `phase_02`; 147 of the 224 substitutes have a holder of their own). Read in the
//! decompiled game code: the prop's `OnReceiveDamage` and `ExecuteDestruction`, the shared model
//! damage routine behind them (health, accumulation, the damage multipliers) and the one phase of
//! `DestroyOnePhaseLoop`; the spec pages [`docs/re/destruction.md`](../../../docs/re/destruction.md)
//! and `worldcontent-models-props.md` agree where they speak (the run-time rules are marked open
//! there: **this module is where they are read**).
//!
//! # The damage rule ([`Accumulator::receive`])
//!
//! 1. A hit's amount is scaled by a **body-type table** ([`body_multiplier`]: the model's body type
//!    against the damage type: 0 where the body is immune, 1.5 for a few, else 1) and by the global
//!    damage multipliers (`CDamageMultipliers`: cutting 0.25, explosion kinds 1.5, kicking kinds 2,
//!    and **6 when the dealer is not the player**), truncated to a whole number.
//! 2. The damage **accumulates** while hits follow each other within **0.15 s**; a longer gap
//!    starts the sum afresh (a slow pistol never breaks a crate of health 100; a shotgun blast
//!    does, and so does a minigun).
//! 3. The prop breaks when its health is **below** the sum (health -1 breaks at once); the sum then
//!    starts over.
//! 4. A break by one of the kinds [`breaks_every_phase`] names (kicking, cutting, crushing, abyss,
//!    shockwave) goes through **every** remaining phase at once; any other break one phase.
//!
//! # A break ([`crate::entities::GameplayWorld::sync_deaths`])
//!
//! The death spawner fires (once: [`crate::entities::GameplayWorld::death_spawn`]); the prop turns
//! into its substitute model, whose own destruction data is what the next hits are measured
//! against; without a substitute it is **hidden and loses its collision**. Debris, particles,
//! sounds and the camera shake of the configuration are T09-065 and not made here.
//!
//! # Stand-ins
//!
//! * A prop collides with the hulls of its model's mechanism where the level put it
//!   ([`crate::prop_hulls`], T09-145). Only a hull of a fixed part stops the walking player; a hull
//!   with a body blocks and is pushed in the original (T09-124).
//! * A substitute model stored inside the model file (4 of 224) cannot be drawn here: the prop is
//!   hidden for it.

use ss2_core::math::Vec3;
use ss2_format_mdl::Model;
use ss2_meta::{Container, Decoded, Struct, Value};
use ss2_vfs::{Vfs, VfsPath};

use crate::projectile::DamageType;

/// How long after a hit the next one still adds to the damage sum, seconds.
pub const ACCUMULATION_WINDOW: f32 = 0.15;
/// `msr_fCuttingDamageMultiplier` of `CDamageMultipliers`.
pub const CUTTING_MULTIPLIER: f32 = 0.25;
/// `msr_fExplosionDamageMultiplier`.
pub const EXPLOSION_MULTIPLIER: f32 = 1.5;
/// `msr_fKickingDamageMultiplier`.
pub const KICKING_MULTIPLIER: f32 = 2.0;
/// `msr_fNonPlayerVSModelDamageMultiplier`: what a puppet's hit counts for against a model.
pub const NON_PLAYER_MULTIPLIER: f32 = 6.0;

/// What the model's first configuration for the PC says about a break.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Custom {
    /// The damage dealt around the model when it breaks (`mdcd_slRangeDamage`).
    pub range: Option<RangeDamage>,
    /// `mdcd_slHealth`: the sum of damage above which the prop breaks (-1: any hit).
    pub health: i32,
    /// `mdcd_mbtBodyType` (`ModelBodyType` 0 to 6): which damage types the body shrugs off.
    pub body_type: u32,
}

/// The damage a breaking model deals around itself (`mdcd_slRangeDamage` and its companions).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct RangeDamage {
    /// The damage at the middle (`mdcd_slRangeDamage`).
    pub damage: f32,
    /// Full damage up to here, metres (`mdcd_fDamageHotSpot`).
    pub hot_spot: f32,
    /// No damage from here on, metres (`mdcd_fDamageFalloff`).
    pub falloff: f32,
    /// `mdcd_fForceImpulse`.
    pub impulse: f32,
    /// `mdcd_fForceImpulseUpRatio`.
    pub up_ratio: f32,
}

/// Where a break leads.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Substitute {
    /// The model has no substitute: a break hides the prop.
    None,
    /// An external `.mdl`, the next phase.
    Model(String),
    /// A helper configuration of the file that has a mesh: not drawn here (no retail model has one: T09-470
    /// found the four that store a substitute inside the file break into nothing).
    Embedded,
}

/// One model's destruction data (module docs): the first configuration that applies to the PC.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModelDestruction {
    /// The model's bounding box, model space.
    pub min: Vec3,
    /// See [`Self::min`].
    pub max: Vec3,
    /// The health and body type; `None` when the model cannot take damage (no holder, no
    /// configuration for the PC, or a configuration without custom data).
    pub custom: Option<Custom>,
    /// What a break turns the model into.
    pub substitute: Substitute,
    /// The model has a destruction configuration for the PC (without one nothing breaks it).
    pub breakable: bool,
}

fn member<'v>(decoded: &Decoded, s: &'v Struct, owner: &str, name: &str) -> Option<&'v Value> {
    decoded.types.member(s, owner, name)
}

fn struct_of(decoded: &Decoded, id: u32) -> Option<&Struct> {
    decoded.object(id)?.value.as_struct()
}

/// Read what a `.mdl` file says about its destruction ([`ModelDestruction`]); `None` for a file
/// that is not a readable model.
#[must_use]
pub fn read_model(bytes: &[u8]) -> Option<ModelDestruction> {
    let container = Container::parse(bytes).ok()?;
    let decoded = container.decode_objects().ok()?;
    read_object(&container, &decoded, main_configuration(&decoded)?)
}

/// The model configuration a `.mdl` file is about.
fn main_configuration(decoded: &Decoded) -> Option<u32> {
    let main = decoded.objects.iter().find(|o| {
        decoded.types.type_name(o.type_id) == Some("CModelConfiguration")
            && o.value.as_struct().is_some_and(|s| {
                member(decoded, s, "CResource", "1").and_then(Value::as_i64) == Some(1)
            })
    })?;
    Some(main.id)
}

/// The first destruction configuration of a model configuration whose platform mask has the PC bit (`destruction.md`:
/// bit 0).
fn pc_destruction<'d>(decoded: &'d Decoded, configuration: &Struct) -> Option<&'d Struct> {
    let holder = member(decoded, configuration, "CModelConfiguration", "14")
        .and_then(Value::as_ref_id)
        .and_then(|id| struct_of(decoded, id))?;
    let Some(Value::List(configs)) = member(decoded, holder, "CDestructionHolder", "1") else {
        return None;
    };
    configs
        .iter()
        .filter_map(Value::as_ref_id)
        .filter_map(|id| struct_of(decoded, id))
        .find(|c| {
            member(decoded, c, "CDestructionConfig", "9")
                .and_then(Value::as_i64)
                .is_none_or(|mask| mask & 1 != 0)
        })
}

/// The animations a model that breaks has its next phase play (T09-906, `docs/re/destruction.md`), by name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BreakClips {
    /// Once, from the moment it breaks.
    pub shake: Option<String>,
    /// For ever from the same moment on, under the other.
    pub sway: Option<String>,
}

impl BreakClips {
    /// Whether the next phase stands still.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shake.is_none() && self.sway.is_none()
    }
}

/// What the destruction configuration of [`read_object`] says its next phase plays.
fn break_clips(container: &Container<'_>, decoded: &Decoded, configuration: u32) -> BreakClips {
    let config = decoded
        .object(configuration)
        .and_then(|o| o.value.as_struct())
        .and_then(|s| pc_destruction(decoded, s));
    let named = |name: &str| {
        let Some(Value::Ident(i)) = member(decoded, config?, "CDestructionConfig", name) else {
            return None;
        };
        let clip = container.ident(*i).filter(|clip| !clip.is_empty())?;
        Some(clip.to_string())
    };
    BreakClips {
        shake: named("5"),
        sway: named("8"),
    }
}

/// [`read_model`] of the model configuration `configuration` of a decoded file (T09-154: a model
/// stored in a world).
#[must_use]
pub(crate) fn read_object(
    container: &Container<'_>,
    decoded: &Decoded,
    configuration: u32,
) -> Option<ModelDestruction> {
    let s = decoded.object(configuration)?.value.as_struct()?;
    let corner = |box3: &Struct, i: &str| {
        member(decoded, box3, "Box3f", i)
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32
    };
    let bounds = member(decoded, s, "CModelConfiguration", "1").and_then(Value::as_struct)?;
    let min = Vec3::new(
        corner(bounds, "1"),
        corner(bounds, "2"),
        corner(bounds, "3"),
    );
    let max = Vec3::new(
        corner(bounds, "4"),
        corner(bounds, "5"),
        corner(bounds, "6"),
    );
    let mut out = ModelDestruction {
        min,
        max,
        custom: None,
        substitute: Substitute::None,
        breakable: false,
    };
    let Some(config) = pc_destruction(decoded, s) else {
        return Some(out);
    };
    out.breakable = true;
    out.custom = member(decoded, config, "CDestructionConfig", "4")
        .and_then(Value::as_ref_id)
        .and_then(|id| struct_of(decoded, id))
        .map(|c| Custom {
            range: range_damage(decoded, c),
            health: member(decoded, c, "CModelDestructionCustomData", "mdcd_slHealth")
                .and_then(Value::as_i64)
                .map_or(-1, |v| v as i32),
            body_type: member(
                decoded,
                c,
                "CModelDestructionCustomData",
                "mdcd_mbtBodyType",
            )
            .and_then(Value::as_i64)
            .map_or(0, |v| v as u32),
        });
    out.substitute =
        match member(decoded, config, "CDestructionConfig", "2").and_then(Value::as_ref_id) {
            None => Substitute::None,
            // The model as its own substitute (`house_25` of chapter 1, `swamptree_01/phase02`, the
            // deathmatch `house_15`): the original reports an "infinite destruction loop" and the model
            // disappears.
            Some(id) if id == configuration => Substitute::None,
            // A helper configuration of the file (`platform_glass`) with no mesh: a model that draws and
            // collides with nothing, so the model disappears as well.
            Some(id)
                if decoded.object(id).is_some_and(|o| {
                    decoded.types.type_name(o.type_id) == Some("CModelConfiguration")
                        && o.value.as_struct().is_some_and(|c| {
                            matches!(
                                member(decoded, c, "CModelConfiguration", "3"),
                                Some(Value::List(meshes)) if meshes.is_empty()
                            )
                        })
                }) =>
            {
                Substitute::None
            }
            Some(id) if decoded.object(id).is_some() => Substitute::Embedded,
            Some(id) => container
                .external_objects
                .iter()
                .find(|e| e.object_id == id)
                .and_then(|e| container.files.get(e.file_ref as usize))
                .map_or(Substitute::Embedded, |f| {
                    Substitute::Model(f.path.to_string())
                }),
        };
    Some(out)
}

/// The damage around a breaking model of the custom data `c`; `None` when it deals none.
fn range_damage(decoded: &Decoded, c: &Struct) -> Option<RangeDamage> {
    let value = |name: &str| member(decoded, c, "CModelDestructionCustomData", name);
    let read = |name: &str| {
        value(name)
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    };
    // A whole number in the file (`SLONG`), unlike its companions.
    let damage = value("mdcd_slRangeDamage")
        .and_then(Value::as_i64)
        .unwrap_or(0) as f32;
    (damage > 0.0).then(|| RangeDamage {
        damage,
        hot_spot: read("mdcd_fDamageHotSpot"),
        falloff: read("mdcd_fDamageFalloff"),
        impulse: read("mdcd_fForceImpulse"),
        up_ratio: read("mdcd_fForceImpulseUpRatio"),
    })
}

/// Read the model at `path` through `vfs`.
#[must_use]
pub fn read_path(vfs: &dyn Vfs, path: &str) -> Option<ModelDestruction> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    read_model(&bytes)
}

/// One model of a [`destruction_chain`].
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhaseData {
    /// The model's file.
    pub model: String,
    /// Its health and body type; `None`: it cannot be hurt.
    pub custom: Option<Custom>,
    /// It has a destruction configuration: a break takes it on (to the next model of the chain,
    /// or away).
    pub breaks: bool,
}

/// The longest chain followed (the retail chains are a handful of models). A break of every phase stops here too: two
/// models that name each other as their substitute (a mod) would otherwise break for ever.
pub(crate) const CHAIN_LIMIT: usize = 16;

/// The models the model at `path` goes through as it breaks, its own first: each one's
/// substitute after it, until a model cannot break or names none. Empty when `path` cannot break.
#[must_use]
pub fn destruction_chain(vfs: &dyn Vfs, path: &str) -> Vec<PhaseData> {
    let chain = moving_destruction_chain(vfs, path);
    chain.into_iter().map(|(phase, _)| phase).collect()
}

/// [`destruction_chain`], and with each model what the one after it plays as it takes its place.
#[must_use]
pub fn moving_destruction_chain(vfs: &dyn Vfs, path: &str) -> Vec<(PhaseData, BreakClips)> {
    let read = |path: &str| {
        let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
        let container = Container::parse(&bytes).ok()?;
        let decoded = container.decode_objects().ok()?;
        let main = main_configuration(&decoded)?;
        let clips = break_clips(&container, &decoded, main);
        Some((read_object(&container, &decoded, main)?, clips))
    };
    let mut chain: Vec<(PhaseData, BreakClips)> = Vec::new();
    let mut next = Some(path.to_string());
    while let Some(path) = next.take() {
        let Some((data, clips)) = read(&path) else {
            break;
        };
        if chain.is_empty() && !data.breakable {
            break;
        }
        if let Substitute::Model(substitute) = &data.substitute
            && data.breakable
            && chain.len() + 1 < CHAIN_LIMIT
            && !substitute.eq_ignore_ascii_case(&path)
            && !chain
                .iter()
                .any(|(p, _)| p.model.eq_ignore_ascii_case(substitute))
        {
            next = Some(substitute.clone());
        }
        let phase = PhaseData {
            model: path,
            custom: data.custom,
            // A substitute kept inside the destruction file is not shown yet (T09-160), so such
            // a model stays as it is.
            breaks: data.breakable && data.substitute != Substitute::Embedded,
        };
        chain.push((phase, clips));
    }
    chain
}

/// Whether `path` is a model [`ss2_format_mdl`] can read (for a census of what the props name).
#[must_use]
pub fn is_model(vfs: &dyn Vfs, path: &str) -> bool {
    VfsPath::new(path)
        .ok()
        .and_then(|p| vfs.read(&p).ok())
        .is_some_and(|b| Model::from_bytes(&b).is_ok())
}

/// What a body of `body_type` takes of a hit of `damage_type`: the multiplier of the original's
/// table, 0 where the body is immune and 1.5 where it is weak, else 1.
#[must_use]
pub fn body_multiplier(body_type: u32, damage_type: DamageType) -> f32 {
    let t = damage_raw(damage_type);
    // Damage types 13 to 21 (drowning, heat, cold, electricity, acid, plasma, bullet, sniper
    // bullet, slug) are the "every body type but 0 shrugs off" group of the table.
    let elemental = (13..=21).contains(&t);
    match body_type {
        1 if matches!(t, 1 | 2) || elemental => 0.0,
        2 | 5 if t == 15 => 0.0,
        3 if t == 3 => 1.5,
        3 if t == 13 || t == 15 => 0.0,
        4 if matches!(t, 1 | 2 | 3 | 5 | 6 | 9 | 25) || elemental => 0.0,
        6 if matches!(t, 3 | 14) => 1.5,
        6 if t == 13 || (15..=21).contains(&t) => 0.0,
        _ => 1.0,
    }
}

/// The raw `EDamageType` value of `damage_type`.
#[must_use]
pub fn damage_raw(damage_type: DamageType) -> i32 {
    match damage_type {
        DamageType::Unset => -1,
        DamageType::Piercing => 1,
        DamageType::Cut => 2,
        DamageType::Cutting => 3,
        DamageType::Punch => 4,
        DamageType::Blunt => 5,
        DamageType::Crushing => 6,
        DamageType::Kicking => 7,
        DamageType::Impact => 8,
        DamageType::Falling => 9,
        DamageType::Explosion => 11,
        DamageType::Shockwave => 12,
        DamageType::Drowning => 13,
        DamageType::Heat => 14,
        DamageType::Cold => 15,
        DamageType::Electricity => 16,
        DamageType::Acid => 17,
        DamageType::Plasma => 18,
        DamageType::Bullet => 19,
        DamageType::SniperBullet => 20,
        DamageType::Slug => 21,
        DamageType::KillAllCheat => 22,
        DamageType::SeriousBomb => 23,
        DamageType::Killer => 24,
        DamageType::Abyss => 25,
        DamageType::Other(v) => v,
    }
}

/// The damage a hit of `amount` does to a model of `body_type`: the body table and the global
/// multipliers (module docs, rule 1), truncated.
#[must_use]
pub fn applied_damage(
    amount: f32,
    damage_type: DamageType,
    body_type: u32,
    by_player: bool,
) -> i32 {
    let t = damage_raw(damage_type);
    let mut m = body_multiplier(body_type, damage_type);
    if t == 3 {
        m *= CUTTING_MULTIPLIER;
    } else {
        if matches!(t, 8 | 11 | 12) {
            m *= EXPLOSION_MULTIPLIER;
        }
        if matches!(t, 5 | 6 | 7 | 25) {
            m *= KICKING_MULTIPLIER;
        }
    }
    if !by_player {
        m *= NON_PLAYER_MULTIPLIER;
    }
    (amount * m) as i32
}

/// Whether a break by `damage_type` goes through every remaining phase at once (module docs, rule
/// 4).
#[must_use]
pub fn breaks_every_phase(damage_type: DamageType) -> bool {
    matches!(damage_raw(damage_type), 3 | 6 | 7 | 12 | 25)
}

/// A prop's running damage sum (`en_slAccuDamage`, `en_tmLastDamage`).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Accumulator {
    /// The damage summed so far.
    pub sum: i32,
    /// Seconds since the last hit.
    pub since_hit: f32,
}

impl Accumulator {
    /// A prop nobody has hit.
    pub const FRESH: Self = Self {
        sum: 0,
        since_hit: 1.0e3,
    };

    /// Age by `dt` seconds.
    pub fn tick(&mut self, dt: f32) {
        self.since_hit += dt;
    }

    /// One hit of `applied` damage on a prop of `health` (module docs, rules 2 and 3): whether it
    /// breaks the prop.
    pub fn receive(&mut self, applied: i32, health: i32) -> bool {
        if self.since_hit > ACCUMULATION_WINDOW {
            self.sum = 0;
        }
        self.since_hit = 0.0;
        self.sum = self.sum.saturating_add(applied);
        if health < self.sum {
            self.sum = 0;
            return true;
        }
        false
    }
}

#[cfg(test)]
#[path = "props_tests.rs"]
mod tests;
