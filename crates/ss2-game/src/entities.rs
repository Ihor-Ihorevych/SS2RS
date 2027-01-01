//! The gameplay class registry (roadmap T09-001): registers the game's own classes on top of
//! T08-002's engine-generic entity model ([`ss2_sim`]), spawns a level's `.wld` records through
//! it, and gives the resulting puppets a [`crate::projectile::DamageTarget`] body so T09-035's
//! hitscan and explosions can hurt them.
//!
//! **Scope of this slice** (`docs/re/wld-entities.md`, `docs/re/puppet-entity-classes.md`,
//! `docs/re/item-classes.md`, `docs/re/mechanism-classes-world-info.md`,
//! `docs/re/puppet-damage.md`): player start/respawn markers (`CChapterInfoEntity` — the data has
//! no dedicated "player start" class; `player-rules.md` says the chapter info entities are the
//! respawn points and carry the player's starting health/armour), static models
//! (`CStaticModelEntity`), the world info entity (`CWorldInfoEntity`), puppets/enemies as
//! health-and-team bodies with placement (`SPuppetEntity` and its five concrete movement kinds:
//! `SLeggedCharacterEntity`, `SAircraftCharacterEntity`, `STurretCharacterEntity`,
//! `SRollingBallCharacterEntity`, `SHovercraftCharacterEntity`), and a representative set of item
//! pickups (`SBaseItemEntity` and its common health/armour/treasure/ammunition/weapon/power-up
//! leaves) recognised and placed but inert — **no AI, no model/mesh binding, no item pickup
//! effects**: those are explicitly out of scope and left for follow-up tasks.
//!
//! **Not bound from the record**: a static model's actual mesh — the `.wld` only stores a handle
//! to an internal model configuration object, not a file path (`CStaticModelEntity.6`), which this
//! slice does not resolve; a static model is already drawn by the level loader's own static
//! batches (T04-049, `ss2_world::load`), so no debug box ever stood in for one anyway. **A
//! puppet's own visual model is bound as of T09-040**: [`PuppetRuntime::params_path`] is the raw
//! `en_pppPuppetParams`/`ep_pppPuppetParams` string this module reads straight off the record
//! (pure data, no I/O here); `ss2-app` (which has the VFS and the GPU this crate does not) follows
//! it to the puppet's own `.ep` file, resolves `SPuppetBodyParams.pbp_pmcModel` and draws it at
//! [`PuppetRuntime::model_transform`], falling back to [`crate::debug_viz::draw_puppets`]'s debug
//! box only for a puppet whose model could not be resolved or loaded.
//!
//! ## Damage
//!
//! [`PuppetRuntime`] implements [`DamageTarget`] (the hitscan/explosion entry point,
//! `crate::hitscan`/`crate::projectile`) and [`crate::damage::DamageReceiver`] (what
//! [`crate::damage::receive_damage`], T09-003's own unified pipeline, reads and writes): health
//! and armour live here, not in the entity model's own property store, because
//! [`GameplayWorld::damage_targets_mut`] must hand out several simultaneous `&mut dyn
//! DamageTarget` (one per puppet) to [`crate::weapon_fire::fire_weapon`]/
//! [`crate::projectile::apply_explosion`], which a single `&mut EntityModel` cannot do (every
//! property write goes through one `&mut self.world`). The entity model's `health`/`armor`
//! properties (bound from the record) are the puppet's **starting** values only, copied into the
//! roster once at spawn (in the behaviour-less `init` sense: there is no `Behavior` here at all,
//! since a class with no constructor is inert data, `docs/ENTITIES.md`).
//!
//! The armour-absorption split ([`apply_armor_split`]) is `docs/re/puppet-damage.md` section 2's
//! formula: armour absorbs `floor(D * 2/3)` of a hit, the rest goes to health; when armour cannot
//! cover its share the shortfall comes out of health too, so health+armour together always lose
//! exactly `D`. The kill sentinel (`2_147_483_647`) zeroes both directly, bypassing the split.
//! This is still the one place that formula is written, but it is no longer called directly: both
//! [`PuppetRuntime`]'s own `receive_damage` and [`crate::player::PlayerVitals`]'s now go through
//! [`crate::damage::receive_damage`] (T09-003), which runs the rest of section 1's order of
//! operations around it — the enemy-vs-enemy multiplier, `GetReceiveDamageMultiplier`, the floor
//! to a minimum of 1, the sniper multiplier, knockback and the fatal-hit signal a caller turns
//! into kill credit — before calling this split exactly once. [`apply_damage_to_player`] is kept
//! as the T09-001-era standalone helper (still tested on its own) but is no longer the player's
//! own live path; see `crate::damage`/`crate::player` module docs. Death destroys the entity,
//! **deferred**: [`GameplayWorld::sync_deaths`] calls [`EntityModel::destroy`] (which only takes
//! effect at the end of the tick, `docs/ENTITIES.md`) and then flushes.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::crew::{KEPT, has_helpers, in_order, once};
use ss2_core::math::{Mat4, Quat, Vec3};
use ss2_physics::moving::Moving;
use ss2_physics::query::{ColliderId, DynamicCollider, PhysMaterialId, QueryWorld, SpatialQuery};
use ss2_sim::wld_records::WldRecordError;
use ss2_sim::{
    ClassDesc, ClassError, ClassId, ClassSpec, Classes, EntityId, EntityModel, MemberKey,
    PropertyDesc, PropertyType, PropertyValue, Record, RecordValue, SimpleWorld, SpawnReport,
    Transform, World,
};

use crate::action_run::{self, ActionRunner};
use crate::action_select::{ActionRng, Handlers, Moment, Outcome, WarRing, handle_moment};
use crate::ai::{
    AiProfile, AiState, AttackEvent, AttackKind, Band, BandId, Blackboard, Engagement,
};
use crate::ai_moments::{self, MomentEnv, MomentLog};
use crate::behavior;
use crate::brain::{self, PuppetBrain};
use crate::chapter_start;
use crate::damage::{self, DamageReceiver, Dealer};
use crate::difficulty::{
    CoopScaling, Difficulty, DifficultyTable, Effective, Milli, Modifiers, Rounding,
};
use crate::enemy_attacks::{self, AttackAction, EnemyAttackCounts, EnemyAttackProfile};
use crate::facing;
use crate::hull::Hull;
use crate::items::{self, ItemEffect, PickedUp, PlayerPickups};
use crate::kill_score;
#[cfg(test)]
use crate::macros::MacroValue;
use crate::macros::{MacroLoadReport, MacroRuntime};
use crate::mechanisms::{DoorRuntime, MoverRuntime};
#[cfg(test)]
use crate::mechanisms::{DoorState, MoverState};
use crate::motion::{self, FluidContact, Motion, WaterPose};
use crate::moving_anim;
use crate::navigation::{NavCommand, NavInput, NavMode, NavSettings, Navigator};
use crate::player::PlayerVitals;
use crate::player_hull::{PLAYER_HULL_HEIGHT, PlayerHull};
use crate::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use crate::puppet_anim::{self, AnimIntent, AttackFireKind};
use crate::senses::Senses;
use crate::triggers::{GameEvent, Toucher, TriggerArea, TriggerRouter};
use crate::weapon_switch::PlayerWeapons;
use ss2_format_cb::{Medium, VelocityAdjuster};
use ss2_vfs::Vfs;

#[path = "entities_macros.rs"]
mod macro_glue;

#[path = "entities_chapters.rs"]
mod chapters;

#[path = "entities_level_flow.rs"]
mod level_flow;
#[path = "entities_portals.rs"]
mod portals;

#[path = "entities_music.rs"]
mod music_glue;

#[path = "entities_purge.rs"]
mod purge_glue;

#[path = "entities_corpse.rs"]
mod corpse_body;
#[path = "entities_corpse_fall.rs"]
mod corpse_fall;
pub use corpse_fall::PlayerCorpse;
#[path = "entities_knock_out.rs"]
mod knock_out;

#[path = "entities_fx.rs"]
mod fx_glue;
pub use fx_glue::FlyingModels;

#[path = "entities_mover_parts.rs"]
mod mover_parts;

#[path = "entities_anim_hulls.rs"]
mod anim_hulls;

#[path = "entities_barriers.rs"]
mod barriers;

#[path = "entities_appear.rs"]
mod appear;

#[path = "entities_timer.rs"]
mod timer;

#[path = "entities_score.rs"]
mod score;

#[path = "entities_campaign_end.rs"]
mod campaign_end;

#[path = "entities_pick.rs"]
mod pick;

#[path = "entities_aimed.rs"]
mod aimed;
#[path = "entities_health_bar.rs"]
mod health_bar;
pub use health_bar::MiniBossBar;
#[path = "entities_breakables.rs"]
mod breakables;
#[path = "entities_replica.rs"]
pub mod replica;
#[path = "entities_replica_deeds.rs"]
pub(crate) mod replica_deeds;
#[path = "entities_replica_list.rs"]
pub(crate) mod replica_list;
#[path = "entities_replica_mechanisms.rs"]
mod replica_mechanisms;
#[path = "entities_replica_pose.rs"]
mod replica_pose;
#[path = "entities_rides.rs"]
mod rides_glue;
// T08-165: a craft for each player of a team.
#[path = "entities_team_craft.rs"]
mod team_craft;
// T09-245: a tilted ride and its "to fix" prompt.
#[path = "entities_ride_fix.rs"]
mod ride_fix;
// T09-205: the characters as the walking player meets them.
#[path = "entities_solid.rs"]
mod solid_glue;
pub use aimed::AimedPuppet;
pub use breakables::{StaticBreakable, StaticSetup};
pub use chapters::ChapterPlacement;
pub(crate) use chapters::{ChapterSave, ResetKind};
#[path = "entities_use.rs"]
mod usage;
pub use usage::{USAGE_DISTANCE, UsageTarget};

#[path = "entities_anim.rs"]
mod macro_anim;
pub use macro_anim::net::{NetClip, NetClips};

#[path = "entities_queries.rs"]
mod queries;
pub(crate) use queries::INSTAKILL_DAMAGE;

#[path = "entities_doors.rs"]
mod doors_glue;

#[path = "entities_boss.rs"]
mod boss;

#[path = "entities_cheat_spawn.rs"]
mod cheat_spawn;

#[cfg(test)]
#[path = "entities_stage.rs"]
pub(crate) mod stage;

#[path = "entities_inspect.rs"]
mod inspect;
#[path = "entities_sizes.rs"]
mod sizes;
pub(crate) use boss::ScriptBlow;
pub(crate) use boss::ThrowDescription;
pub(crate) use boss::item_class;
pub use boss::{LookTarget, ScriptLook, ScriptState, TOOL_SECONDS, ThrownTool, ToolThrow};
pub use pick::PickedThrow;

// T09-215: character tools in the hands.
#[path = "entities_tools.rs"]
mod tools_glue;

#[path = "entities_foes.rs"]
mod foes_glue;
#[path = "entities_senses.rs"]
mod senses_glue;
pub use foes_glue::AttackTarget;
pub use senses_glue::Examine;

#[path = "entities_air.rs"]
mod air;
#[path = "entities_ride_kicks.rs"]
mod ride_kicks;
pub use ride_kicks::RideKicks;
#[path = "entities_props.rs"]
mod props_glue;
pub use air::Vigour;
pub(crate) use air::{ball_in_the_air, ball_moving_ratio, moving_ratio};
// T09-158: weight plates, motors and carried props.
#[path = "entities_plates.rs"]
mod plates_glue;
// T09-176: how a carried or thrown prop turns.
#[path = "entities_carry.rs"]
mod carry_glue;
// T07-068: props pushed by hits and by the walking player.
#[path = "entities_push.rs"]
mod push_glue;

// The items' pickup hulls and bodies.
#[path = "entities_items.rs"]
mod item_hulls;

// Killers and freezing zones.
#[path = "entities_hazards.rs"]
mod hazard_glue;

pub use hazard_glue::KillerHits;

// T09-056: the touch damage of physical materials (`ApplyMaterialDamage`).
#[path = "entities_material.rs"]
mod material_glue;

// Bouncers.
#[path = "entities_bouncers.rs"]
mod bounce_glue;

// T09-346: force fields.
#[path = "entities_force_fields.rs"]
mod force_field_glue;

// T09-020d: the diamond hands of the Kleerofski arena.
#[path = "entities_diamonds.rs"]
mod diamonds_glue;

pub use diamonds_glue::{DiamondFlare, HandLooks, HandPart};

// What scripts switched, for the co-op clients.
#[path = "entities_switches.rs"]
mod switches;
pub use switches::SwitchesNet;

// Camera shakers.
#[path = "entities_shakers.rs"]
mod shaker_glue;

// Thrown puppets.
#[path = "entities_flight.rs"]
mod flight;

pub use props_glue::PropRuntime;

#[path = "entities_spawners.rs"]
mod spawners;
pub use spawners::is_arena_level;

#[path = "entities_patrol.rs"]
mod patrol_glue;
pub use anim_hulls::{animated_hull_serials, posed_hull_candidates};
pub use appear::{
    macro_animated_serials, macro_animated_serials_in, macro_hidden_serials,
    macro_hidden_serials_in,
};
pub use barriers::{
    BarrierCollision, BarrierSet, Body as BarrierBody, FieldCategory, HullCategory,
    Mover as BarrierMover, PAIRS as BARRIER_PAIRS,
};
pub(crate) use doors_glue::DoorRiding;
pub use level_flow::{
    EffectState, MAX_SYNC_BEACONS, MAX_SYNC_ICONS, MAX_SYNC_OBJECTIVES, MissionSync, Objective,
    ObjectiveState, ParticleEffectSetup, ScriptMessage, SoundCone, Speaker, StaticSoundCommand,
    StaticSoundMode, StaticSoundSetup,
};
pub use macro_anim::{
    AnimationLengths, AnimationReport, AnimationUse, CameraState, CurrentCamera, MacroAnimMode,
    MacroAnimation, UNRESOLVED_ANIM_SECONDS,
};
pub use macro_glue::MAX_EVENT_ROUNDS;
pub use mover_parts::{Riding, mover_child_serials};
pub(crate) use mover_parts::{StandsOn, mover_part_of_collider};
pub use patrol_glue::PatrolCensus;
pub use spawners::{
    CarrierLaunch, EffectEvent, HOP_SECONDS, SLOT_RETRY_SECONDS, SpawnEffect, SpawnFeatureCounts,
    SpawnerInfo,
};
use spawners::{SpawnSlots, SpawnerRuntime, SpawnerSetup};

/// How many spawnees [`GameplayWorld::think_spawners`] will make in a single call before
/// spreading the rest over the next one (module docs there, T09-018) — **Chosen**, not a
/// reading: large enough that no ordinary level (section 2's modal spawner totals are 1 to a
/// dozen) ever notices it, small enough that one of the rare, deliberately near-endless "misc"
/// ambient spawners cannot stall a single frame.
pub const MAX_SPAWNS_PER_THINK: usize = 64;

/// `docs/re/puppet-entity-classes.md` section 7: the kill-all/Serious-Bomb sentinel that bypasses
/// the armour split and zeroes health and armour directly. `pub(crate)` so
/// [`crate::damage`] can re-export the same constant for a caller building a
/// [`crate::damage::Damage`], rather than defining a second copy of the same spec'd number.
pub(crate) const KILL_SENTINEL: f32 = 2_147_483_647.0;

/// Whether a hit goes through invulnerability (T09-144): only the kill sentinel does, and not of
/// the kill-all cheat or the Serious Bomb (`DMT_KILLER` and `DMT_ABYSS` pierce it).
pub(crate) fn pierces_invulnerability(amount: f32, damage_type: DamageType) -> bool {
    amount >= KILL_SENTINEL
        && !matches!(
            damage_type,
            DamageType::KillAllCheat | DamageType::SeriousBomb
        )
}

/// What the puppet `entity` is as a target, also once only its body is left.
fn target_of(entity: EntityId) -> TargetId {
    TargetId(entity.to_u64() + 1)
}

/// `en_baAlignment`/`ep_baAlignment` (`docs/re/puppet-entity-classes.md` section 3, group
/// "Identity..."): the Team component. `Other` keeps a raw value the four named ones do not cover
/// (none should occur in the retail data).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Alignment {
    /// `BA_GOOD` (0).
    Good,
    /// `BA_EVIL` (1).
    Evil,
    /// `BA_NEUTRAL` (2).
    Neutral,
    /// `BA_SEMI_NEUTRAL` (3).
    SemiNeutral,
    /// A raw value none of the above names.
    Other(i32),
}

impl Alignment {
    /// From the raw stored `en_baAlignment` value.
    #[must_use]
    pub fn from_raw(value: i32) -> Self {
        match value {
            0 => Self::Good,
            1 => Self::Evil,
            2 => Self::Neutral,
            3 => Self::SemiNeutral,
            other => Self::Other(other),
        }
    }
}

// ---- T09-071: the player as a script-visible entity ---------------------------------------
// `docs/re/players-session-classes.md` section 5.1 (the game info entity's 17 player slots),
// `docs/re/level-logic-api.md` (`GetClosestPlayer`/`GetAllPlayersInRange`/`GetCharacters`/
// `IsInside`/`GetLastActivator`). The player (`crate::play::PlaySession`'s own walker/vitals,
// module docs there) is not a spawned [`EntityId`] at all — none of the original's own player
// classes appear in any `.wld` either (`players-session-classes.md` section 1: "created at run
// time by the game") — so this module reserves a small, fixed range of [`EntityId`]s for it
// instead of spawning anything.

/// Player slots this engine reserves (`players-session-classes.md` section 5.1: "up to 17 player
/// slots"); multiplayer-ready even though single player only ever fills slot 0
/// ([`GameplayWorld::sync_player`]).
pub const MAX_PLAYER_SLOTS: u32 = 17;

/// `slot`'s own [`EntityId`] (T09-071). **Chosen**: indices counting down from
/// `u32::MAX - 1` (generation `0`) — [`EntityId::NULL`] is `(u32::MAX, u32::MAX)`, and a
/// spawned entity's own index is allocated from `0` up by [`EntityModel`] (module docs on
/// `GameplayWorld::build_puppet_runtime`'s own `TargetId` offset make the same point for a
/// different id space), so with at most [`MAX_PLAYER_SLOTS`] reserved this way a player's id can
/// never collide with a real spawned entity's own slot for any level this engine could plausibly
/// load. Not a reading: the original has no notion of a player "entity id" a script could name at
/// all, only `CPlayerPuppetEntity` handles the engine creates itself.
///
/// # Panics
/// If `slot >= MAX_PLAYER_SLOTS` (a caller's own bug, not reachable through any public API below).
#[must_use]
pub fn player_entity_id(slot: u32) -> EntityId {
    assert!(slot < MAX_PLAYER_SLOTS, "player slot {slot} out of range");
    EntityId::new(u32::MAX - 1 - slot, 0)
}

/// Whether `id` is one [`player_entity_id`] could have produced, and if so which slot.
#[must_use]
pub fn player_slot_of(id: EntityId) -> Option<u32> {
    if id.generation() != 0 {
        return None;
    }
    let index = id.index();
    if !(u32::MAX - MAX_PLAYER_SLOTS..=u32::MAX - 1).contains(&index) {
        return None;
    }
    Some(u32::MAX - 1 - index)
}

/// A player as scripts see it (T09-071), kept in sync every tick from
/// [`crate::play::PlaySession`]'s own walker/vitals ([`GameplayWorld::sync_player`]): position,
/// whether they are alive and their current health — exactly the three things the roadmap line
/// asks for, no more (no armour/weapons/name: nothing reads those through a macro call yet).
#[derive(Default, Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlayerRecord {
    /// Where the player is this tick (`PlaySession::feet`: the walker's own ground position,
    /// the same point [`GameplayWorld::think_triggers`] already tested against trigger areas
    /// before this task).
    pub position: Vec3,
    /// [`crate::player::PlayerVitals::is_alive`].
    pub alive: bool,
    /// [`crate::player::PlayerVitals::health`].
    pub health: f32,
}

/// The two names the original's own player puppet is known by (`players-session-classes.md`
/// section 1: `CPlayerPuppetEntity` exported, `SPlayerPuppetEntity` the twin a script's own
/// `className` string would name) — [`GameplayWorld::characters`]'s own simple class filter for a
/// player (module docs there: real class-derivation only applies to a spawned puppet, since the
/// player is never spawned through the entity model at all).
const PLAYER_CLASS_NAMES: [&str; 2] = ["CPlayerPuppetEntity", "SPlayerPuppetEntity"];

/// The armour-absorption split (`docs/re/puppet-damage.md`, module docs): mutates `health` and
/// `armor` in place, returns whether the target is now dead (health at or below zero). `amount`
/// at or below zero does nothing (no healing modelled here) and returns whether the target was
/// already dead. The lethal amount takes the health and leaves the armour (`puppet-damage.md`).
#[must_use]
pub fn apply_armor_split(amount: f32, health: &mut f32, armor: &mut f32) -> bool {
    if amount <= 0.0 {
        return *health <= 0.0;
    }
    if amount >= KILL_SENTINEL {
        *health = 0.0;
        return true;
    }
    let armor_share = (amount * 2.0 / 3.0).floor().max(0.0);
    let health_share = amount - armor_share;
    if *armor >= armor_share {
        *armor -= armor_share;
        *health -= health_share;
    } else {
        let shortfall = armor_share - *armor;
        *armor = 0.0;
        *health -= health_share + shortfall;
    }
    if *health <= 0.0 {
        *health = 0.0;
        true
    } else {
        false
    }
}

/// The damage the player actually takes from a raw hit of `raw_damage`, given the difficulty's
/// own `dif_fPlayerDamageMultiplier` ([`Modifiers::scale_damage_to_player`]), then the same
/// armour-absorption split as [`apply_armor_split`] (module docs). Returns whether the hit was
/// fatal.
#[must_use]
pub fn apply_damage_to_player(
    modifiers: &Modifiers,
    raw_damage: f32,
    health: &mut f32,
    armor: &mut f32,
) -> bool {
    let raw = if raw_damage.is_finite() && raw_damage > 0.0 {
        raw_damage.round() as u32
    } else {
        0
    };
    let scaled = modifiers.scale_damage_to_player(raw) as f32;
    apply_armor_split(scaled, health, armor)
}

/// `CLeggedPuppetEntity::en_lpsState`'s knock-out half (roadmap T09-058,
/// `docs/re/puppet-legged-sequences.md` section 1). How the body falls, lies and gets up meanwhile is
/// in `entities_knock_out.rs` (T09-066).
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum KnockOutState {
    /// Not knocked out (the common case, and `LPS_NONE` after `OnKOFinished`/`SetState`).
    #[default]
    None,
    /// Down: `remaining` counts down to 0 in [`GameplayWorld::think_ai`]'s own `dt` (section 1's
    /// "sleep ... then the get-up"); while positive, `think_ai` skips this puppet's steering and
    /// attack entirely (roadmap line: "doesn't move or attack").
    Down {
        /// Seconds left before `OnKOFinished` (`SetState(PS_DEFAULT)`): resumes normal AI.
        remaining: f32,
    },
}

/// `StartKO`'s own 0.25 s restart gate (`docs/re/puppet-legged-sequences.md` section 1:
/// "ignored when less than 0.25 s have passed since the last knock-out start") — `2^32 x 0.25`
/// ticks in the original's fixed-point clock, read here simply as seconds.
pub const KO_RESTART_GATE_SECONDS: f32 = 0.25;

/// The shortest time a puppet takes to get up after a knock-out, and the whole of it without a clip for it
/// (`docs/re/puppet-legged-sequences.md` section 1 step 5: `max(1.0, length of that animation - 0.2)`
/// seconds, 1.0 s without an animation).
pub const KNOCK_OUT_GET_UP_SECONDS: f32 = 1.0;

/// How long a dead puppet's corpse stays after its fall before its draw is removed (roadmap
/// T09-004, T09-190; `docs/re/puppet-entity-classes.md` section 8; `docs/re/effects-pipeline.md`
/// "Corpse sink"): the default `CCorpseSinkConfig`, a 1.0 s "steady" period, a 0.1 s sink delay
/// and [`CORPSE_SINK_SECONDS`] of sinking into the floor. A puppet whose file names a
/// configuration of its own ([`enemy_attacks::CorpseConfig`], T09-309) has its own periods.
pub const CORPSE_CLEANUP_SECONDS: f32 = 1.55;

/// The last part of [`CORPSE_CLEANUP_SECONDS`], in which the corpse sinks into the floor.
pub const CORPSE_SINK_SECONDS: f32 = 0.45;

/// The pause between a corpse's disappear effect and its sinking (`csc_fCorpseSinkDelay`).
pub const CORPSE_SINK_DELAY_SECONDS: f32 = 0.1;

/// The time a body lies before it goes (`csc_fCorpseSteadyPeriod`).
pub const CORPSE_STEADY_SECONDS: f32 = 1.0;

fn default_sink_seconds() -> f32 {
    CORPSE_SINK_SECONDS
}

fn default_sink_delay() -> f32 {
    CORPSE_SINK_DELAY_SECONDS
}

fn yes() -> bool {
    true
}

/// One dead puppet's corpse (roadmap T09-004, module docs on [`CORPSE_CLEANUP_SECONDS`]): just
/// enough of its own [`PuppetRuntime`] to keep drawing it — position, model transform and `.ep`
/// path — plus its own remaining cleanup budget, counted down by [`GameplayWorld::tick_corpses`]
/// and never by the AI clock (`GameplayWorld`'s own `ai_time`: a puppet-less world stops calling
/// [`GameplayWorld::think_ai`] at all, so a clock that only moved there would leave the very last
/// corpse stuck forever).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Corpse {
    /// The entity that died (the same id its own [`PuppetRuntime::entity`] had).
    pub entity: EntityId,
    /// Where it lies: its place at the moment of death, then wherever its fall or the push of
    /// the hits that killed it took it (T09-585, T09-586).
    pub position: Vec3,
    /// The same placement as [`Self::position`], as a model-to-world matrix (`ss2-app`'s own
    /// draw convention, `crate::entities::PuppetRuntime::model_transform`'s module docs).
    pub model_transform: Mat4,
    /// The puppet's stretch at the moment of death ([`PuppetRuntime::puppet_stretch`]): the
    /// corpse is as big as the puppet was.
    pub stretch: f32,
    /// Its own `.ep` path (`crate::entities::PuppetRuntime::params_path`'s module docs): `ss2-app`
    /// resolves the same model from it a corpse draws with, one `PuppetModelCache` entry shared
    /// with every living puppet (and every other corpse) that names the same file. That of a puppet
    /// with a model of its own is its [`PuppetRuntime::model_params`].
    pub params_path: Option<String>,
    /// The clip it falls with, from its model's moving-animation scheme (T09-190); `None` for a
    /// model that has no such transition.
    pub clip: Option<String>,
    /// How deep it sinks before it is gone, metres.
    sink_depth: f32,
    /// The diagonal of the box round its body, metres.
    diagonal: f32,
    /// How long the sinking takes (T09-309: the puppet's own configuration, else the global one).
    #[serde(default = "default_sink_seconds")]
    sink_seconds: f32,
    /// How long before the sinking its disappear effect starts.
    #[serde(default = "default_sink_delay")]
    sink_delay: f32,
    /// The size of the disappear effect when the puppet's file sets it (`pdp_fStretchOverride`);
    /// else it follows the body's diagonal.
    #[serde(default)]
    effect_size: Option<f32>,
    /// Whether the disappear effect plays at all (a configuration of the puppet's own has its own).
    #[serde(default = "yes")]
    effect: bool,
    lifetime: f32,
    remaining: f32,
    /// How fast a force field carries it (T09-395), metres per second; zero when it lies.
    #[serde(default)]
    drift: Vec3,
    /// Its motion until it has come to rest (T09-585).
    #[serde(default)]
    fall: Option<corpse_fall::CorpseFall>,
    /// What a hit on the body counts towards (T09-303, `entities_corpse.rs`): `None` for a body
    /// that cannot burst. A save from before it was saved reads it as `None`.
    #[serde(default)]
    body: Option<corpse_body::CorpseBody>,
    /// At rest on a mover's part or a door, which carries it (T09-860). The host's own: the last
    /// member and left out while there is none, so the snapshot's corpse record stays as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rest: Option<Box<corpse_fall::CorpseRest>>,
}

impl Corpse {
    /// Seconds left before this corpse's draw is dropped: the fall, then
    /// [`CORPSE_CLEANUP_SECONDS`].
    #[must_use]
    pub fn remaining(&self) -> f32 {
        self.remaining
    }

    /// Seconds since it died: where in [`Self::clip`] it is.
    #[must_use]
    pub fn age(&self) -> f32 {
        self.lifetime - self.remaining
    }

    /// Whether it can be drawn (T08-161): the numbers of a corpse from a host may be infinite, of which some make no place.
    pub(crate) fn is_drawable(&self) -> bool {
        self.position.is_finite()
            && self.model_transform.is_finite()
            && self.world_from_model().is_finite()
    }

    /// Model space to the world, with the stretch: what the corpse is drawn with
    /// ([`PuppetRuntime::world_from_model`]).
    #[must_use]
    pub fn world_from_model(&self) -> Mat4 {
        let sunk = (1.0 - self.remaining / self.sink_seconds.max(f32::EPSILON)).clamp(0.0, 1.0);
        Mat4::from_translation(Vec3::NEG_Y * (sunk * self.sink_depth))
            * crate::puppet_body::world_from_model(self.model_transform, self.stretch)
    }
}

/// One spawned puppet's live damage state: `docs/ENTITIES.md`'s "Health, Armour... link to the
/// model" component, held outside the entity model's own property store (module docs) so several
/// puppets can be handed out as `&mut dyn DamageTarget` at once.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PuppetRuntime {
    /// The spawned entity.
    pub entity: EntityId,
    target_id: TargetId,
    collider_id: ColliderId,
    /// Where the puppet is (world placement at spawn; this slice has no AI to move it).
    #[serde(default)]
    pub position: Vec3,
    /// How fast the puppet moved over the last tick, metres per second (`GetVelocity` of the
    /// original's puppet: what a shooter leads it by, T09-174); saved (T09-875), so that a shooter
    /// leads a loaded puppet from its first tick as it does an unsaved one.
    #[serde(default)]
    pub velocity: Vec3,
    /// Where the puppet stood when [`Self::velocity`] was last worked out.
    #[serde(default)]
    velocity_from: Vec3,
    /// The same spawn placement as [`Self::position`], as a model-to-world matrix (T09-040): a
    /// model draw needs the rotation too, which a bare point does not carry.
    #[serde(default)]
    pub model_transform: Mat4,
    /// The puppet's own `.ep` parameters file (`en_pppPuppetParams`/`ep_pppPuppetParams`,
    /// `docs/re/ep.md`, `docs/re/puppet-record-members.md`), read straight off the record
    /// (T09-040): `None` when the record stores no path (not expected of the retail data,
    /// `docs/re/wld-entities.md`'s "11,420 links, all resolve", but a synthetic/test record may
    /// have none). Resolving it to a model and drawing it is `ss2-app`'s job (this crate has no
    /// VFS or GPU): `crate::debug_viz::draw_puppets` keeps the debug box for whatever that fails
    /// to resolve or load.
    #[serde(default)]
    pub params_path: Option<String>,
    /// [`Self::params_path`] with the model the puppet was placed with in place of the file's
    /// (`en_pmcInstanceModel`, T09-886; [`crate::model_clips::own_model_params`]); `None` for all but
    /// two of the game's.
    #[serde(default)]
    pub(crate) own_model_params: Option<String>,
    /// Current health.
    #[serde(default)]
    pub health: f32,
    /// This puppet's own health at spawn (T09-042, `crate::ai::Blackboard::health_ratio` module
    /// docs): a **provisional** stand-in for `php_slMaxHealth`/`GetMaxHealth`, since this crate
    /// has no `.ep` health-record reader yet (`puppet-record-members.md` section 2's own
    /// member, not resolved by `crate::enemy_attacks`) — justified by that same spec's "at boot
    /// the puppet's maximum health and its health are both set to the nominal health", the
    /// common case for a puppet that has not already taken damage before the world loads it.
    #[serde(default)]
    pub max_health: f32,
    /// `BeInvulnerable` (T09-076, `queries` module docs): hits other than an instant kill are
    /// ignored while set.
    #[serde(default)]
    pub invulnerable: bool,
    /// What the scripts have made of it (T09-020a, `boss` module).
    #[serde(default)]
    pub script: ScriptState,
    /// T09-020b: healing, and the flight and kicks of a flying boss.
    #[serde(default)]
    pub vigour: Vigour,
    /// `ReportDamage` (T09-076): armed, the next hit that takes health sends a `Damaged` event
    /// (`Self::damaged_pending`) and disarms.
    #[serde(default)]
    pub report_damage: bool,
    /// A `Damaged` event is waiting to be sent to the scripts
    /// ([`GameplayWorld::think_triggers`] flushes it).
    #[serde(default)]
    pub damaged_pending: bool,
    /// Current armour.
    #[serde(default)]
    pub armor: f32,
    /// The Team component.
    pub alignment: Alignment,
    /// What the removal of lost enemies remembers (T09-794, `entities_purge.rs`).
    #[serde(default)]
    purge: purge_glue::PurgeMemory,
    /// Whether the puppet is still alive (false once health has reached zero, until
    /// [`GameplayWorld::sync_deaths`] removes it).
    #[serde(default)]
    pub alive: bool,
    /// This puppet's own AI state (T09-041: perception, target choice, idle/chase/attack).
    #[serde(default)]
    pub ai: AiState,
    /// This puppet's own AI blackboard (T09-042, `crate::ai::Blackboard` module docs): the foe
    /// handle, its last-seen position, the current band and the mover bookkeeping — kept
    /// separate from [`Self::ai`] rather than folded into it, since [`AiState`] is T09-041's own
    /// minimal state and this is the later slice's own addition, both read by
    /// [`GameplayWorld::think_ai`] every tick.
    #[serde(default)]
    pub blackboard: Blackboard,
    /// This puppet's own resolved attack numbers (T09-048, `crate::enemy_attacks` module docs):
    /// speed, melee, shoot. `None` (every puppet, until [`GameplayWorld::resolve_enemy_attacks`]
    /// is called — it needs a [`Vfs`] this struct does not carry, so a fresh spawn cannot resolve
    /// it on its own) means [`GameplayWorld::think_ai`] keeps using the one shared, provisional
    /// [`AiProfile`] exactly as T09-041 left it (so a caller that never calls
    /// `resolve_enemy_attacks` — including every test written before this task — sees no
    /// behaviour change at all); `Some` is this puppet's own record, or
    /// [`EnemyAttackProfile::fallback`]'s numbers for one whose file did not resolve.
    #[serde(default)]
    pub attack: Option<EnemyAttackProfile>,
    /// The placed puppet's `.cb` behaviour file (`en_pcbCharacterBehavior`, T09-063), read off
    /// the record; `None` when the record stores none.
    #[serde(default)]
    pub behavior_path: Option<String>,
    /// The placed puppet's own start state name (`en_idDefaultState`).
    #[serde(default)]
    pub default_state: Option<String>,
    /// The puppet's real behaviour (T09-063, `crate::brain`): `None` until
    /// [`GameplayWorld::resolve_enemy_attacks`] loads the file, and for a puppet without a
    /// loadable `.cb`, which keeps the two-band melee/shoot stand-in of `crate::enemy_attacks`.
    #[serde(default)]
    pub brain: Option<PuppetBrain>,
    /// `CMiscPupeptParams.mpp_fSniperDamageMultiplier` of the puppet's parameter file
    /// ([`kill_score::resolve_sniper_multiplier`]; 1.0 until resolved).
    /// [`DamageReceiver::sniper_multiplier`].
    #[serde(default)]
    pub sniper_multiplier: f32,
    /// What the puppet does when it dies ([`enemy_attacks::DeathExplosion`], T09-087): `None`
    /// for a puppet that does not explode or whose file was not resolved.
    #[serde(default)]
    pub death: Option<enemy_attacks::DeathExplosion>,
    /// How its body stays and sinks once dead ([`enemy_attacks::CorpseConfig`], T09-309).
    #[serde(default)]
    pub corpse: enemy_attacks::CorpseConfig,
    /// `en_slAccuDamage`: the damage the puppet took, by the **original** amounts, which decides
    /// whether its death explodes (`docs/re/puppet-damage.md` section 1; a kill amount counts as
    /// [`KILL_ACCUMULATED_DAMAGE`]).
    #[serde(default)]
    pub accumulated_damage: i32,
    /// Seconds until [`Self::accumulated_damage`] is forgotten.
    #[serde(default)]
    damage_memory: f32,
    /// The death was looked at ([`GameplayWorld::take_death_explosions`]).
    #[serde(default)]
    death_noted: bool,
    /// `GetKillScore` (T09-050, `crate::kill_score` module docs): `0` until
    /// [`GameplayWorld::resolve_kill_scores`] resolves it from this puppet's own `params_path`
    /// (it needs a [`Vfs`] this struct does not carry — the same reason [`Self::attack`] starts
    /// as `None`, module docs there) — a caller that never calls it credits every kill at `0`,
    /// not a guessed number.
    #[serde(default)]
    pub kill_score: i64,
    /// `en_lpsState`'s knock-out half (roadmap T09-058, module docs on [`KnockOutState`]):
    /// `None`/[`KnockOutState::None`] unless this puppet's own `try_start_knock_out` (called from
    /// [`DamageTarget::receive_damage`]) put it down.
    #[serde(default)]
    pub ko: KnockOutState,
    /// `en_tmLastKO`'s own 0.25 s restart gate (module docs on [`KO_RESTART_GATE_SECONDS`]),
    /// counted down by [`GameplayWorld::think_ai`]'s own `dt` exactly like [`KnockOutState::Down`]
    /// itself.
    #[serde(default)]
    pub ko_restart_gate: f32,
    /// Its body while it is knocked out (T09-066, `entities_knock_out.rs`).
    #[serde(default)]
    ko_body: Option<knock_out::KnockedOut>,
    /// This puppet's own live animation intent (roadmap T09-004, `crate::puppet_anim` module
    /// docs): recomputed every [`GameplayWorld::think_ai`] tick by [`puppet_anim::resolve_intent`]
    /// — `ss2-app` (`puppet_render.rs`) is the one that turns it into an actual clip and plays it.
    #[serde(default)]
    pub anim: AnimIntent,
    /// The animation of its movement from the model's moving-animation scheme (T09-105,
    /// [`crate::moving_anim`]): shown while [`Self::anim`] is one of standing, walking or turning.
    #[serde(default)]
    pub locomotion: moving_anim::Locomotion,
    /// T09-020g: the mechanism parts its upper-body override clip has moved
    /// ([`crate::model_clips::ModelClips::moved_parts`]): a shot meets their hulls where the clip
    /// put them (the Pyramid's open doors and its crystal). Only for a body with armour of its
    /// own ([`crate::puppet_tools::HeldTools::has_armour`]).
    #[serde(default)]
    pub moved_parts: Vec<crate::model_clips::MovedPart>,
    /// The upper-body override clip that moved [`Self::moved_parts`], while it has; the app lays
    /// it over the puppet's drawn pose.
    #[serde(default)]
    pub opening_clip: Option<String>,
    /// The override clip it is leaving, while [`Self::opening_for`] is under
    /// [`crate::model_clips::OPENING_LERP`] (T09-270: the doors swing, they do not jump).
    #[serde(default)]
    pub opening_from: Option<String>,
    /// Seconds since [`Self::opening_clip`] changed.
    #[serde(default)]
    pub opening_for: f32,
    /// T09-850: the attachment slots its clips' events have hidden or shown; the app draws by it.
    #[serde(default)]
    pub slot_shows: puppet_anim::SlotShows,
    /// T09-440: the mechanism parts the clips it shows now have moved from their rest pose, for a
    /// puppet whose hulls follow its bones (`pbp_bBonesMoveHulls`): a shot meets their hulls where
    /// they are drawn. T09-450: the simulation works it out from the puppet's own clips
    /// ([`crate::bone_pose`]) once a tick, so it needs no drawn model; empty (the bind pose)
    /// without the model's skeleton.
    #[serde(default)]
    pub drawn_parts: Vec<crate::model_clips::MovedPart>,
    /// How long the clip of its attack or action has played ([`crate::bone_pose`]).
    #[serde(default)]
    pub(crate) action_clock: crate::bone_pose::ActionClock,
    /// Co-op replica only: what the host says it does ([`replica_deeds`], T08-151).
    #[serde(skip)]
    pub(crate) told_deed: Option<replica_deeds::Deed>,
    /// Its speed and the push of the hits on it, for the body it leaves (T09-585, T09-586).
    #[serde(default)]
    death_motion: corpse_fall::DeathMotion,
    /// The way the killing hit pushed it (T09-190), zero for a death without one.
    #[serde(default)]
    death_push: Vec3,
    /// A fixed mount (`STurretCharacterEntity`, [`crate::turret`]): the brain turns the gun, but
    /// the puppet never changes place.
    #[serde(default)]
    pub fixed_mount: bool,
    /// A walker (`SLeggedCharacterEntity`): the only class that stands on the level's floor
    /// (T09-125, [`crate::ground`]); aircraft, hovercraft and rolling balls keep their height (a
    /// hovercraft's own hover height and a ball's rolling are not modelled).
    #[serde(default)]
    pub legged: bool,
    /// The puppet has no behaviour file (`ep_pcbCharacterBehavior` is empty: `docs/re/
    /// brain-assignment.md` section 4): its brain has no think loop, so it never looks for a foe,
    /// moves or attacks on its own (22 of the 164 placed turrets, 40 of the 52 placed puppets
    /// without a behaviour, are rides that wait for a rider). It still takes damage and can die.
    #[serde(default)]
    pub passive: bool,
    /// What the record says about whom it may fight (T09-171, [`crate::foe`]).
    #[serde(default)]
    pub kind: crate::foe::Kind,
    /// What its foe manager remembers.
    #[serde(default)]
    pub foes: crate::foe::FoeMemory,
    /// Who damaged it since the foe manager last looked.
    #[serde(default)]
    pub(crate) damaged_by: Option<TargetId>,
    /// The seat whose turn it was at that damage: the players share one [`TargetId`].
    #[serde(skip)]
    pub(crate) damaged_by_seat: u32,
    /// The kicker that ran into it since the foe manager last looked (T09-750).
    #[serde(default)]
    pub(crate) touched_by: Option<TargetId>,
    /// The session's co-op enemy strength (T09-055), set by [`GameplayWorld::set_coop_strength`]
    /// before every update from the seats that are connected right now; every hit reads it.
    #[serde(skip)]
    pub(crate) coop_strength: damage::CoopEnemyStrength,
    /// A spawner made it and it has not had a think tick yet.
    #[serde(default)]
    pub(crate) just_spawned: bool,
    /// The sound it is walking to (`BS_EXAMINE_THREAT_SOUND`, T09-118).
    #[serde(default)]
    pub examine: Option<senses_glue::Examine>,
    /// The characters that are not evil: their hits are not another enemy's.
    #[serde(default)]
    pub(crate) friends: Arc<BTreeSet<TargetId>>,
    /// The puppets of its own character class (the same parameter file), itself among them: none
    /// of them can hurt another but with an explosion.
    #[serde(default)]
    pub(crate) kin: Arc<BTreeSet<TargetId>>,
    /// How fast a fixed mount's gun turns, radians per second (`tpp_fRotationSpeed`); `None`
    /// until [`GameplayWorld::resolve_enemy_attacks`] reads the parameter file
    /// ([`crate::turret::DEFAULT_TURN_RATE`] is used meanwhile).
    #[serde(default)]
    pub turn_rate: Option<f32>,
    /// How fast a fixed mount's gun speeds up and slows down, radians per second squared
    /// (`tpp_fGunAcceleration`, `tpp_fGunDecceleration`, T09-225); `None` until the file is read
    /// (the gun then turns at its full speed at once).
    #[serde(default)]
    pub gun_accel: Option<(f32, f32)>,
    /// What the gun of a fixed mount is doing: its turning and tilting (T09-225).
    #[serde(default)]
    pub gun: crate::turret::GunMotion,
    /// `Disappear` ran (T09-081, `crate::entities::GameplayWorld::level_flow_action`): not drawn,
    /// not hit, not targeted, not thinking, until `Appear`. The original also clears `en_bAlive`;
    /// here `alive` stays what it was, because `false` means dead (corpse, kill credit).
    #[serde(default)]
    pub hidden: bool,
    /// T09-093: `Disappear` played the puppet's disappear animation and it vanishes at this AI
    /// time (the animation's disappear event, T09-347), unless `Appear` comes first.
    #[serde(default)]
    pub vanish_at: Option<f32>,
    /// A new spawnee's brain waits until this AI time, while its spawnee animation plays.
    #[serde(default)]
    pub(crate) rising_until: Option<f32>,
    /// What the movement step reads of the puppet's `.ep` (T09-088, [`crate::motion`]): its
    /// environment records, abilities and difficulty switch. `None` until
    /// [`GameplayWorld::resolve_enemy_attacks`] reads the file, and for a class that neither
    /// walks nor flies by its own record (a turret): such a puppet moves at
    /// [`EnemyAttackProfile::chase_speed`] in the land medium, as before.
    #[serde(default)]
    pub motion: Option<Motion>,
    /// How the body touches the level's water (T09-098): only kept for a puppet that may swim or
    /// that has a breath limit ([`GameplayWorld::step_fluid_contacts`]); the swim and dive poses
    /// and the drowning come from it.
    #[serde(default)]
    pub fluid: FluidContact,
    /// `pbp_fKeepBreathPeriod` of its parameter file (T09-410), seconds; `None` without a breath
    /// limit: such a puppet never drowns.
    #[serde(default)]
    pub keep_breath: Option<f32>,
    /// Its dive clock (T09-410, [`GameplayWorld::step_puppet_breath`]).
    #[serde(default)]
    pub breath: crate::fluids::Breath,
    /// What the body's turning remembers between ticks (T09-097, [`crate::facing`]).
    #[serde(default)]
    pub turning: facing::Turning,
    /// The `.cb` action classes beyond melee, shoot and change-state: what they changed on the
    /// puppet and the generic behaviour that is running (T09-086, [`crate::action_run`]).
    #[serde(default)]
    pub actions: ActionRunner,
    /// What the brain's event moments remember (T09-079, [`crate::ai_moments`]): the hits waiting
    /// for their `Damage` moment, the last-damage record the health term reads, the state change a
    /// think point still has to apply.
    #[serde(default)]
    pub moments: MomentLog,
    /// What the foe manager senses with (T09-109, [`crate::senses`]): the threat sensitivity and
    /// the instance overrides of the placed record; the standard puppet until
    /// [`GameplayWorld::spawn_records`]/a spawner reads them off the record.
    #[serde(default)]
    pub senses: Senses,
    /// The brain's navigation mover and its failure fallback (T09-045, [`crate::navigation`]).
    #[serde(default)]
    pub nav: Navigator,
    /// The puppet's tactics, path markers and patrol (T09-046, [`crate::patrol`]).
    #[serde(default)]
    pub patrol: crate::patrol::PatrolState,
    /// Where a puppet with an `en_fAllowedMovingRange` is tied to (T09-831).
    #[serde(default)]
    pub moving_range: crate::movers::MovingRange,
    /// How it stands on the level's floor (T09-125, [`crate::ground`]).
    #[serde(default)]
    pub ground: crate::ground::Ground,
    /// It is on a launch arc this tick (T09-131: the fall pose; set by [`GameplayWorld::think_ai`]).
    #[serde(default)]
    pub on_arc: bool,
    /// The mover's part it stands on and where that part was a tick ago (T07-061): the part's
    /// motion since then carries it.
    #[serde(default)]
    riding: Option<Riding>,
    /// The door's hull it stands on and where that hull was a tick ago (T09-132).
    #[serde(default)]
    door_riding: Option<DoorRiding>,
    /// Its hull, the capsule that keeps it out of walls, props, doors and other puppets (T09-130,
    /// [`crate::hull`]): read from its model's default mechanism by
    /// [`GameplayWorld::resolve_enemy_attacks`], [`crate::hull::Hull::STAND_IN`] until then.
    #[serde(default)]
    pub hull: crate::hull::Hull,
    /// Its feelers and de-blocking (T09-130, [`crate::steer`]).
    #[serde(default)]
    pub steer: crate::steer::Steering,
    /// The record's two switches of the steering (`en_bDisableFeelers`, `en_bDisableDeblocking`).
    #[serde(default)]
    pub steer_switches: crate::steer::Switches,
    /// The placed record's `en_fStretch` (1 when it has none): with the parameter file's
    /// `pbp_fStretch` it makes the puppet's size, [`Self::puppet_stretch`].
    #[serde(default)]
    pub stretch: f32,
    /// The body record of its parameter file ([`crate::puppet_body`], T09-147): the file's
    /// stretch, the eye point and the shoot target. `None` until
    /// [`GameplayWorld::resolve_enemy_attacks`] reads it.
    #[serde(default)]
    pub body: Option<crate::puppet_body::PuppetBody>,
    /// Where it looks now ([`crate::spine_look`], T09-868): what turns the barrel it shoots from. `None` for one that
    /// does not look about, and on a ride.
    #[serde(default)]
    pub look: Option<crate::spine_look::Look>,
    /// Every primitive hull of its model's default mechanism, at stretch 1: what a shot meets
    /// ([`PuppetRuntime::hit_volumes`], T09-147). Empty until
    /// [`GameplayWorld::resolve_enemy_attacks`] reads the model.
    #[serde(default)]
    pub solids: std::sync::Arc<[crate::hull::Primitive]>,
    /// The mass of that mechanism, kilograms ([`crate::hull::mass_from_model`], T09-205): who
    /// gives way when the player walks into it. `None` until the model is read.
    #[serde(default)]
    pub mass: Option<f32>,
    /// The character tools in its hands (T09-215, [`crate::puppet_tools`]).
    #[serde(default)]
    pub tools: crate::puppet_tools::HeldTools,
}

/// The explosion of a puppet that died with `pdp_bExplodes` (T09-087), for the session to apply:
/// who is hurt, how much and how far is [`enemy_attacks::DeathExplosion`]'s. Also the damage
/// around a model that broke (T09-160).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PuppetExplosion {
    /// The exploding puppet: the dealer, and the one entity the blast never hurts.
    pub entity: EntityId,
    /// Its damage-target identity.
    pub dealer: TargetId,
    /// It is a prop or a piece of scenery that broke, no character ([`projectile::THING_DEALER`]).
    ///
    /// [`projectile::THING_DEALER`]: crate::projectile::THING_DEALER
    #[serde(default)]
    pub by_thing: bool,
    /// Its physics collider (left out of the line-of-sight casts).
    pub collider: ColliderId,
    /// Where it died.
    pub position: Vec3,
    /// The numbers.
    pub explosion: enemy_attacks::DeathExplosion,
}

/// `en_slAccuDamage` after a kill amount (`2147483647`) hit the puppet.
pub const KILL_ACCUMULATED_DAMAGE: i32 = 1_000_000;

/// The damage that decides whether a death explodes is forgotten once this long has passed since
/// the last hit (`docs/re/puppet-damage.md` section 1).
pub const ACCUMULATED_DAMAGE_SECONDS: f32 = 0.25;

/// The fastest a puppet's own motion is counted as (m/s): a bigger jump between two ticks is a
/// script's teleport and leaves it at rest.
const MAX_TRACKED_SPEED: f32 = 80.0;

/// About how many hulls a puppet's body has: the room its colliders are given ([`GameplayWorld::colliders`]).
const PUPPET_HULLS: usize = 8;

impl PuppetRuntime {
    /// Whether it is in the air: falling off a ledge or from a jump, or on a launch arc (T09-131).
    #[must_use]
    pub fn in_the_air(&self) -> bool {
        self.ground.is_falling() || self.on_arc
    }

    /// What the puppet's model, its clips, its sounds and its effects are found by: its parameter file
    /// ([`Self::params_path`]), with its own model when it was placed with one (T09-886).
    #[must_use]
    pub fn model_params(&self) -> Option<&str> {
        self.own_model_params
            .as_deref()
            .or(self.params_path.as_deref())
    }

    /// Work out how fast the puppet moved since the last tick ([`Self::velocity`]); a jump of
    /// more than [`MAX_TRACKED_SPEED`] is no motion.
    fn note_velocity(&mut self, dt: f32) {
        let moved = (self.position - self.velocity_from) / dt;
        self.velocity = if moved.length() > MAX_TRACKED_SPEED {
            Vec3::ZERO
        } else {
            moved
        };
        self.velocity_from = self.position;
    }

    /// `OnReceiveDamage`'s accumulation: a positive hit adds its amount, a kill amount sets
    /// [`KILL_ACCUMULATED_DAMAGE`], and a bullet kind does not count when the death record says so.
    pub(crate) fn note_damage(&mut self, amount: f32, damage_type: DamageType) {
        if amount <= 0.0 {
            return;
        }
        // A bullet that does not count still counts as the last hit.
        self.damage_memory = ACCUMULATED_DAMAGE_SECONDS;
        if self.death.is_some_and(|d| !d.counts(damage_type)) {
            return;
        }
        self.accumulated_damage = if amount >= queries::INSTAKILL_DAMAGE {
            KILL_ACCUMULATED_DAMAGE
        } else {
            self.accumulated_damage.saturating_add(amount as i32)
        };
    }

    /// A living puppet's step: the hits of a burst are forgotten after it
    /// ([`ACCUMULATED_DAMAGE_SECONDS`]).
    fn forget_damage(&mut self, dt: f32) {
        self.damage_memory -= dt;
        if self.damage_memory < 0.0 {
            self.accumulated_damage = 0;
        }
    }

    /// Whether the floor under the puppet is the level's business ([`crate::ground`]): a puppet
    /// that walks, not a fixed mount and not one in the air medium (a flier, an aircraft).
    #[must_use]
    pub fn walks_on_ground(&self) -> bool {
        self.legged && !self.fixed_mount && self.medium() != Medium::Air
    }

    /// Who hurt it since it last looked for foes: for a dead one, its killer (diagnostics).
    #[must_use]
    pub fn last_hurt_by(&self) -> Option<TargetId> {
        self.damaged_by
    }

    /// The seat whose hit it took last (the players share one [`TargetId`]): 0 is the host's (T08-122, a diagnostic of the
    /// co-op tools: whose hits count).
    #[must_use]
    pub fn last_hurt_by_seat(&self) -> u32 {
        self.damaged_by_seat
    }

    /// Whether the damage it has taken bursts it apart when it dies (`DoDying`'s test).
    fn explodes(&self) -> bool {
        self.death
            .is_some_and(|d| self.accumulated_damage >= d.threshold)
    }

    /// Alive and not hidden by a script: the puppets that are drawn, hit, targeted and thinking.
    #[must_use]
    pub fn present(&self) -> bool {
        self.alive && !self.hidden
    }

    /// Whether the puppet rides on something (T07-061).
    #[must_use]
    pub(crate) fn is_riding(&self) -> bool {
        self.riding.is_some()
    }

    /// The moving abilities the puppet has now: its `.ep`'s, changed by what its `.cb` actions
    /// did ([`crate::action_run::AbilityMask`]).
    #[must_use]
    pub fn abilities(&self) -> u32 {
        self.motion
            .map_or(0, |m| self.actions.status.abilities.apply(m.abilities))
    }

    /// The medium the band lookup uses (`brain-movement.md` section 2.1, [`crate::motion`]):
    /// land for a puppet whose record is unknown.
    #[must_use]
    pub fn medium(&self) -> Medium {
        self.motion
            .map_or(Medium::Land, |m| m.medium_in(self.abilities(), self.fluid))
    }

    /// The swim or dive pose a legged puppet is in while in the water medium (T09-098).
    #[must_use]
    pub fn water_pose(&self) -> Option<WaterPose> {
        self.motion
            .and_then(|m| m.water_pose(self.abilities(), self.fluid))
    }

    /// `GetDeclaredNominalVelocity` in the puppet's current medium: its environment record's
    /// speed range at `rnd` (the puppet's `en_fRnd`), else the profile's own number
    /// ([`EnemyAttackProfile::chase_speed`], or `fallback` with none).
    #[must_use]
    pub fn nominal_speed(&self, rnd: f32, fallback: f32) -> f32 {
        self.motion
            .and_then(|m| m.nominal_speed(self.medium(), rnd))
            .or_else(|| self.attack.as_ref().map(|a| a.chase_speed))
            .unwrap_or(fallback)
    }

    /// `CheckImpulseForKnockOut`/`StartKO` (`docs/re/puppet-legged-sequences.md` section 1): a
    /// knock-out starts (and `true` is returned) when `impulse`, the length of the added-up impulses of
    /// the burst of hits, is strictly greater than this puppet's own `kop_fKOKickImpulse`, the puppet is not already
    /// down, and the 0.25 s restart gate has elapsed. A no-op for a puppet with no resolved
    /// [`EnemyAttackProfile::knockout`] (never attempted `resolve_enemy_attacks`, or its own file
    /// has `kop_bCanBeInKO` unset — 72 of 82 legged files, module docs).
    fn try_start_knock_out(&mut self, impulse: f32) -> bool {
        if matches!(self.ko, KnockOutState::Down { .. }) || self.ko_restart_gate > 0.0 {
            return false;
        }
        let Some(ko) = self.attack.as_ref().and_then(|a| a.knockout) else {
            return false;
        };
        let starts = impulse > ko.kick_impulse;
        if starts {
            self.ko = KnockOutState::Down {
                remaining: ko.sleep + KNOCK_OUT_GET_UP_SECONDS,
            };
            self.ko_restart_gate = KO_RESTART_GATE_SECONDS;
        }
        starts
    }
}

impl DamageReceiver for PuppetRuntime {
    fn health(&self) -> f32 {
        self.health
    }

    fn armor(&self) -> f32 {
        self.armor
    }

    fn set_health_armor(&mut self, health: f32, armor: f32) {
        self.health = health.max(0.0);
        self.armor = armor.max(0.0);
    }

    fn is_alive(&self) -> bool {
        self.alive
    }

    fn set_alive(&mut self, alive: bool) {
        self.alive = alive;
    }

    fn alignment(&self) -> Alignment {
        self.alignment
    }

    fn is_player(&self) -> bool {
        false
    }

    fn sniper_multiplier(&self) -> f32 {
        self.sniper_multiplier
    }
}

/// **Chosen**: how far beyond a melee attack's own radius (`mb_fDamageRadius`, the band distance)
/// the real 3-D distance from a puppet's eye to the player's eye may be, **only where the
/// original's own test cannot be made**: a blow with no resolved attachment (or a puppet with no
/// clips), and the start of a swing of a puppet with no behaviour. A blow with its attachment
/// tests the blast's sphere against the foe's body (`docs/re/puppet-attacks.md` section 7) and
/// takes no slack. Large enough that a same-floor hit at the band's edge always lands (the two
/// eyes differ by under a metre), small enough that a puppet one storey below does not.
pub const MELEE_REACH_SLACK: f32 = 1.0;

/// Which attack [`GameplayWorld::think_ai`] is about to fire, worked out *before* calling
/// [`crate::ai::step`] (private: `think_ai`'s own bookkeeping, not part of the module's API).
/// What [`GameplayWorld::resolve_enemy_attacks`] learned about one parameter file plus behaviour
/// file pair (T09-063): enough to equip a puppet, or a copy of it made later.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct ResolvedPuppet {
    /// The profile (resolved or the shared fallback).
    attack: EnemyAttackProfile,
    /// The land speed range its nominal speed is drawn from; `None` for the fallback profile.
    speed_range: Option<(f32, f32)>,
    /// The compiled behaviour and the puppet's attack tables, when its `.cb` loaded.
    brain: Option<PuppetBrain>,
    /// The record named a `.cb` that did not load or compile.
    behavior_failed: bool,
    /// The movement record of the parameter file ([`Motion`]).
    motion: Option<Motion>,
    /// The parameter file's size class, which says how a multiplied spawner fits its group into
    /// a formation (T09-817).
    #[serde(default = "small_enemy")]
    enemy_size: u8,
    /// The behaviour's animation ids resolved for the puppet's model (T09-090), when the model
    /// could be read.
    clips: Option<crate::model_clips::SharedClips>,
    /// What its death does ([`enemy_attacks::resolve_death`], T09-087).
    death: Option<enemy_attacks::DeathExplosion>,
    /// How its body stays and sinks (T09-309).
    #[serde(default)]
    corpse: enemy_attacks::CorpseConfig,
    /// The hull of its model's default mechanism (T09-130, [`crate::hull`]).
    hull: Option<crate::hull::Hull>,
    /// The body record of its parameter file (T09-147, [`crate::puppet_body`]).
    body: Option<crate::puppet_body::PuppetBody>,
    /// Every primitive hull of its model's default mechanism (T09-147, what a shot meets).
    solids: std::sync::Arc<[crate::hull::Primitive]>,
    /// The mass of that mechanism (T09-205).
    mass: Option<f32>,
    /// What its parameter file says about tools (T09-215).
    loadout: Option<Arc<crate::puppet_tools::Loadout>>,
    /// Its parameter file's kill score ([`kill_score::resolve_one`]).
    #[serde(default)]
    kill_score: i64,
    /// Its parameter file's sniper multiplier ([`kill_score::resolve_sniper_multiplier`]).
    #[serde(default = "whole")]
    sniper_multiplier: f32,
    /// Its parameter file's breath period ([`PuppetRuntime::keep_breath`]).
    #[serde(default)]
    keep_breath: Option<f32>,
    /// How fast a turret turns ([`PuppetRuntime::turn_rate`]); `None` for a file of anything else.
    #[serde(default)]
    turn_rate: Option<f32>,
    /// How its gun speeds up and slows down ([`PuppetRuntime::gun_accel`]).
    #[serde(default)]
    gun_accel: Option<(f32, f32)>,
    /// How far its gun tilts ([`crate::turret::GunMotion::limits`], T09-245).
    #[serde(default)]
    gun_limits: Option<(f32, f32)>,
}

/// An enemy's nominal health on this difficulty (T09-031b): the parameter file's health times
/// `dif_fEnemyHealthMultiplier`, cut to a whole number (the original truncates the product to an
/// integer; here exactly, in thousandths). Tourist halves it: 75 becomes 37. No floor: a 1-point
/// enemy has 0 on Tourist, as in the original.
#[must_use]
pub fn enemy_nominal_health(nominal: f32, enemy_health: Milli) -> f32 {
    if !(nominal.is_finite() && nominal > 0.0) {
        return nominal;
    }
    // Health in the parameter files is a whole number; a fraction is dropped first.
    let base = nominal.min(u32::MAX as f32) as u32;
    enemy_health.apply_u32(base, Rounding::Down) as f32
}

/// A multiplier that changes nothing (what a save made before the member was read gets).
fn whole() -> f32 {
    1.0
}

impl ResolvedPuppet {
    /// Equip `puppet`: the profile with the nominal speed drawn for **this** puppet from the
    /// range, the brain, and its start state ([`PuppetRuntime::default_state`], else `Default`)
    /// beginning at `now`. `enemy_health` is the difficulty's `dif_fEnemyHealthMultiplier`
    /// (T09-031b).
    fn apply(&self, puppet: &mut PuppetRuntime, now: f32, enemy_health: Milli) {
        let mut attack = self.attack.clone();
        if let Some((min, max)) = self.speed_range {
            attack.chase_speed = enemy_attacks::nominal_speed(min, max, puppet.entity);
        }
        puppet.motion = self.motion;
        puppet.keep_breath = self.keep_breath;
        puppet.death = self.death;
        puppet.corpse = self.corpse;
        puppet.kill_score = self.kill_score;
        puppet.sniper_multiplier = self.sniper_multiplier;
        if puppet.fixed_mount {
            puppet.turn_rate = self.turn_rate;
            puppet.gun_accel = self.gun_accel;
            puppet.gun.limits = self.gun_limits;
        }
        // `OnBoot`: health and its maximum are the parameter file's nominal health, whatever the
        // placement stored (T09-062). A puppet already hurt keeps what it has.
        if let Some(nominal) = self.body.and_then(|b| b.max_health)
            && puppet.health == puppet.max_health
            && !puppet.script.health_set
        {
            let nominal = if puppet.alignment == Alignment::Evil {
                enemy_nominal_health(nominal, enemy_health)
            } else {
                nominal
            };
            puppet.health = nominal;
            puppet.max_health = nominal;
        }
        puppet.body = self.body;
        puppet.solids = self.solids.clone();
        puppet.mass = self.mass;
        // T09-215: the tools its parameter file puts in its hands.
        if puppet.tools.loadout.is_none() {
            puppet.tools.loadout = self.loadout.clone();
        }
        puppet.tools.mount();
        // The model and its mechanism are made at the puppet's stretch (T09-134, T09-147).
        puppet.hull = self
            .hull
            .unwrap_or(crate::hull::Hull::STAND_IN)
            .scaled(puppet.puppet_stretch());
        puppet.actions.set_clips(self.clips.clone());
        // The speed other readers (the animation's walk/run split) see is the one of the puppet's
        // own medium, not always the land record's.
        if let Some(speed) = puppet.motion.and_then(|m| {
            m.nominal_speed(
                m.medium(puppet.actions.status.abilities.apply(m.abilities)),
                enemy_attacks::deterministic_unit(puppet.entity),
            )
        }) {
            attack.chase_speed = speed;
        }
        puppet.attack = Some(attack);
        if let Some(brain) = &self.brain {
            let state = brain.def.initial_state(puppet.default_state.as_deref());
            brain::enter_state(
                &mut puppet.blackboard,
                u16::try_from(state).unwrap_or(0),
                now,
            );
            puppet.brain = Some(brain.clone());
        }
    }
}

/// A turret's turning rate, how its gun speeds up and slows down, and how far it tilts.
type TurretTurning = (f32, Option<(f32, f32)>, Option<(f32, f32)>);

/// The file the member `name` of a puppet's record names.
fn puppet_file(record: &Record, name: &str) -> Option<String> {
    match record.find(&MemberKey::named("SPuppetEntity", name)) {
        Some(RecordValue::File(p) | RecordValue::Text(p)) if !p.is_empty() => Some(p.clone()),
        _ => None,
    }
}

/// What the model of a puppet placed or made from `record` is found by ([`PuppetRuntime::model_params`]).
fn template_model_params(record: &Record) -> Option<String> {
    let params = puppet_file(record, "en_pppPuppetParams")?;
    Some(match puppet_file(record, "en_pmcInstanceModel") {
        Some(model) => crate::model_clips::own_model_params(&params, &model),
        None => params,
    })
}

/// A parameter file's attack profile and the land speed range its nominal speed comes from.
type RangedProfile = (EnemyAttackProfile, (f32, f32));

/// What the game's files say of a level's enemies, read before they are told ([`GameplayWorld::enemy_files`], T02-048).
#[derive(Default)]
pub(crate) struct EnemyFiles {
    files: ResolveFiles,
    /// What the parameter files say of the enemies as rides, by path.
    rides: BTreeMap<String, Option<crate::rides::RideProfile>>,
}

/// The files one [`GameplayWorld::resolve_enemy_attacks`] call has read so far, by path.
#[derive(Default)]
struct ResolveFiles {
    attacks: BTreeMap<String, Option<RangedProfile>>,
    motions: BTreeMap<String, Option<Motion>>,
    tables: BTreeMap<String, enemy_attacks::AttackTables>,
    behaviors: BTreeMap<String, Option<std::sync::Arc<behavior::CompiledBehavior>>>,
    /// Each model read for its clips (T09-090), by path.
    models: BTreeMap<String, Option<std::sync::Arc<crate::model_clips::ModelClips>>>,
    /// Each parameter file's model clips and default lerp time (T09-080: the clips a script's
    /// `PlayAnim*` on a character needs).
    puppet_models: BTreeMap<String, Option<(std::sync::Arc<crate::model_clips::ModelClips>, f32)>>,
    /// How each parameter file's character bends its upper body (T09-871).
    spines: BTreeMap<String, Option<std::sync::Arc<crate::spine_look::LookParams>>>,
    /// The parameter files that forbid auto-aim (T09-191).
    no_auto_aim: std::collections::BTreeSet<String>,
    /// The external animation sets those models share.
    sets: crate::model_clips::SetCache,
    /// The animation ids of a behaviour resolved for a parameter file's model.
    clip_tables: BTreeMap<(String, String), Option<crate::model_clips::SharedClips>>,
    /// Each parameter file's kill score and sniper multiplier.
    misc: BTreeMap<String, (i64, f32)>,
    /// Each turret file's turning rate and its gun's acceleration.
    turrets: BTreeMap<String, Option<TurretTurning>>,
    /// The death records (T09-087).
    deaths: BTreeMap<String, Option<enemy_attacks::DeathExplosion>>,
    /// The corpse records (T09-309).
    corpses: BTreeMap<String, enemy_attacks::CorpseConfig>,
    /// The hull of each parameter file's model (T09-130) and every primitive hull of it (T09-147).
    hulls: BTreeMap<String, ModelHulls>,
    /// The body record of each parameter file (T09-147).
    bodies: BTreeMap<String, Option<crate::puppet_body::PuppetBody>>,
    /// Each parameter file's breath period (T09-410).
    breaths: BTreeMap<String, Option<f32>>,
    /// What each parameter file says about tools (T09-215).
    loadouts: BTreeMap<String, Option<Arc<crate::puppet_tools::Loadout>>>,
    /// Each tool file those name, by its path in lower case.
    tool_specs: BTreeMap<String, Option<Arc<crate::puppet_tools::ToolSpec>>>,
}

impl ResolveFiles {
    /// Read what [`Self::resolve`] will ask for `kinds`, a kind at a time on the threads of the load (T02-048). Every
    /// answer depends on its files alone, so it is the same whoever reads it.
    fn read_ahead(&mut self, vfs: &dyn Vfs, kinds: &[(String, Option<String>)]) {
        // It is part of what is made from the files, not of what is kept of them.
        let fallback = AiProfile::default();
        let read = |(params, behavior): &(String, Option<String>)| {
            let mut files = Self::default();
            files.resolve(vfs, Some(params), behavior.as_deref(), &fallback);
            files
        };
        in_order(kinds, KEPT, read, |_, files| self.take_over(files));
    }

    /// Add what `other` has read, which for the same file is the same.
    fn take_over(&mut self, other: Self) {
        fn add<K: Ord, V>(to: &mut BTreeMap<K, V>, from: BTreeMap<K, V>) {
            for (key, value) in from {
                to.entry(key).or_insert(value);
            }
        }
        let Self {
            attacks,
            motions,
            tables,
            behaviors,
            models,
            puppet_models,
            spines,
            mut no_auto_aim,
            sets,
            clip_tables,
            misc,
            turrets,
            deaths,
            corpses,
            hulls,
            bodies,
            breaths,
            loadouts,
            tool_specs,
        } = other;
        add(&mut self.attacks, attacks);
        add(&mut self.motions, motions);
        add(&mut self.tables, tables);
        add(&mut self.behaviors, behaviors);
        add(&mut self.models, models);
        add(&mut self.puppet_models, puppet_models);
        add(&mut self.spines, spines);
        self.no_auto_aim.append(&mut no_auto_aim);
        self.sets.take_over(sets);
        add(&mut self.clip_tables, clip_tables);
        add(&mut self.misc, misc);
        add(&mut self.turrets, turrets);
        add(&mut self.deaths, deaths);
        add(&mut self.corpses, corpses);
        add(&mut self.hulls, hulls);
        add(&mut self.bodies, bodies);
        add(&mut self.breaths, breaths);
        add(&mut self.loadouts, loadouts);
        add(&mut self.tool_specs, tool_specs);
    }

    /// Resolve one parameter/behaviour file pair. The nominal speed in the returned profile is a
    /// placeholder: [`ResolvedPuppet::apply`] draws it for each puppet from the range.
    fn resolve(
        &mut self,
        vfs: &dyn Vfs,
        params: Option<&str>,
        behavior_path: Option<&str>,
        fallback: &AiProfile,
    ) -> ResolvedPuppet {
        let attack = params.and_then(|path| {
            self.attacks
                .entry(path.to_string())
                .or_insert_with(|| {
                    enemy_attacks::resolve_with_range(vfs, path, EntityId::NULL).ok()
                })
                .clone()
        });
        let (attack, speed_range) = match attack {
            Some((profile, range)) => (profile, Some(range)),
            None => (EnemyAttackProfile::fallback(fallback), None),
        };
        let motion = params.and_then(|path| {
            *self
                .motions
                .entry(path.to_string())
                .or_insert_with(|| Motion::read(vfs, path))
        });
        let mut brain = None;
        let mut behavior_failed = false;
        let mut clips = None;
        if let Some(params) = params {
            self.puppet_model(vfs, params);
        }
        if let Some(path) = behavior_path {
            let def = self
                .behaviors
                .entry(path.to_string())
                .or_insert_with(|| {
                    let def = once("behaviour", path, || {
                        behavior::load(vfs, path).ok().map(std::sync::Arc::new)
                    });
                    (*def).clone()
                })
                .clone();
            match def {
                Some(def) => {
                    let attacks = params.map_or_else(Default::default, |p| {
                        self.tables
                            .entry(p.to_string())
                            .or_insert_with(|| {
                                enemy_attacks::resolve_tables(vfs, p).unwrap_or_default()
                            })
                            .clone()
                    });
                    if let Some(params) = params {
                        clips = self.clip_table(vfs, params, path, &def, &attacks);
                    }
                    brain = Some(PuppetBrain { def, attacks });
                }
                None => behavior_failed = true,
            }
        }
        let death = params.and_then(|path| {
            *self
                .deaths
                .entry(path.to_string())
                .or_insert_with(|| enemy_attacks::resolve_death(vfs, path))
        });
        let corpse = params.map_or_else(Default::default, |path| {
            *self
                .corpses
                .entry(path.to_string())
                .or_insert_with(|| enemy_attacks::resolve_corpse_config(vfs, path))
        });
        let (hull, solids, mass) = params.map_or_else(ModelHulls::default, |path| {
            self.hulls
                .entry(path.to_string())
                .or_insert_with(|| model_hulls(vfs, path))
                .clone()
        });
        let body = params.and_then(|path| {
            *self
                .bodies
                .entry(path.to_string())
                .or_insert_with(|| crate::puppet_body::PuppetBody::read(vfs, path))
        });
        let loadout = params.and_then(|path| {
            if !self.loadouts.contains_key(path) {
                let specs = &mut self.tool_specs;
                let loadout = crate::puppet_tools::Loadout::read(vfs, path, &mut |tool| {
                    specs
                        .entry(tool.to_ascii_lowercase())
                        .or_insert_with(|| {
                            let spec = once("tool", &tool.to_ascii_lowercase(), || {
                                crate::puppet_tools::ToolSpec::read(vfs, tool).map(Arc::new)
                            });
                            (*spec).clone()
                        })
                        .clone()
                });
                self.loadouts
                    .insert(path.to_string(), loadout.map(Arc::new));
            }
            self.loadouts.get(path).cloned().flatten()
        });
        let (kill_score, sniper_multiplier) = params.map_or((0, 1.0), |path| {
            *self.misc.entry(path.to_string()).or_insert_with(|| {
                (
                    kill_score::resolve_one(vfs, Some(path)),
                    kill_score::resolve_sniper_multiplier(vfs, Some(path)),
                )
            })
        });
        let keep_breath = params.and_then(|path| {
            *self
                .breaths
                .entry(path.to_string())
                .or_insert_with(|| crate::puppet_body::read_keep_breath_period(vfs, path))
        });
        let turret = params.and_then(|path| {
            *self.turrets.entry(path.to_string()).or_insert_with(|| {
                let rate = crate::turret::read_turn_rate(vfs, path)?;
                Some((
                    rate,
                    crate::turret::read_gun_acceleration(vfs, path),
                    crate::turret::read_pitch_limits(vfs, path),
                ))
            })
        });
        ResolvedPuppet {
            attack,
            speed_range,
            keep_breath,
            turn_rate: turret.map(|(rate, ..)| rate),
            gun_accel: turret.and_then(|(_, accel, _)| accel),
            gun_limits: turret.and_then(|(.., limits)| limits),
            kill_score,
            sniper_multiplier,
            brain,
            behavior_failed,
            motion,
            enemy_size: params
                .and_then(|path| crate::motion::read_enemy_size(vfs, path))
                .unwrap_or_else(small_enemy),
            clips,
            death,
            corpse,
            hull,
            body,
            solids,
            mass,
            loadout,
        }
    }
}

/// The size class of a parameter file that does not say: the class's own default.
fn small_enemy() -> u8 {
    1
}

/// The widest hull radius, metres, a boss has and still collides with the scenery as any character does
/// (T09-262). At the size they are placed: Kleerofski's is 3.0 m (one capsule), ZumZum's 5.3 m, the
/// Transformer's 8.3 m (a hanging prop of its arena stops it for good), Prince Chan's 13 m and Kwongo's
/// 129 m. A wider one is not stopped by the scenery and is not in the crowd (the characters walk
/// through it), but what it kicks and breaks is measured to its own parts' hulls
/// (`entities_ride_kicks`, T09-262).
const ORDINARY_BOSS_RADIUS: f32 = 3.5;

/// T09-873: a hull wider than this (the Pyramid's is 252 m, Kwongo's 129 m) is no body of the crowd whether or not its
/// script has registered it as the boss yet: the Pyramid stands in the level from its first chapter, and its cylinder
/// would shove every character within 250 m and make every other one look that far for neighbours.
const HUGE_BODY_RADIUS: f32 = 30.0;

/// What a puppet model's default mechanism gives: the hull it collides with, every primitive
/// hull of it and its mass.
type ModelHulls = (
    Option<crate::hull::Hull>,
    std::sync::Arc<[crate::hull::Primitive]>,
    Option<f32>,
);

/// [`ModelHulls`] of the model of parameter file `params`.
fn model_hulls(vfs: &dyn Vfs, params: &str) -> ModelHulls {
    let read = |file: &str| vfs.read(&ss2_vfs::VfsPath::new(file).ok()?).ok();
    let Some(bytes) = crate::model_clips::puppet_model_path(vfs, params).and_then(|m| read(&m))
    else {
        return ModelHulls::default();
    };
    (
        crate::hull::Hull::from_model(&bytes, &read),
        crate::hull::primitives_from_model(&bytes, &read).into(),
        crate::hull::mass_from_model(&bytes, &read),
    )
}

impl ResolveFiles {
    /// The model clips and default lerp time of parameter file `params` (read once).
    fn puppet_model(
        &mut self,
        vfs: &dyn Vfs,
        params: &str,
    ) -> Option<(std::sync::Arc<crate::model_clips::ModelClips>, f32)> {
        use crate::model_clips::{ModelClips, puppet_model};

        let (models, sets) = (&mut self.models, &mut self.sets);
        let no_auto_aim = &mut self.no_auto_aim;
        self.spines
            .entry(params.to_string())
            .or_insert_with(|| crate::spine_look::LookParams::read(vfs, params).map(Arc::new));
        self.puppet_models
            .entry(params.to_string())
            .or_insert_with(|| {
                let found = puppet_model(vfs, params)?;
                if !found.auto_aim {
                    no_auto_aim.insert(params.to_string());
                }
                let clips = models
                    .entry(found.path.clone())
                    .or_insert_with(|| ModelClips::shared(vfs, &found.path, sets))
                    .clone()?;
                Some((clips, found.lerp))
            })
            .clone()
    }

    /// The behaviour's animation ids resolved for the model of parameter file `params` (once per
    /// pair); `None` when the behaviour names no animation or the model could not be read.
    fn clip_table(
        &mut self,
        vfs: &dyn Vfs,
        params: &str,
        behavior_path: &str,
        def: &behavior::CompiledBehavior,
        attacks: &enemy_attacks::AttackTables,
    ) -> Option<crate::model_clips::SharedClips> {
        use crate::model_clips::{ClipTable, behavior_animation_ids};

        let key = (params.to_string(), behavior_path.to_string());
        if let Some(done) = self.clip_tables.get(&key) {
            return done.clone();
        }
        // The behaviour's animations, and (T09-087) the swings' scheme terms and the clips of the
        // shooting processes by their own names.
        let mut ids = behavior_animation_ids(def);
        let (terms, plain) = attacks.animation_ids();
        ids.extend(terms);
        ids.sort();
        ids.dedup();
        let table = if ids.is_empty() && plain.is_empty() {
            None
        } else {
            let model = self.puppet_model(vfs, params);
            // Read with the model.
            let look = self.spines.get(params).cloned().flatten();
            let shots = attacks.series.iter().flat_map(|(_, s)| &s.blasts);
            let blows = attacks.swings.iter().flat_map(|(_, s)| &s.blasts);
            let barrels =
                (shots.map(|b| b.attachment.clone())).chain(blows.map(|b| b.attachment.clone()));
            model.map(|(model, lerp)| {
                std::sync::Arc::new(
                    ClipTable::new(&model, ids.iter().map(String::as_str))
                        .with_plain(&model, plain.iter().map(String::as_str), lerp)
                        .with_spine(&model, look.as_deref(), barrels),
                )
            })
        };
        self.clip_tables.insert(key, table.clone());
        table
    }
}

/// `Copy` (both payloads are) so `think_ai` can both match it for the attack event and read it
/// again afterwards for [`puppet_anim::AttackFireKind`] without fighting the borrow checker.
#[derive(Clone, Copy)]
// (A class is plain data, copied; boxing it would cost the `Copy` of the attack.)
#[allow(clippy::large_enum_variant)]
enum PendingAttack {
    /// The resolved melee damage.
    Melee(f32),
    /// The first blast's own resolved projectile class (`None` for a blast with bullets), the
    /// blast count and the first blast's bullets (T09-112).
    Shoot(
        Option<crate::projectile::ProjectileClass>,
        u32,
        Option<crate::enemy_bullets::BulletShot>,
    ),
    /// An action of a real `.cb` behaviour that fires no attack event (T09-063: a state change,
    /// or nothing yet chosen); what a behaviour's melee/shoot actions fire is resolved into the
    /// two variants above by `crate::brain::execute`.
    Brain,
}

impl PuppetRuntime {
    /// Whether this puppet takes `hit` at all (T09-227; `docs/re/puppet-entity-classes.md`
    /// section 7, `ReceivesDamageFrom`, and `docs/re/puppet-damage.md` section 1 step 1). A hit
    /// from another puppet of its own character class ([`Self::kin`]) counts only when it is an
    /// explosion: kleers do not kill each other with their bones (T09-843). A hit
    /// with no dealer ([`crate::projectile::NO_DEALER`]: a script's damage), one the puppet
    /// dealt itself, and the kill sentinel always count. Otherwise an evil or neutral puppet
    /// takes it from anyone, and every other one (good, semi-neutral: the Simbas, the
    /// civilians) only from an evil dealer. The player counts as good; a dealer is evil unless
    /// it is the player or one of the characters that are not evil ([`Self::friends`]).
    fn receives_damage_from(&self, hit: &DamageHit) -> bool {
        if hit.dealer == crate::projectile::NO_DEALER
            || hit.dealer == self.target_id
            || hit.amount >= KILL_SENTINEL
        {
            return true;
        }
        if hit.damage_type != crate::projectile::DamageType::Explosion
            && self.kin.contains(&hit.dealer)
        {
            return false;
        }
        if matches!(self.alignment, Alignment::Evil | Alignment::Neutral) {
            return true;
        }
        hit.dealer != crate::play::PLAYER_TARGET && !self.friends.contains(&hit.dealer)
    }
}

impl PuppetRuntime {
    /// Whether `dealer`'s ordinary damage counts on this puppet (`ReceivesDamageFrom`, the side
    /// rule of `receives_damage_from`), for the things that ask before they act, such as
    /// the flamer's fire (T09-015l).
    #[must_use]
    pub fn takes_damage_from(&self, dealer: TargetId) -> bool {
        self.receives_damage_from(&DamageHit {
            impulse: None,
            amount: 1.0,
            damage_type: crate::projectile::DamageType::Heat,
            dealer,
            direction: Vec3::ZERO,
            point: self.position,
        })
    }
}

impl PuppetRuntime {
    /// Whether nothing stops this puppet on its way: a boss whose model hull is wider than
    /// [`ORDINARY_BOSS_RADIUS`] (T09-262; **stand-in**, the hull of such a boss catches on the scenery).
    fn walks_free(&self) -> bool {
        self.hull.radius > HUGE_BODY_RADIUS
            || (self.script.boss && self.hull.radius > ORDINARY_BOSS_RADIUS)
    }

    /// Whether a closing door or mover puts this puppet out of its way (T09-132). Never one that
    /// [`Self::walks_free`] (T09-771): it stands in the scenery by design, and the search for a free
    /// place reaches a whole hull radius away (129 m for Kwongo).
    fn can_be_wedged(&self) -> bool {
        self.present() && self.walks_on_ground() && !self.walks_free()
    }
}

impl DamageTarget for PuppetRuntime {
    fn target_id(&self) -> TargetId {
        self.target_id
    }

    fn collider_id(&self) -> ColliderId {
        self.collider_id
    }

    fn position(&self) -> Vec3 {
        self.position
    }

    fn aim_point(&self) -> Vec3 {
        self.shoot_target()
    }

    fn blast_points(&self) -> [Vec3; 3] {
        PuppetRuntime::blast_points(self)
    }

    fn blast_points_at(&self, _centre: Vec3) -> Vec<Vec3> {
        self.hull_points()
    }

    /// A kick still touches the body on its vertical axis.
    fn kick_point_at(&self, centre: Vec3) -> Vec3 {
        let [low, middle, high] = PuppetRuntime::blast_points(self);
        [middle, high].into_iter().fold(low, |best, p| {
            if p.distance(centre) < best.distance(centre) {
                p
            } else {
                best
            }
        })
    }

    /// A homing shot of the player's only picks evil puppets (T09-015).
    fn is_enemy_of_player(&self) -> bool {
        self.alignment == Alignment::Evil
    }

    /// A homing shot of an evil puppet picks who stands with the player (T09-880).
    fn is_enemy_of_evil(&self) -> bool {
        crate::senses::can_be_enemy_to_alignment(Alignment::Evil, self.alignment)
    }

    fn body_kick(&mut self, impulse: Vec3) {
        self.kick_body(impulse);
    }

    fn is_puppet(&self) -> bool {
        true
    }

    /// `pbp_bForcesPiercingProjectileToExplode` of its parameter file (T09-328).
    fn forces_piercing_to_explode(&self) -> bool {
        self.body.is_some_and(|b| b.forces_piercing_to_explode)
    }

    /// Its health and armour, times its parameter file's multiplier (T09-787). A boss, one with
    /// a shield or armour of its own, an invulnerable one and one on the dealer's side are never
    /// gone through (stand-in: what the original does with those was not read).
    fn piercing_resilience(&self, dealer: TargetId) -> Option<f32> {
        let whole = self.script.boss
            || self.invulnerable
            || self.tools.has_shields()
            || self.tools.has_armour()
            || !self.takes_damage_from(dealer);
        (!whole)
            .then(|| (self.health + self.armor) * self.body.map_or(1.0, |b| b.piercing_resilience))
    }

    /// Runs `hit` through [`crate::damage::receive_damage`] (module docs on the armour split,
    /// `crate::damage` module docs on the pipeline itself). The hit's impulse does not move a
    /// living puppet: it adds up in `corpse_fall::DeathMotion` for the knock-out and the body it
    /// leaves (a melee kick's own push is [`Self::body_kick`]). A dealer is evil unless it is the player or a character that is not evil; the
    /// co-op divisor is exercised by `crate::damage`'s own unit tests only, until a co-op session
    /// exists.
    fn receive_damage(&mut self, hit: DamageHit) -> bool {
        if !self.alive {
            // T09-586: the rest of the volley that killed it still pushes its body, and counts
            // towards tearing it apart: a shotgun's pellets are one shot.
            self.death_motion.hit(&hit);
            self.note_damage(hit.amount, hit.damage_type);
            return false;
        }
        // T09-076: `BeInvulnerable` ignores everything but an instant kill.
        // T09-144: and not a kill-all cheat or a Serious Bomb, which respect it.
        if self.invulnerable && !pierces_invulnerability(hit.amount, hit.damage_type) {
            return false;
        }
        // T09-020a: the registered boss ignores an instant kill.
        if self.script.boss && hit.amount >= queries::INSTAKILL_DAMAGE {
            return false;
        }
        // T09-215: a shield soaks a hit on the part it covers (the neanderthal's left hand);
        // T09-020g: a part that is armour of its own takes nothing (the Pyramid's doors).
        // T09-270: a blast's point is its centre, mostly off the body: it meets the nearest part.
        let blast = hit.damage_type == crate::projectile::DamageType::Explosion
            && hit.dealer != crate::projectile::NO_DEALER
            && hit.amount < KILL_SENTINEL;
        if self.tools.has_shields()
            && let Some(part) = if blast {
                self.part_nearest(hit.point)
            } else {
                self.part_at(hit.point)
            }
            && self.tools.shield_soaks(part, hit.amount)
        {
            return false;
        }
        // T09-270: a body with armour of its own (the Pyramid) is not hurt by what it dealt itself:
        // its fireballs burst on its own slopes, where the part nearest to the centre need not be
        // armour, so the six-fold of an evil dealer on an evil victim
        // used to take 300 points a fireball off the boss with nobody shooting at it.
        if hit.dealer == self.target_id && hit.amount < KILL_SENTINEL && self.tools.has_armour() {
            return false;
        }
        // T09-227: the side rule (`ReceivesDamageFrom`): a character that is not evil takes
        // hits only from an evil dealer, so the player cannot hurt the Simbas.
        if !self.receives_damage_from(&hit) {
            return false;
        }
        // T09-076: `ReportDamage` is a one-shot armed for the next hit that lands.
        if self.report_damage && hit.amount > 0.0 {
            self.report_damage = false;
            self.damaged_pending = true;
        }
        // T09-087: the damage that decides whether the death explodes counts the original
        // amount, not the scaled one (`puppet-damage.md` section 1 step 3).
        self.note_damage(hit.amount, hit.damage_type);
        let damage = damage::Damage {
            amount: hit.amount,
            damage_type: hit.damage_type,
            dealer: Dealer::Puppet(hit.dealer),
            direction: hit.direction,
            point: hit.point,
        };
        // T09-087: a hit dealt by another puppet (a blast of an exploding enemy, an enemy's own
        // shot) is an evil dealer's; `gpp_bEnemiesCanFightEachother` is 1 in the data
        // (`docs/re/player-rules.md`), so an evil victim takes it six times over. Every other
        // dealer is the player or a character on another side (T09-171). A hit nobody dealt (a
        // script's `macInflictDamage`, whose dealer is a null handle in the original: T09-020c,
        // the gong of `3_5` takes 5000 and not 30000) has no side, and neither has the blast of a
        // thing or what a puppet does to itself: lava, its own rocket (T09-946).
        let from_puppet =
            hit.dealer != crate::play::PLAYER_TARGET && !self.friends.contains(&hit.dealer);
        let sideless = [
            crate::projectile::NO_DEALER,
            crate::projectile::THING_DEALER,
            self.target_id,
        ];
        let dealer_alignment = if sideless.contains(&hit.dealer) {
            None
        } else if from_puppet {
            Some(Alignment::Evil)
        } else {
            Some(Alignment::Good)
        };
        let ctx = damage::ReceiveContext {
            enemies_can_fight_each_other: true,
            coop_enemy_strength: self.coop_strength,
            ..damage::ReceiveContext::single_player(1.0)
        };
        let outcome = damage::receive_damage(&damage, dealer_alignment, self, &ctx);
        self.death_motion.hit(&hit);
        if outcome.died {
            self.death_push = hit.direction;
        }
        // T09-171: the brain learns who did it (`OnBrainDamaged`).
        if outcome.scaled_amount > 0.0 {
            self.damaged_by = Some(hit.dealer);
            self.damaged_by_seat = breakables::acting_seat();
            // T09-020e: what `GetLastDamage` reads (`5_7_bossarena` plays the Dragon's wound
            // sound for a hit of 5000 or more).
            self.script.last_damage = (outcome.scaled_amount.round() as i64).max(1);
        }
        if !outcome.died && outcome.scaled_amount > 0.0 {
            // T09-079: the brain's `Damage` moment, handled by the next `think_ai` tick.
            self.moments
                .record_hit(outcome.scaled_amount as i32, self.health as i32);
        }
        // T09-020a: a boss is not shoved. The original's impulse moves a body of its mass
        // imperceptibly; the position offset here would bury it.
        if let Some(knockback) = outcome.knockback
            && !self.script.boss
            && self.vigour.is_ball()
        {
            // T09-297: a rolling ball is a body of the physics: the hit's impulse sets it going if
            // the burst it belongs to is hard enough, and it is not moved by hand.
            let impulse = knockback / damage::KNOCKBACK_METRES_PER_IMPULSE;
            let mass = self.mass.unwrap_or(crate::solid_bodies::PLAYER_MASS);
            self.vigour.push(impulse, self.accumulated_damage, mass);
        } else if !outcome.died && !self.script.boss {
            // A shot does not move a living puppet (the knock-back by damage is deathmatch's); the
            // impulses of the burst, added up, may knock it out, and then push it.
            let impulse = self.death_motion.burst();
            if self.try_start_knock_out(impulse.length()) {
                self.death_push = hit.direction;
                self.death_motion.push(impulse, self.mass);
            }
        }
        outcome.died
    }
}

/// Whether a placed puppet, item or prop `record` is a **dormant spawner template** rather than a
/// live entity (`docs/re/brain-assignment.md` section 1, `docs/re/puppet-classes.md` section 4).
/// `owner` is the class that declares the two members: the entity's own spawner link
/// (`en_henSpawner`) is set, or it is a multi-spawner template (`en_bMultiSpawnerTemplate`).
/// The original's boot step for puppets, items and props tests exactly these two members and does
/// nothing else for such an entity (no renderable, no think, no registration with the world
/// info): its spawner copies the record when a script starts the spawner. A record that has
/// neither member (a synthetic or hand-built one) is live.
///
/// Member numbers by class (`docs/re/wld-entity-schema.md`): puppets and items `.30`/`.40`,
/// props `.50`/`.52`. Checked on all 46 retail worlds: every record a spawner owns
/// (`SSpawnerEntity.120`) has its link set (2,195 puppets, 1,492 items, 36 props), and every
/// puppet with the multi-spawner flag (84) has no link.
/// The quantities of an ammunition pack record's list, by `ai_aiAmmoIndex`.
fn pack_amounts(record: &Record) -> [u32; items::AMMO_INDICES] {
    let mut amounts = [0; items::AMMO_INDICES];
    // The entity's own copy, else the list of its property record.
    let list = [
        ("SAmmoPackItemEntity", "en_hcaiPackAmmo"),
        ("SAmmoPackItemProperties", "ep_hcaiPackAmmo"),
    ]
    .into_iter()
    .find_map(|(owner, name)| {
        record
            .find(&MemberKey::named(owner, name))
            .filter(|v| !matches!(v, RecordValue::Ref(_)))
    });
    if let Some(list) = list {
        let mut entries = Vec::new();
        chapter_start::ammo_entries(list, &mut entries);
        for (index, quantity) in entries {
            if let Some(slot) = amounts.get_mut(index) {
                *slot += quantity;
            }
        }
    }
    amounts
}

/// What a repair item's record says it mends (T09-321): the entity's own copy, else its property record's.
fn repair_amount(record: &Record) -> Option<f32> {
    [
        ("CRepairItemEntity", "en_slRepairAmount"),
        ("CRepairItemProperties", "ep_slRepairAmount"),
    ]
    .into_iter()
    .find_map(
        |(owner, name)| match record.find(&MemberKey::named(owner, name)) {
            Some(RecordValue::Int(amount)) => Some(*amount as f32),
            _ => None,
        },
    )
}

fn is_dormant_template(record: &Record, owner: &str) -> bool {
    let (link, multi) = if owner == "SPropEntity" {
        ("50", "52")
    } else {
        ("30", "40")
    };
    let linked = matches!(
        record.find(&MemberKey::named(owner, link)),
        Some(RecordValue::Ref(Some(_)))
    );
    let multi_template = matches!(
        record.find(&MemberKey::named(owner, multi)),
        Some(RecordValue::Int(v)) if *v != 0
    );
    linked || multi_template
}

/// The text of `SPuppetEntity.<name>` in a placed or template record (a file reference or an
/// identifier), `None` when it is absent, null or empty (T09-063).
fn record_flag(record: &Record, name: &str) -> bool {
    matches!(
        record.find(&MemberKey::named("SPuppetEntity", name)),
        Some(RecordValue::Int(v)) if *v != 0
    )
}

fn record_text(record: &Record, name: &str) -> Option<String> {
    match record.find(&MemberKey::named("SPuppetEntity", name)) {
        Some(RecordValue::Text(p) | RecordValue::File(p)) if !p.is_empty() => Some(p.clone()),
        _ => None,
    }
}

/// Whether a placed puppet's record says it has **no behaviour file** (`SPuppetProperties.
/// ep_pcbCharacterBehavior` stored as a null link): `docs/re/brain-assignment.md` section 4 gives
/// such a puppet a brain without a think loop. A record that does not carry the member at all (a
/// synthetic or hand-built one) keeps the shared AI.
fn has_no_behavior(record: &Record) -> bool {
    matches!(
        record.find(&MemberKey::named(
            "SPuppetProperties",
            "ep_pcbCharacterBehavior"
        )),
        Some(RecordValue::Ref(None))
    )
}

/// One spawned `CChapterInfoEntity` (module docs: "player start/respawn markers"): its own world
/// placement plus the start health/armour `docs/re/player-rules.md` says a chapter grants
/// (`en_slHealth`/`en_slArmor`), collected at spawn time (T09-006) so
/// [`crate::play::PlaySession::respawn`] can read them without reaching into the entity model
/// itself.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PlayerStartInfo {
    /// This chapter info's own world placement.
    pub position: Vec3,
    /// `en_slHealth`: the health a respawn at this point grants.
    pub start_health: f32,
    /// `en_slArmor`: the armour a respawn at this point grants.
    pub start_armor: f32,
    /// **T09-025b**: `en_strNextLevel` (`docs/re/mechanism-classes-world-info.md` section 2,
    /// `.4`): the next level's file path, e.g.
    /// `"Content/SeriousSam2/Levels/02_Magnor/2_4_Woodstock/2_4_Woodstock"`, when this chapter is
    /// the level's own "Next Level Link" (set in 41 of 307 chapter info entities of the retail
    /// install); `None` on every other chapter (the data's own empty case, 266 of 307).
    pub next_level: Option<String>,
}

/// **T09-025b**: `PlayerStartInfo::next_level`'s own path (checked against the real install:
/// `"Content/SeriousSam2/Levels/01_Mdigbo/1_2_ApproachingVillage/1_2_ApproachingVillage.wld"`,
/// the file itself, not the extension-less form `docs/re/mechanism-classes-world-info.md`
/// illustrates) to the level id `ss2_vfs::levels::discover_levels`/`ss2-app`'s `Levels` picker use
/// — the `.wld` file's own **parent folder** name, lower case, not the file's own stem: one real
/// level (`Content/.../01_Mdigbo/1_5_City_Suburbs/1_5_Mdigbo_CitySuburbs.wld`) has a `.wld` file
/// whose name does not match its folder (the exact quirk `discover_levels`' own doc comment
/// already names, "the world named like the folder wins, otherwise the first by name" — the id a
/// loader keys levels by is always the folder's, never the file's). `None` for an empty path (a
/// chapter with no next level) or a path with no folder segment to take (malformed data).
#[must_use]
pub fn level_id_from_next_level_path(path: &str) -> Option<String> {
    let mut segments = path.rsplit(['/', '\\']).filter(|s| !s.is_empty());
    segments.next()?; // the `.wld` file name itself, discarded.
    let folder = segments.next()?;
    Some(folder.to_ascii_lowercase())
}

/// One spawned item pickup (T09-016, `crate::items` module docs; model path T09-061): its own
/// placement, the effect its leaf class would grant, and the `.mdl` its own record names. Dropped
/// from [`GameplayWorld`]'s own item roster (and the entity model, deferred) the moment
/// [`GameplayWorld::collect_pickups`] actually grants it — there is no hidden/respawn state to
/// track beyond that in single player (`crate::items` module docs).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ItemRuntime {
    /// The spawned entity (T09-061: `ss2-app`'s own key into its per-item draw slot, the same
    /// role [`PuppetRuntime::entity`] plays for a puppet).
    pub entity: EntityId,
    /// Where the item is now: its placement, then wherever [`Self::body`] carried it
    /// ([`GameplayWorld::step_items`]).
    pub position: Vec3,
    /// The placement at [`Self::position`] as a model-to-world matrix (T09-061, same
    /// convention as [`PuppetRuntime::model_transform`]); the drawn model and the pickup hull.
    pub model_transform: Mat4,
    /// `SBaseItemEntity.en_strBodyPath` (T09-061, `docs/re/item-classes.md` section 3: "the model
    /// path... the class constructor sets a per-class path; the generic item takes it from its
    /// record"), read straight off the record — unlike a puppet's own `.ep`-indirected model, an
    /// item's model path is already a plain `.mdl` file reference on the item's own record, true
    /// for every recognised leaf (`item-classes.md`/`item-classes-vitals.md`/
    /// `item-classes-ammo-weapons.md`'s own per-class model tables; checked against 2,730 placed
    /// items, **high**), not only the generic story item. `None` when the record stores no path
    /// (not expected of the retail data) — resolving/loading/drawing it is `ss2-app`'s job (this
    /// crate has no VFS or GPU): [`crate::debug_viz::draw_items`] keeps the debug box for whatever
    /// that fails to resolve or load.
    pub model_path: Option<String>,
    /// `en_bNoGravity`: the item hangs where it is placed or made (unless thrown). Any other item
    /// falls to the floor ([`crate::free_body`]).
    pub no_gravity: bool,
    /// Its body: what it is doing and how fast it moves.
    pub body: crate::free_body::FreeBody,
    /// The pickup hull of the item's model ([`items::STANDARD_ITEM_HULL`] until
    /// [`GameplayWorld::resolve_item_hulls`] has read it).
    pub hull: Hull,
    effect: ItemEffect,
    /// The mover's part it rests on and where that part was when it was last put there (T07-061).
    riding: Option<Riding>,
    /// A character threw it ([`GameplayWorld::throw_item`]) and it has not come to rest yet: its
    /// body flies as [`items::THROWN_FLIGHT_RADIUS`]'s ball (`entities_items.rs`, T09-234).
    thrown: bool,
    /// The class and model a character's throw made it from ([`GameplayWorld::throw_item`]); a co-op replica has
    /// no spawner to copy such an item from, the snapshot says it this way instead (T08-054).
    #[serde(default)]
    pub(crate) made_as: Option<(String, Option<String>)>,
    /// T09-052: the seats that took this item and may not take it again (bit `n` for seat `n`,
    /// [`items::seat_bit`]); only a co-op pickup that stays for the others sets one, the original's
    /// `en_ulVisible` seen the other way round. The item is hidden for those seats.
    #[serde(default)]
    pub taken: u8,
    /// The spawner that made it, kept after a pick has let it go (`spawned_by` forgets the item then) (T08-116): a co-op
    /// pickup that stays for the others is still the spawner's copy to a player who joins later. Null for one the level
    /// placed.
    #[serde(default)]
    pub(crate) made_by: EntityId,
    /// On a co-op replica: where it is drawn, between two snapshots (T08-088); `None` where it is.
    #[serde(skip)]
    pub(crate) shown: Option<Mat4>,
    /// The size a thrown tool's item was made at (T09-818); 1 for any other. The model is drawn
    /// that big; the pickup hull keeps its size (**stand-in**).
    #[serde(default = "plain_stretch")]
    pub stretch: f32,
}

fn plain_stretch() -> f32 {
    1.0
}

impl ItemRuntime {
    /// What touching it gives the player.
    #[must_use]
    pub const fn effect(&self) -> items::ItemEffect {
        self.effect
    }

    /// Model-to-world to draw it with: [`Self::model_transform`], but on a co-op replica an item that falls or flies is
    /// drawn between two snapshots (T08-088). Its pickup hull stays at the newest.
    #[must_use]
    pub fn drawn_transform(&self) -> Mat4 {
        self.shown.unwrap_or(self.model_transform) * Mat4::from_scale(Vec3::splat(self.stretch))
    }
}

/// The classes this module registers, by family (`docs/re/wld-entities.md`'s own families).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct GameClasses {
    /// `CWorldInfoEntity`.
    pub world_info: ClassId,
    /// `CChapterInfoEntity`: the data's own respawn point (module docs).
    pub player_start: ClassId,
    /// `CStaticModelEntity`.
    pub static_model: ClassId,
    /// `SPuppetEntity`: every concrete character class (`SLeggedCharacterEntity`, …) extends
    /// this, so `registry.is_a(class, puppet)` recognises all of them.
    pub puppet: ClassId,
    /// `SBaseItemEntity`: every registered pickup extends this.
    pub item: ClassId,
    /// `CDetectorAreaEntity` (T09-021, `crate::triggers` module docs): the level's trigger areas.
    pub detector: ClassId,
    /// `SSpawnerEntity` (T09-018, `docs/re/mechanism-classes-spawners.md`): the level's spawners.
    pub spawner: ClassId,
    /// `SLocatorEntity` (T09-071, `docs/re/mechanism-classes-triggers.md`): the level's named
    /// volumes, `IsInside`'s own real target.
    pub locator: ClassId,
    /// `SDoorEntity` (T07-012, `crate::mechanisms` module docs).
    pub door: ClassId,
    /// `SAnimatedMoverEntity` (T07-012, `crate::mechanisms` module docs).
    pub mover: ClassId,
    /// `SPropEntity` (T09-084, `crate::props` module docs): the placed crates and barrels.
    pub prop: ClassId,
}

fn base_desc(name: &str) -> ClassDesc {
    ClassDesc::new(name)
        .property(PropertyDesc::new("name", PropertyType::Text))
        .property(PropertyDesc::new("serial", PropertyType::U32))
}

fn bind_common(spec: ClassSpec) -> ClassSpec {
    spec.bind("name", MemberKey::named("CEntityProperties", "4"))
        .bind("serial", MemberKey::named("CEntity", "1"))
}

fn leaf(classes: &mut Classes, name: &str, parent: ClassId) -> Result<ClassId, ClassError> {
    classes.register(ClassSpec::new(ClassDesc::new(name).extends(parent)))
}

/// `t` as a model-to-world matrix (T09-040): the same `(rotation, translation)` pair
/// [`PuppetRuntime::position`] already reads the translation from, kept separate because a model
/// draw needs the rotation too and every existing reader of `position` only wants the point.
fn transform_matrix(t: &Transform) -> Mat4 {
    let [x, y, z, w] = t.rotation;
    Mat4::from_rotation_translation(Quat::from_xyzw(x, y, z, w), Vec3::from_array(t.translation))
}

/// The class of the walkers (`PuppetRuntime::legged`).
const LEGGED_CLASS: &str = "SLeggedCharacterEntity";

/// The five concrete puppet movement classes placed in the retail data
/// (`docs/re/wld-entities.md`: "Characters (puppets)", 2,328 entities).
const PUPPET_LEAVES: &[&str] = &[
    "SLeggedCharacterEntity",
    "SAircraftCharacterEntity",
    "STurretCharacterEntity",
    "SRollingBallCharacterEntity",
    "SHovercraftCharacterEntity",
];

/// The retail item-pickup leaves (`docs/re/item-classes.md`,
/// `item-classes-vitals.md`, `item-classes-ammo-weapons.md`): health, armour (five sizes each
/// plus the `XXL` armour that keeps the exported `C` name), three treasure sizes, life, repair,
/// the generic story item, the seven power-ups (all under their exported `C` name, like armour
/// `XXL` — `item-classes.md`'s own "21 under the exported C name" list), and the ammunition and
/// weapon pickups. **Not exhaustive**: the obsolete and never-placed classes (blades, circular
/// saw, Colt/zap-gun/strength pickups) are left unregistered on purpose — they become
/// placeholders, counted in [`SpawnReport::unknown`], not an error. The flamer and napalm
/// pickups (T09-302) are no world's, but a character's tool makes them when it is thrown
/// ([`ThrownTool::Item`]), so they are registered under their exported `C` names.
const ITEM_LEAVES: &[&str] = &[
    "SHealthItemXSEntity",
    "SHealthItemSEntity",
    "SHealthItemMEntity",
    "SHealthItemLEntity",
    "SHealthItemXLEntity",
    "SArmorItemXSEntity",
    "SArmorItemSEntity",
    "SArmorItemMEntity",
    "SArmorItemLEntity",
    "SArmorItemXLEntity",
    "CArmorItemXXLEntity",
    "STreasureItemSEntity",
    "STreasureItemMEntity",
    "STreasureItemLEntity",
    "SLifeItemEntity",
    "CRepairItemEntity",
    "CGenericItemEntity",
    "CPowerUpItemEntity",
    "CInvisibilityPowerUpItemEntity",
    "CInvulnerabilityPowerUpItemEntity",
    "CSeriousDamageItemEntity",
    "CSeriousJumpItemEntity",
    "CSeriousScoreItemEntity",
    "CSpeedPowerUpItemEntity",
    "SAmmoPackItemEntity",
    "SShellsItemEntity",
    "SRocketsItemEntity",
    "SGrenadesItemEntity",
    "SHandGrenadesItemEntity",
    "SSniperBulletsItemEntity",
    "SPlasmaItemEntity",
    "SKlodovikItemEntity",
    "SBulletsItemEntity",
    "SCannonBallsItemEntity",
    "SCannonItemEntity",
    "SSeriousBombItemEntity",
    "SAutoShotgunItemEntity",
    "SBeamGunItemEntity",
    "SDoubleShotgunItemEntity",
    "SGrenadeLauncherItemEntity",
    "SKlodovikGunItemEntity",
    "SMiniGunItemEntity",
    "SPlasmaRifleItemEntity",
    "SRocketLauncherItemEntity",
    "SSniperItemEntity",
    "SUziItemEntity",
    "CFlamerItemEntity",
    "CNapalmItemEntity",
    // Not `CComboWeaponsItemEntity`: no world places it, and a new class would change the class
    // hash, which refuses every game saved before (T09-217).
];

/// Register every class this module knows (module docs' own scope) on a fresh [`Classes`]
/// registry.
///
/// # Errors
/// Only if a class description above is itself invalid (a bug here, not a data problem — the
/// bindings are checked against hand-written schemas, not the data).
pub fn register(classes: &mut Classes) -> Result<GameClasses, ClassError> {
    let world_info =
        classes.register(bind_common(ClassSpec::new(base_desc("CWorldInfoEntity"))))?;

    let player_start = {
        let desc = base_desc("CChapterInfoEntity")
            .property(PropertyDesc::new("start_health", PropertyType::F32))
            .property(PropertyDesc::new("start_armor", PropertyType::F32))
            // T09-025b: the next-level path (module docs on `PlayerStartInfo::next_level`), the
            // level-change link `CChapterInfoEntity::OnTrigger` reads.
            .property(PropertyDesc::new("next_level", PropertyType::Text));
        let spec = bind_common(ClassSpec::new(desc))
            .bind(
                "start_health",
                MemberKey::named("CChapterInfoEntity", "en_slHealth"),
            )
            .bind(
                "start_armor",
                MemberKey::named("CChapterInfoEntity", "en_slArmor"),
            )
            .bind(
                "next_level",
                // T09-025b: the data's own naming pass never resolved this member to
                // `en_strNextLevel` (`docs/re/mechanism-classes-world-info.md` section 2 marks it
                // "name not recovered"): the record itself carries it only under its plain
                // position, `"4"` (checked directly against `1_1_jungle`'s real `.wld`: every
                // chapter but its own "NextLevelLink" reads `Text("")` there, which is exactly
                // the "empty in 266" the spec counts).
                MemberKey::named("CChapterInfoEntity", "4"),
            );
        classes.register(spec)?
    };

    let static_model =
        classes.register(bind_common(ClassSpec::new(base_desc("CStaticModelEntity"))))?;

    let puppet = {
        let desc = base_desc("SPuppetEntity")
            .property(PropertyDesc::new("health", PropertyType::F32))
            .property(PropertyDesc::new("health_max", PropertyType::F32))
            .property(PropertyDesc::new("armor", PropertyType::F32))
            .property(PropertyDesc::new("armor_max", PropertyType::F32))
            .property(PropertyDesc::new("alignment", PropertyType::I32))
            // T09-040: the puppet's own `.ep` parameters file, an external reference
            // (`docs/re/ep.md`, `docs/re/wld-entities.md`) that `ss2_sim::record::to_property`
            // already converts to plain text for a `Text` property, the same way a `Text`
            // property reads any other file reference.
            .property(PropertyDesc::new("params_path", PropertyType::Text));
        let spec = bind_common(ClassSpec::new(desc))
            .bind("health", MemberKey::named("SPuppetEntity", "en_slHealth"))
            .bind(
                "health_max",
                MemberKey::named("SPuppetEntity", "en_slHealthMax"),
            )
            .bind("armor", MemberKey::named("SPuppetEntity", "en_slArmor"))
            .bind(
                "armor_max",
                MemberKey::named("SPuppetEntity", "en_slArmorMax"),
            )
            .bind(
                "alignment",
                MemberKey::named("SPuppetEntity", "en_baAlignment"),
            )
            .bind(
                "params_path",
                MemberKey::named("SPuppetEntity", "en_pppPuppetParams"),
            );
        classes.register(spec)?
    };
    for name in PUPPET_LEAVES {
        leaf(classes, name, puppet)?;
    }

    let item = {
        // T09-061: `en_strBodyPath` (`docs/re/wld-entity-schema.md`'s `SBaseItemEntity.
        // en_strBodyPath`, a `CString` set in all 2,730 placed items of both schema variants) —
        // the item's own model path, already resolved to a plain file reference by
        // `ss2_sim::record::to_property` the same way `params_path` reads a puppet's `.ep` link.
        let desc = base_desc("SBaseItemEntity")
            .property(PropertyDesc::new("model_path", PropertyType::Text))
            .property(PropertyDesc::new("no_gravity", PropertyType::Bool));
        // `.202` is `en_bNoGravity` (`docs/re/item-classes.md` section 3).
        let spec = bind_common(ClassSpec::new(desc))
            .bind(
                "model_path",
                MemberKey::named("SBaseItemEntity", "en_strBodyPath"),
            )
            .bind("no_gravity", MemberKey::named("SBaseItemEntity", "202"));
        classes.register(spec)?
    };
    for name in ITEM_LEAVES {
        leaf(classes, name, item)?;
    }

    // T09-021 (`crate::triggers` module docs): `ep_hepTarget`/`ep_bPlayersOnly`/
    // `ep_bCustomEventDetectorArea` are plain scalar members the generic binding machinery reads
    // straight off the record; the primitive's own shape/size (`CDetectorAreaEntity.9`, a
    // `CPrimitiveDesc`) is read directly from the raw record in `spawn_records` below instead
    // (it is a nested structure the property system has no `Vec3`-of-4 shape for).
    let detector = {
        let desc = base_desc("CDetectorAreaEntity")
            .property(PropertyDesc::new("target", PropertyType::Entity))
            .property(PropertyDesc::new("players_only", PropertyType::Bool))
            .property(PropertyDesc::new("custom", PropertyType::Bool));
        let spec = bind_common(ClassSpec::new(desc))
            .bind("target", MemberKey::named("CDetectorAreaProperties", "2"))
            .bind(
                "players_only",
                MemberKey::named("CDetectorAreaProperties", "3"),
            )
            .bind(
                "custom",
                MemberKey::named("CDetectorAreaProperties", "ep_bCustomEventDetectorArea"),
            );
        classes.register(spec)?
    };

    // T09-071 (`docs/re/mechanism-classes-triggers.md`: "a named volume (box or sphere) that
    // scripts query: `IsInside`"): `ep_bSphere` is a plain scalar the generic binding machinery
    // reads straight off the record; `ep_vStretch` (a `Vector3f`, module docs on
    // `locator_stretch_from_record`) is read directly from the raw record in `spawn_records`
    // below, same reason as the detector's own primitive shape just above. Every one of the
    // retail data's 17 placements has a null `en_penParent`
    // (`docs/re/wld-entity-schema.md`'s `SLocatorEntity.en_penParent`: "null x17"), so this slice
    // never has to follow a parent's own placement (`CLocatorEntity::OnUpdate`, not modelled).
    let locator = {
        let desc =
            base_desc("SLocatorEntity").property(PropertyDesc::new("sphere", PropertyType::Bool));
        let spec = bind_common(ClassSpec::new(desc)).bind(
            "sphere",
            MemberKey::named("CLocatorProperties", "ep_bSphere"),
        );
        classes.register(spec)?
    };

    // T07-012 (`crate::mechanisms` module docs; `docs/re/mechanism-classes-movers.md` section 2,
    // `docs/re/door-mover-rules.md` sections 2/4): `ep_fClosingDelayTime`/`ep_bLocked`/
    // `ep_bPlayersOnly`/`ep_idOpenAnim` are plain scalars the generic binding machinery reads
    // straight off `CDoorProperties`; the detection hull's own shape (`en_phuDetectionArea`) is
    // not a scalar this system has a shape for (same reason as the detector's own primitive,
    // `detector_shape_from_record` above) — `spawn_records` below gives every door that has a
    // detection hull a plain sphere instead, like [`crate::triggers::DEFAULT_TRIGGER_RADIUS`].
    let door = {
        // T07-055 (`docs/re/mechanism-classes-movers.md` section 2's own member table): `.1` is
        // `ep_pmcModel`, a `Ptr<CModelConfiguration>` — the same shape `ss2_sim::record::
        // to_property` already turns into plain `Text` for any other file-backed reference
        // (`register`'s own `item`/`puppet` bindings just above), so no special-cased reader is
        // needed here.
        let desc = base_desc("SDoorEntity")
            .property(PropertyDesc::new("closing_delay", PropertyType::F32))
            .property(PropertyDesc::new("locked", PropertyType::Bool))
            .property(PropertyDesc::new("players_only", PropertyType::Bool))
            .property(PropertyDesc::new("open_anim", PropertyType::Text))
            .property(PropertyDesc::new("model_path", PropertyType::Text))
            .property(PropertyDesc::new("mechanism", PropertyType::Text));
        let spec = bind_common(ClassSpec::new(desc))
            .bind("closing_delay", MemberKey::named("SDoorProperties", "8"))
            .bind("locked", MemberKey::named("SDoorProperties", "13"))
            .bind("players_only", MemberKey::named("SDoorProperties", "17"))
            .bind("open_anim", MemberKey::named("SDoorProperties", "9"))
            .bind("model_path", MemberKey::named("SDoorProperties", "1"))
            .bind("mechanism", MemberKey::named("SDoorProperties", "12"));
        classes.register(spec)?
    };

    // T07-012 (`crate::mechanisms` module docs; `docs/re/mechanism-classes-movers.md` section 3):
    // `SAnimatedMoverProperties` has only 3 members; `ep_idAnimation` (the default animation's own
    // identifier, resolved to text the same way a door's `ep_idOpenAnim` is) is the one this
    // module reads, for the data-gated "how many resolve an animation" count — the mover is
    // model-less (module docs), so nothing else here needs a model-shaped property.
    let mover = {
        let desc = base_desc("SAnimatedMoverEntity")
            .property(PropertyDesc::new("animation", PropertyType::Text));
        let spec = bind_common(ClassSpec::new(desc)).bind(
            "animation",
            MemberKey::named("SAnimatedMoverProperties", "1"),
        );
        classes.register(spec)?
    };

    // T09-018 (`docs/re/mechanism-classes-spawners.md` section 2): `SSpawnerEntity` has no
    // editor property record of its own (`wld_records` module docs: "spawners ... have only
    // [the entity object's members]") — the design numbers below are the entity's own runtime
    // copies, read directly off the `en_` members (checked against a real spawner record,
    // `2_3_Branchester`: `en_ctGroup`/`en_ctTotal`/`en_fDelayInitial`/`en_fDelaySingle`/
    // `en_fDelayGroup` at positions "1".."5", `en_scltSpawneeCountLimitType` at "200"). The
    // spawnee template itself (`en_henOwner`, "120") is read straight off the raw record in
    // `spawn_records` below, like [`detector_shape_from_record`], because it is a full copy of
    // another entity's record, not a scalar the generic property machinery has a shape for.
    let spawner = {
        let desc = base_desc("SSpawnerEntity")
            .property(PropertyDesc::new("ct_group", PropertyType::I32))
            .property(PropertyDesc::new("ct_total", PropertyType::I32))
            .property(PropertyDesc::new("delay_initial", PropertyType::F32))
            .property(PropertyDesc::new("delay_single", PropertyType::F32))
            .property(PropertyDesc::new("delay_group", PropertyType::F32))
            // T09-074 (`spawner-state-machine.md` section 7): `en_fSpawneeDeathDelay` (`.23`) —
            // the maintain-group/respawn-by-group procedures' own "wait after a death" delay.
            .property(PropertyDesc::new("delay_death", PropertyType::F32))
            .property(PropertyDesc::new("limit_type", PropertyType::I32));
        let spec = bind_common(ClassSpec::new(desc))
            .bind("ct_group", MemberKey::named("SSpawnerEntity", "1"))
            .bind("ct_total", MemberKey::named("SSpawnerEntity", "2"))
            .bind("delay_initial", MemberKey::named("SSpawnerEntity", "3"))
            .bind("delay_single", MemberKey::named("SSpawnerEntity", "4"))
            .bind("delay_group", MemberKey::named("SSpawnerEntity", "5"))
            .bind("delay_death", MemberKey::named("SSpawnerEntity", "23"))
            .bind("limit_type", MemberKey::named("SSpawnerEntity", "200"));
        classes.register(spec)?
    };

    let prop = classes.register(bind_common(ClassSpec::new(base_desc("SPropEntity"))))?;

    Ok(GameClasses {
        world_info,
        player_start,
        static_model,
        puppet,
        item,
        detector,
        spawner,
        locator,
        door,
        mover,
        prop,
    })
}

/// `CDetectorAreaEntity.9`/`CDetectorAreaProperties.1` (`CPrimitiveDesc`, `docs/re/misc-schema.md`):
/// the kind (`.1`) and three sizes (`.2` to `.4`) as a [`crate::triggers::AreaShape`] at
/// `rotation`, with its bounding radius — `None` when the record has no primitive or it does not
/// parse as expected, so the caller falls back to [`crate::triggers::DEFAULT_TRIGGER_RADIUS`].
fn detector_shape_from_record(
    record: &Record,
    rotation: Quat,
) -> Option<(crate::triggers::AreaShape, f32)> {
    let value = record
        .find(&MemberKey::named("CDetectorAreaEntity", "9"))
        .or_else(|| record.find(&MemberKey::named("CDetectorAreaProperties", "1")))?;
    let RecordValue::Struct(members) = value else {
        return None;
    };
    let number = |name: &str| {
        members
            .iter()
            .find(|m| m.name == name)
            .and_then(|m| match &m.value {
                RecordValue::Float(f) => Some(*f as f32),
                RecordValue::Int(i) => Some(*i as f32),
                _ => None,
            })
    };
    let kind = members
        .iter()
        .find(|m| m.name == "1")
        .and_then(|m| match &m.value {
            RecordValue::Int(i) => Some(*i),
            _ => None,
        })?;
    let sizes = [
        number("2")?,
        number("3").unwrap_or(0.0),
        number("4").unwrap_or(0.0),
    ];
    crate::triggers::AreaShape::from_primitive(kind, sizes, rotation)
}

/// `CLocatorProperties.ep_vStretch` (T09-071, `docs/re/wld-entity-schema.md`: a `Vector3f`, whose
/// own sub-members are named `"1"`/`"2"`/`"3"` for x/y/z, `ss2_format_wld`'s own `Vector3f`
/// layout) — the half-extents of the locator's own box (or, for a sphere locator, read as a
/// single radius, module docs on [`LocatorVolume::contains`]). `None` when the record has no such
/// member or it does not parse as a `Vector3f`, so the caller falls back to
/// [`DEFAULT_LOCATOR_STRETCH`].
fn locator_stretch_from_record(record: &Record) -> Option<Vec3> {
    vec3_member(record, "CLocatorProperties", "ep_vStretch")
}

/// A `Vector3f` member of a record.
fn vec3_member(record: &Record, owner: &str, name: &str) -> Option<Vec3> {
    let RecordValue::Struct(members) = record.find(&MemberKey::named(owner, name))? else {
        return None;
    };
    let axis = |name: &str| {
        members
            .iter()
            .find(|m| m.name == name)
            .and_then(|m| match &m.value {
                RecordValue::Float(f) => Some(*f as f32),
                RecordValue::Int(i) => Some(*i as f32),
                _ => None,
            })
    };
    Some(Vec3::new(axis("1")?, axis("2")?, axis("3")?))
}

/// **Chosen** (like [`crate::triggers::DEFAULT_TRIGGER_RADIUS`]): a locator record with no usable
/// `ep_vStretch` gets a small box rather than a zero-size point nothing could ever be "inside".
const DEFAULT_LOCATOR_STRETCH: Vec3 = Vec3::new(1.5, 1.5, 1.5);

/// **Chosen** (T07-012): the detection hull of a door whose model is not known, a ball round its
/// placement. Big enough to reach a player walking up to an average doorway before they touch its
/// (also simplified) box collider. A door with a model gets the original's box
/// ([`GameplayWorld::set_door_model_bounds`], T09-806).
const DOOR_DETECTION_RADIUS: f32 = 1.6;

/// **Chosen** (T07-012): half-extents of a door's own labelled-simplified box collider (module
/// docs on [`crate::mechanisms::DoorRuntime::blocking`]) — a generic doorway-sized slab, used
/// until [`GameplayWorld::set_door_collider_half_extents`] (T07-055) overwrites it from the real
/// model's own bind-pose bounds. Both are only for a door whose model gives no hull
/// ([`doors_glue`], T09-178).
const DOOR_COLLIDER_HALF_EXTENTS: Vec3 = Vec3::new(1.0, 1.1, 0.15);

/// One spawned door's own world placement (T07-055): position (the proximity test's own sphere
/// centre), the full model-to-world matrix `ss2-app` draws its real model at (with the record's
/// stretch), and the model/open-animation the record itself names — `ep_pmcModel` (`.1`) and
/// `ep_idOpenAnim` (`.9`), both already resolved to plain text by the generic record-to-property
/// machinery (`register`'s own door binding, same conversion a puppet's `.ep` path or an item's
/// `en_strBodyPath` gets). `None` for either when the record has no usable reference — a door
/// `ss2-app` cannot draw, but still simulated (module docs on [`DoorRuntime`]).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct DoorPlacement {
    /// The door's own world position.
    pub position: Vec3,
    /// The door's own model-to-world matrix (T09-040's own convention, [`PuppetRuntime::
    /// model_transform`]).
    pub model_transform: Mat4,
    /// `ep_pmcModel`, resolved to a plain file path.
    pub model_path: Option<String>,
    /// `ep_idOpenAnim`: the name of the model's own open animation, for a caller that loaded the
    /// model to pick the right clip among several (`docs/re/door-mover-rules.md` section 3's own
    /// "by the model's `Open` animation, else its first").
    pub open_anim: Option<String>,
}

/// One spawned mover's own envelope (T07-057, `crate::mechanisms` module docs): the local
/// placement it is spawned with (`en_qvDefault`, captured once, before [`GameplayWorld::
/// think_mechanisms`] ever overwrites it) and, once resolved, every clip of its own animation set
/// (T07-060: a script's `PlayAnim(id)` picks one by name, [`crate::mechanisms::MoverRuntime::
/// clip`]). `clips` is empty for a mover [`GameplayWorld::spawn_level`] could not resolve a set
/// for (`ep_peacAnimConfig` null, an unexpected link, or no `spawn_level`/[`GameplayWorld::
/// set_mover_envelope`] call at all) — such a mover still gets `default_local` re-applied every
/// tick (a no-op), never left blank. `default_clip` is what an id-less [`GameplayWorld::
/// mover_play`] (a diagnostic or a test, never a script) plays: the clip `ep_idAnimation` names,
/// else the set's first (`AnimatedMover`, the retail `ep_idAnimation`, names no clip).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct MoverEnvelope {
    default_local: Transform,
    clips: Vec<ss2_format_ans::Animation>,
    default_clip: Option<usize>,
}

/// `SLocatorEntity` (T09-071, `docs/re/mechanism-classes-triggers.md`): a named volume `IsInside`
/// tests a point against. `ep_vStretch` is the volume's **full size** (T09-076, read from the
/// original's own `OnCreate`/`IsInside`: the box is drawn at that size and a sphere's radius is
/// half of its x component), and the box follows the locator's rotation. The real test is between
/// the probed entity's own *bounding box* and the volume: a player and a puppet are tested that
/// way ([`LocatorVolume::touches_box`] with the box of its hull; the original's puppet box is its
/// model's); **not modelled**: any other entity's box (it is tested as its single placement
/// point, [`LocatorVolume::contains`]) and a locator's child locators (no retail locator has a
/// child: every placement's parent is null).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct LocatorVolume {
    /// The volume's own placement (this entity's world position; `en_penParent` is null in every
    /// retail placement, module docs on [`register`]'s own locator section, so this is never
    /// stale).
    pub position: Vec3,
    /// The placement's rotation (the box's orientation; a sphere ignores it).
    pub rotation: Quat,
    /// The full size of the box (`ep_vStretch`); for a sphere only `x` is read, as its diameter.
    pub stretch: Vec3,
    /// `ep_bSphere`.
    pub sphere: bool,
}

impl LocatorVolume {
    /// `IsInside`: whether `point` is inside this volume - within half of [`Self::stretch`] on
    /// each axis of the rotated box, or closer than half of `stretch.x` to the centre for a
    /// sphere (type docs on what is simplified).
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        let d = point - self.position;
        if self.sphere {
            d.length() < self.stretch.x * 0.5
        } else {
            let local = self.rotation.inverse() * d;
            let half = self.stretch * 0.5;
            local.x.abs() <= half.x && local.y.abs() <= half.y && local.z.abs() <= half.z
        }
    }

    /// `IsInside` of an entity whose axis-aligned bounding box runs from `low` to `high`: whether
    /// the box overlaps the rotated box, or comes closer than half of `stretch.x` to the centre
    /// of a sphere.
    #[must_use]
    pub fn touches_box(&self, low: Vec3, high: Vec3) -> bool {
        if self.sphere {
            let nearest = self.position.clamp(low, high);
            return (nearest - self.position).length() < self.stretch.x * 0.5;
        }
        // Two boxes are apart exactly when one of the 15 separating axes keeps them apart.
        let own = [
            self.rotation * Vec3::X,
            self.rotation * Vec3::Y,
            self.rotation * Vec3::Z,
        ];
        let half = self.stretch * 0.5;
        let other_half = (high - low) * 0.5;
        let between = (low + high) * 0.5 - self.position;
        let world = [Vec3::X, Vec3::Y, Vec3::Z];
        let crossed = own
            .iter()
            .flat_map(|a| world.iter().map(move |b| a.cross(*b)));
        own.iter()
            .copied()
            .chain(world)
            .chain(crossed)
            .filter(|axis| axis.length_squared() > 1e-8)
            .all(|axis| {
                let reach = half.x * own[0].dot(axis).abs()
                    + half.y * own[1].dot(axis).abs()
                    + half.z * own[2].dot(axis).abs()
                    + other_half.dot(axis.abs());
                between.dot(axis).abs() <= reach
            })
    }
}

/// Why a level's gameplay entities could not be spawned.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GameplayError {
    /// The `.wld` bytes could not be read into records.
    Record(WldRecordError),
}

impl std::fmt::Display for GameplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Record(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for GameplayError {}

/// The entity model, with a `Clone` of its own for the checkpoint a death goes back to (T09-209).
#[derive(serde::Serialize, serde::Deserialize)]
struct Model(EntityModel<SimpleWorld>);

impl Clone for Model {
    fn clone(&self) -> Self {
        // No gameplay class registers a behaviour (`register`), which is what cannot be copied.
        Self(
            self.0
                .copy_without_behaviors()
                .expect("no gameplay class has a behaviour"),
        )
    }
}

impl std::ops::Deref for Model {
    type Target = EntityModel<SimpleWorld>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl std::ops::DerefMut for Model {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl GameplayWorld {
    /// Take from a freshly loaded copy of the level what a save does not hold.
    pub(crate) fn adopt_level_data(&mut self, fresh: &GameplayWorld) {
        self.model.0.adopt_classes(&fresh.model.0);
        self.classes = fresh.classes;
        self.anims.adopt_clips(&fresh.anims);
        self.music.air_control = fresh.music.air_control;
        self.enemy_heights = fresh.enemy_heights;
        self.level_mark = fresh.level_mark;
        self.surfaces.adopt_colliders(&fresh.surfaces);
        // T09-915: a save made before the swing of `1_6_inside_temple` swung has it as a weight at rest.
        self.adopt_hung_swings(fresh);
        // A copy of the router subscribes its own handler again; a read one has none.
        self.triggers = self.triggers.clone();
    }

    /// What the level's file holds, in one number: the kinds of its entities in the order of the file. Co-op names the things
    /// of a level by their number, so a host and a guest whose marks differ mean different things by the same one
    /// (T08-191). 0 for a level that came from no file.
    #[must_use]
    pub fn level_mark(&self) -> u64 {
        self.level_mark
    }

    /// The hash of the entity classes: a state saved with other classes is refused.
    pub(crate) fn class_schema_hash(&self) -> u64 {
        self.model().world().registry().schema_hash()
    }
}

/// [`GameplayWorld::level_mark`] of a file with these records: FNV-1a over their class names, never 0.
fn mark_of(records: &[Record]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for record in records {
        for byte in record.class.bytes().chain(*b"\n") {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash.max(1)
}

/// The game's own class registry plus the spawned entities of one level: the class registration
/// (module docs' scope), the puppet damage roster ([`PuppetRuntime`]) and the physics colliders
/// that stand in for them.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct GameplayWorld {
    model: Model,
    /// The ids of the classes: the level's own, taken again by [`Self::adopt_level_data`] (a state
    /// is only taken with classes of its own hash), so that a state lacking one need not know them.
    #[serde(skip_deserializing)]
    classes: GameClasses,
    puppets: BTreeMap<EntityId, PuppetRuntime>,
    /// The damage targets of the puppets that are not evil ([`PuppetRuntime::friends`]).
    friends: Arc<BTreeSet<TargetId>>,
    /// Every `CChapterInfoEntity` spawned so far (T09-006), in spawn order.
    player_starts: Vec<PlayerStartInfo>,
    /// Every spawned item pickup not yet taken (T09-016, `crate::items` module docs); a class
    /// [`items::effect_for_class`] does not recognise is never inserted here, so it stays exactly
    /// as inert as it was before this task.
    items: BTreeMap<EntityId, ItemRuntime>,
    /// This world's own AI clock (T09-042, `crate::ai::Blackboard` module docs: "every time field
    /// is the caller's own running AI clock"): accumulated `dt` across every
    /// [`Self::think_ai`] call, never wall-clock time, so [`Blackboard::mover_started`]/
    /// [`Blackboard::should_forget`] stay deterministic and replay-stable.
    ai_time: f32,
    /// What [`Self::ai_time`] is rounded from (T03-108): the same clock summed in `f64`. An `f32` sum of steps of a sixtieth of a
    /// second stops being right after hours (above 16 384 s it adds 0.0176 or 0.0156 for 0.0167, and the clock of a level left
    /// running for a night is minutes off). Not saved: a clock that was loaded or moved by hand starts it over
    /// ([`Self::advance_ai_clock`]).
    #[serde(skip)]
    ai_clock: f64,
    /// The world-info entity's war-measure history (T09-079): how many puppets had a foe, once per
    /// second of the AI clock.
    war: WarRing,
    /// The AI-clock time of the next war-measure sample.
    war_sample_at: f32,
    /// The shots fired since the puppets last listened (T09-118, [`Self::emit_shot`]).
    #[serde(skip)]
    threat_sounds: Vec<senses_glue::ThreatSound>,
    /// The world's dynamic music (T06-005, `crate::music`).
    music: music_glue::MusicState,
    /// The level's own authored navigation mesh (T07-051, [`Self::set_nav_graph`]), `None`
    /// without one (no reader has filled it yet, or the level has none, T07-050's own "at least
    /// one node" rule). [`Self::think_ai`] falls back to the straight line every mover walks when
    /// this is `None` (`crate::navigation`).
    nav: Option<ss2_world::nav::NavGraph>,
    /// The requests for a path the navigation movers filed and the path-finding allowance per
    /// tick (T09-045, `crate::ai_budget::PathBudget`): a horde does not search all in one tick.
    path_budget: crate::ai_budget::PathBudget,
    /// The tick counter the path budget ages its requests by: one per [`Self::think_ai`].
    path_tick: u64,
    /// Which quiet puppets are stepped this tick and which coast (T09-017b, [`crate::think_rate`]); saved
    /// (T09-574), as the foe manager's next look of a puppet that coasts depends on it.
    think_gate: crate::think_rate::ThinkGate,
    /// The magnitude of the level's gravity, metres per second squared: what pulls a puppet that
    /// has no floor under it down (T09-125, [`crate::ground`]).
    gravity: f32,
    /// The level's path markers (T09-046, `crate::markers`).
    markers: crate::markers::Markers,
    /// The level's tactics (T09-046, `crate::tactics`).
    tactics: BTreeMap<EntityId, crate::tactics::TacticDef>,
    /// The entity each spawned record became, by record id: what a record's references (a puppet's
    /// default tactic) resolve through.
    record_entities: BTreeMap<u32, EntityId>,
    /// How often each tactic or patrol script command ran (T09-046, `patrol_command_counts`).
    #[serde(skip)]
    patrol_commands: BTreeMap<&'static str, usize>,
    /// Every dead puppet still drawn, counting down its own [`CORPSE_CLEANUP_SECONDS`] budget
    /// (roadmap T09-004, module docs on [`Corpse`]); [`Self::sync_deaths`] appends to this the
    /// instant a puppet dies, [`Self::tick_corpses`] counts it down and drops it once spent.
    corpses: Vec<Corpse>,
    /// What is waiting to be heard (T06-030, `crate::world_sounds`).
    sounds: crate::world_sounds::WorldSounds,
    /// The hard touches of props waiting to be shown (T09-299).
    #[serde(skip)]
    prop_landings: Vec<crate::combat_fx::PropLanding>,
    /// The level's own trigger areas and the event bus they (and any future sender) use
    /// (T09-021, `crate::triggers` module docs).
    triggers: TriggerRouter,
    /// A [`GameEvent::Trigger`]'s target entity, counted by its own class name — `"recognised,
    /// not yet wired"`, module docs on `crate::triggers`: no class in this engine reacts to one
    /// yet (`Self::think_triggers`).
    trigger_unsupported_targets: BTreeMap<String, usize>,
    /// A [`GameEvent::Named`] event, counted by its own name (`"Activated"`, `"CustomDetection"`,
    /// …): a diagnostic/test count; the events themselves go on to the macro scripts.
    named_event_counts: BTreeMap<String, usize>,
    /// What [`Self::resolve_enemy_attacks`] resolved per parameter file and behaviour file, kept
    /// so a puppet created later (a spawner's copy, T09-018) gets the same attacks and `.cb`
    /// brain as its template instead of silently keeping the shared stand-in (T09-063).
    resolved_cache: BTreeMap<(String, Option<String>), ResolvedPuppet>,
    /// The parameter files whose puppets the player's auto-aim leaves alone (T09-191).
    no_auto_aim: std::collections::BTreeSet<String>,
    /// The patrol calls of puppets that left the roster dead, not yet woken (T09-855).
    dead_patrol_ends: Vec<EntityId>,
    /// Death explosions noticed and not yet applied ([`Self::take_death_explosions`]).
    pending_explosions: Vec<PuppetExplosion>,
    /// The exploding deaths not yet taken by the presentation ([`Self::take_death_bursts`]).
    death_bursts: Vec<crate::combat_fx::DeathBurst>,
    /// How fast each puppet that exploded was moving, oldest first ([`Self::death_velocity`]).
    death_velocities: std::collections::VecDeque<(EntityId, Vec3)>,
    /// The sinking corpses not yet taken by the presentation ([`Self::take_corpse_sinks`]).
    corpse_sinks: Vec<crate::combat_fx::CorpseSink>,
    /// Bubbles and `Drown` effects not yet taken ([`Self::take_water_fx`]).
    #[serde(skip)]
    water_fx: Vec<crate::combat_fx::PuppetWater>,
    /// The models broken and not yet taken by the presentation ([`Self::take_model_breaks`]).
    model_breaks: Vec<crate::debris::ModelBreak>,
    /// The level's macro interpreter (T09-070, `crate::macros` module docs).
    macros: MacroRuntime,
    /// The events raised while the scripts run; `None` when they are not running.
    held_script_events: Option<std::collections::VecDeque<(String, Option<EntityId>)>>,
    /// Macro entities read at spawn, waiting for the chapter boot (`macro_glue`).
    macro_pending: Vec<macro_glue::PendingMacro>,
    /// What loading the macro entities found.
    macro_load: MacroLoadReport,
    /// Every spawner recognised at spawn time (T09-018), keyed by its own entity id, idle until
    /// [`Self::trigger_spawner_simple`] (T09-072's own entry point for the script command
    /// `SpawnSimple`) starts it.
    spawner_setups: BTreeMap<EntityId, SpawnerSetup>,
    /// Every spawner currently running one of the four procedures (module docs on
    /// [`SpawnerRuntime`]), advanced by [`Self::think_spawners`].
    spawners: Vec<SpawnerRuntime>,
    /// The simulation seconds [`Self::think_spawners`] has run (T09-083): the clock the spawners'
    /// pending thinks are due on.
    spawner_clock: f64,
    /// The formations, launchers and multi-spawner template lists of the level, by object id
    /// ([`Self::set_spawner_objects`], T09-075).
    spawner_objects: BTreeMap<u32, Record>,
    /// The boss scripts' state (T09-020a).
    boss: boss::BossWorld,
    /// The character tools' side of the world (T09-215).
    tools: tools_glue::ToolsWorld,
    /// The spawn placement random table and its "fresh random" stream (`spawn_shapes` module
    /// docs): a stream of their own, so the level places its spawnees the same way every run.
    spawn_table: crate::spawn_shapes::SpawnTable,
    spawn_fresh: crate::spawn_shapes::SpawnRng,
    /// The level scripts' own random numbers (`macRnd`).
    script_rng: crate::spawn_shapes::SpawnRng,
    /// The world's gravity for a markers launcher's throw (the level's own is `(0, -30, 0)`).
    spawn_gravity: f32,
    /// The level's killers (module `hazard_glue`).
    killers: BTreeMap<EntityId, crate::hazards::Killer>,
    /// The level's freezing and healing boxes.
    zones: Vec<crate::hazards::Zone>,
    /// The level's water (T07-018, module `hazard_glue`).
    fluids: BTreeMap<EntityId, crate::fluids::Fluid>,
    /// The simulation seconds the killers have run.
    hazard_clock: f64,
    /// The simulation seconds the touch damage of materials has run, and when each entity last
    /// took it (`en_tmLastDamageAppliedByMaterial`; module `material_glue`).
    material_clock: f64,
    material_last: BTreeMap<EntityId, f64>,
    /// The speed factor of the floor under each puppet that has one other than 1, noted each step.
    #[serde(skip)]
    material_slow: BTreeMap<EntityId, f32>,
    /// The level's bouncers (module `bounce_glue`).
    bouncers: BTreeMap<EntityId, crate::bouncers::Bouncer>,
    /// The simulation seconds the bouncers have run.
    bounce_clock: f64,
    /// T09-020d: the diamond hands (module `diamonds_glue`).
    diamonds: diamonds_glue::DiamondWorld,
    /// The level's camera shakers (module `shaker_glue`).
    shakers: BTreeMap<EntityId, crate::shaker::Shaker>,
    /// The simulation seconds the shakers' clock has run (it moves with every trigger think).
    shake_clock: f64,
    /// The shakes that breaking models started (T09-201): where, and the shaker. Not saved: a shake lasts seconds.
    burst_shakes: Vec<(Vec3, crate::shaker::Shaker)>,
    /// T09-052: the co-op rules for pickups (`None` with one seat: a taken item is removed).
    #[serde(skip)]
    pickup_rules: Option<crate::coop_rules::CoopRules>,
    /// When each item a player touches without needing it last said so (module `item_hulls`).
    refused_items: BTreeMap<EntityId, f64>,
    /// The puppets in the air on their launch (module `flight`).
    flights: BTreeMap<EntityId, flight::Flight>,
    /// The velocity each puppet in flight asked its legs for this tick (T09-253, not saved).
    #[serde(skip)]
    air_wishes: BTreeMap<EntityId, Vec3>,
    /// What each launched spawnee left its spawner with ([`Self::launch_velocity`]).
    launch_velocities: BTreeMap<EntityId, Vec3>,
    /// T09-159: the puppet each spawner's spawnees come out of (`SetSpawnSource`).
    spawn_sources: BTreeMap<EntityId, EntityId>,
    /// T09-114: the spawners each spawn source has still to serve with its own animation.
    spawn_source_runs: BTreeMap<EntityId, spawners::SourceRun>,
    /// The items a player has taken, for a script's `GetPicker`.
    picked_items: BTreeSet<EntityId>,
    /// T08-055: which seat took each of them (`GetPicker`); an item missing here was taken by slot 0.
    picked_by: BTreeMap<EntityId, u32>,
    /// T08-055: the seat whose turn it is (a session sets it as it steps one), for the script
    /// queries that name "the player that did it" (`GetPicker`, `GetLastDamager`, `MarkFulfilled`).
    acting_slot: u32,
    /// T08-063: the seat of the screen this world is heard on; another seat's pickup sounds are placed and quieter.
    local_slot: u32,
    /// The number a script keeps on an entity (`SetCustomData`, `GetCustomData`; T09-246: the arrows a player
    /// collected for the crossbow turret of `5_7_bossarena`).
    custom_data: BTreeMap<EntityId, i64>,
    /// Who sits in which ride (module `rides_glue`).
    rides: rides_glue::RideState,
    /// The level's enemy heights (T09-794). Level data: not saved, taken again from the freshly
    /// spawned level ([`Self::adopt_level_data`]).
    #[serde(skip)]
    enemy_heights: purge_glue::EnemyHeights,
    /// The items picked, or spawnees killed, of each spawner that runs no procedure.
    gone_without_procedure: BTreeMap<EntityId, u32>,
    /// How many `SpawnOne` calls each spawner has answered: the slot index of its formation.
    spawn_one_count: BTreeMap<EntityId, u32>,
    /// The external `.sfc` spawn effect configurations read so far, by path.
    spawn_effect_files: BTreeMap<String, spawners::SpawnEffect>,
    /// Spawnees whose spawn effect is still playing.
    delayed_spawns: Vec<spawners::DelayedSpawn>,
    /// Whether a session flies the projectiles that carry spawnees ([`Self::set_carriers_flown`]).
    carriers_flown: bool,
    /// The carrying projectiles' classes, read by [`Self::resolve_spawn_effects`], by file.
    carrier_classes: BTreeMap<String, crate::projectile::ProjectileClass>,
    /// The bodies of those projectiles' models (T09-797).
    carrier_bodies: BTreeMap<String, crate::hull::Hull>,
    /// Carrying projectiles to start, not yet taken ([`Self::take_carrier_launches`]).
    carrier_launches: Vec<spawners::CarrierLaunch>,
    /// Spawnees a flying projectile carries, by the token it was launched with.
    carriers_in_flight: BTreeMap<u64, spawners::DelayedSpawn>,
    /// The next carrier token.
    next_carrier: u64,
    /// One-shot particle effects started since the presentation layer last took them
    /// ([`Self::take_effect_events`]).
    effect_events: Vec<spawners::EffectEvent>,
    /// Puppet to the death spawner it fires when it dies (`SPuppetEntity.en_henDeathSpawner`).
    death_spawners: BTreeMap<EntityId, EntityId>,
    /// The placed props (T09-084, [`PropRuntime`]).
    props: BTreeMap<EntityId, PropRuntime>,
    /// What each model a prop shows says about breaking (`None`: it does not read).
    prop_models: BTreeMap<String, Option<crate::props::ModelDestruction>>,
    /// The hulls of each (model, mechanism name) a prop shows, or why there is none (T09-145).
    prop_mechanisms: BTreeMap<
        (String, String),
        Result<crate::prop_hulls::PropMechanism, crate::prop_hulls::NoHull>,
    >,
    /// The level's ties that name a prop: test joints and motors (T09-145).
    prop_joints: Vec<props_glue::PropJoint>,
    /// The joint entities of the level that have no ends until a script's `Link` ties them
    /// (T09-535).
    external_joints: BTreeMap<EntityId, props_glue::ExternalJoint>,
    /// What a script's `Link` to an animated mover carries along, by the prop or puppet carried
    /// (T09-548).
    tethers: BTreeMap<EntityId, props_glue::Tether>,
    /// The entity each joint of the level hangs on, by record id
    /// ([`ss2_sim::wld_records::joint_hosts`], T09-229), read before the level spawns.
    joint_hosts: BTreeMap<u32, u32>,
    /// The joints of the level that are hinges, by record id (T09-915, [`crate::joint_hinges`]), read
    /// before the level spawns.
    #[serde(default)]
    joint_hinges: BTreeMap<u32, crate::joint_hinges::JointHinge>,
    /// What the level's file holds, in one number ([`Self::level_mark`], T08-191).
    #[serde(skip)]
    level_mark: u64,
    /// A co-op session keeps what hangs from a hinge still ([`Self::set_hung_still`], T09-915).
    #[serde(skip)]
    hung_still: bool,
    /// The generic motors and the prop the player carries (T09-158, `plates_glue`).
    motors: BTreeMap<EntityId, plates_glue::MotorState>,
    /// Where each player's feet were when the plates were last stepped (T09-867): who comes down
    /// on one brings his speed along.
    plate_feet: BTreeMap<EntityId, Vec3>,
    /// What scripts have set on the pitch axis of the motors that drive hinge platforms, by the
    /// platform's prop (T09-529, [`plates_glue::HingeDrive`]).
    hinge_drives: BTreeMap<EntityId, plates_glue::HingeDrive>,
    carried: Option<EntityId>,
    /// Whether the carrier is on proteins (T09-817); the session says so every step.
    #[serde(skip)]
    carrier_proteins: bool,
    /// The slot of the player who carries [`Self::carried`] (T08-052).
    carrier_slot: u32,
    /// What the other players carry, by slot (T08-164): [`Self::set_carrier_slot`] changes whose hands
    /// [`Self::carried`] are.
    #[serde(default)]
    other_hands: BTreeMap<u32, EntityId>,
    /// The slot of each player the AI was given, by index (T08-052).
    ai_player_slots: Vec<u32>,
    /// A co-op replica's map from the host's entity (as 64 bits) to the one made here for it
    /// (T08-036, module `replica`); empty on a host.
    #[serde(skip)]
    replica_ids: BTreeMap<u64, EntityId>,
    /// The entities of [`Self::replica_ids`] (the values), to tell one made here from one the level placed (T08-116).
    #[serde(skip)]
    replica_made: BTreeSet<EntityId>,
    /// The (spawner, kind) pairs a replica could find no template for and has said so (T08-110).
    #[serde(skip)]
    replica_unmade: BTreeSet<(u64, u32)>,
    /// T08-077, replica: the puppets the host says burn, each by the host's number for it (its body keeps that one, T08-194), with
    /// its number of flames; empty on a host.
    #[serde(skip)]
    replica_burning: BTreeMap<EntityId, u8>,
    /// T09-103, replica: the puppets the host says look at a player, each with that player's slot; empty on a host.
    #[serde(skip)]
    replica_looks: BTreeMap<EntityId, u8>,
    /// T08-152, replica: the health the host last told of each puppet it said lives. A hit of this machine's own may lower
    /// the copy's health but never settle its death: the host alone decides who lives (see [`Self::sync_deaths`]).
    #[serde(skip)]
    replica_told: BTreeMap<EntityId, f32>,
    /// T08-152, replica: the host's entities that a snapshot named and this world could not place, which have been said
    /// in the log (once each, until one is placed again).
    #[serde(skip)]
    replica_said_missed: BTreeSet<u64>,
    /// T09-886, replica: the host's puppets with a model of their own, each with its
    /// [`PuppetRuntime::model_params`]: the host names only the parameter file of a body or a voice.
    #[serde(skip)]
    replica_own_models: BTreeMap<EntityId, String>,
    /// Set on a co-op replica (T08-037): the host owns what a break spawns and says, so the
    /// replica's own copy of those side effects stays off.
    #[serde(skip)]
    replica_mode: bool,
    /// The bodies a replica's predicted step may shove: those whose pose is a guess (T08-071).
    #[serde(skip)]
    replica_shovable: BTreeSet<EntityId>,
    /// The doors and movers of the last snapshots (T08-015, module `replica_mechanisms`); empty on a host.
    #[serde(skip)]
    replica_mechanisms: replica_mechanisms::MechanismHistory,
    /// Lines scripts made players say, copied for the clients while a co-op host has seated
    /// remote players (T08-037); `None` otherwise (zero cost).
    #[serde(skip)]
    tap_messages: Option<Vec<ScriptMessage>>,
    /// T06-015b: a copy of the static sound commands for the co-op clients, like `tap_messages`.
    #[serde(skip)]
    tap_statics: Option<Vec<StaticSoundCommand>>,
    /// T08-093: a copy of the one-shot effects for the co-op clients, like `tap_messages`, each with the seat whose
    /// machine shows it already.
    #[serde(skip)]
    tap_effects: Option<Vec<(spawners::EffectEvent, Option<u8>)>>,
    /// T08-095: the shakers as the host last told them.
    #[serde(skip)]
    replica_shakes: Vec<u8>,
    /// Changes whenever the props' draw changes.
    props_revision: u64,
    /// The static models that break (T09-163, `breakables`).
    scenery: breakables::Scenery,
    /// Counts the item steps that moved an item ([`Self::items_revision`]).
    items_revision: u64,
    /// The death spawners that have fired (`en_bDeathSpawningEnded`).
    death_spawned: std::collections::BTreeSet<EntityId>,
    /// Every record of the level spawned, by record id (T09-075: where a link names a record).
    entity_of_record: BTreeMap<u32, EntityId>,
    /// The world info's spawn slot bookkeeping (T09-083, `spawners` module docs).
    slots: SpawnSlots,
    /// Which spawner made a given spawnee (T09-074: "needs a spawned entity's death credited
    /// back to its own spawner, which nothing tracks yet" — this is that tracking), consulted by
    /// [`Self::credit_spawnee_death`] and removed once consulted (a spawnee dies at most once).
    spawned_by: BTreeMap<EntityId, EntityId>,
    /// `en_henLastSpawned`: the most recent entity each spawner has made, kept past that
    /// runtime's own lifetime (a finished spawner's last spawnee is still a valid answer) — for
    /// [`Self::last_spawned`] (T09-072's own `GetLastSpawned`).
    last_spawned: BTreeMap<EntityId, EntityId>,
    /// What every `trigger_spawner_*` call started from a level script scales a fresh spawn's
    /// own total by (`Effective::spawn_count`, module docs on [`Self::trigger_spawner_simple`]):
    /// set by [`Self::set_spawn_effective`] (`PlaySession` keeps this fresh from its own
    /// difficulty/player-count/co-op settings every update), defaulting to one player at Normal
    /// difficulty with no co-op scaling for a bare `GameplayWorld` nothing has configured yet.
    spawn_effective: Effective,
    /// How many recognised spawners no level script's own program ever names in one of the five
    /// spawn commands (module docs on [`Self::spawners_unreferenced`] the getter) — counted once
    /// by the chapter boot, never started by it.
    spawners_unreferenced: usize,
    /// How many placed puppets were left dormant because a spawner owns them as its template
    /// (`is_dormant_template`); see [`Self::dormant_puppet_templates`].
    dormant_puppet_templates: usize,
    /// How many enemies the last [`Self::sync_deaths`] buried ([`Self::enemies_just_died`]).
    #[serde(skip)]
    enemies_just_died: u32,
    /// Where each player was at the last [`Self::think_triggers`].
    #[serde(skip)]
    trodden: BTreeMap<EntityId, Vec3>,
    /// How many evil puppets the level placed live (the enemies of the kills total, [`Self::kills_total`]).
    placed_enemies: u32,
    /// The death spawners that what the level placed names, each with whether what it makes is in the kills total (a
    /// puppet that is no enemy takes its own out of it), as the level was loaded.
    placed_deaths: Vec<(EntityId, bool)>,
    /// Bumped whenever a puppet joins or leaves the live roster ([`Self::roster_serial`]).
    roster_serial: u64,
    /// Same for placed props; see [`Self::dormant_prop_templates`].
    dormant_prop_templates: usize,
    /// Same for placed item pickups; see [`Self::dormant_item_templates`].
    dormant_item_templates: usize,
    /// Every player this engine currently tracks (T09-071, [`player_entity_id`] module docs),
    /// kept fresh by [`Self::sync_player`] every tick — empty until the first call, so a
    /// `GameplayWorld` nothing has wired a `PlaySession` into (most tests) answers every player
    /// query with "no players" rather than a stale or invented one.
    players: BTreeMap<EntityId, PlayerRecord>,
    /// The pickup hulls read from the item models, by model path
    /// ([`Self::resolve_item_hulls`]).
    item_hulls: BTreeMap<String, Hull>,
    /// What the static triangles of the level are made of ([`Self::set_surfaces`], T09-143).
    pub(crate) surfaces: crate::free_body::SurfaceTable,
    /// The surface of the bodies of an item or prop model, by model path
    /// ([`Self::resolve_model_surfaces`]); a model not in it is the default surface.
    model_surfaces: BTreeMap<String, crate::free_body::Surface>,
    /// Each player's hull as the session last reported it ([`Self::set_player_hull`]).
    player_hulls: BTreeMap<EntityId, PlayerHull>,
    /// Every spawned `SLocatorEntity` (T09-071, [`LocatorVolume`] module docs): `IsInside`'s own
    /// real target.
    locators: BTreeMap<EntityId, LocatorVolume>,
    /// Every spawned `SDoorEntity` (T07-012, `crate::mechanisms` module docs), keyed by its own
    /// entity.
    doors: BTreeMap<EntityId, DoorRuntime>,
    /// Each door's own world placement and model/animation reference ([`DoorPlacement`]).
    door_placements: BTreeMap<EntityId, DoorPlacement>,
    /// The hulls each door collides with once its model is read (T09-178, [`doors_glue`]).
    door_bodies: BTreeMap<EntityId, doors_glue::DoorBody>,
    /// Whether closed doors get a collider ([`Self::set_door_collision`]). Off by default until a
    /// caller turns it on (T07-055: `ss2-app` does, once its own render step has resolved and
    /// drawn the level's doors) — an invisible slab in a doorway the player can see through would
    /// block them for no visible reason.
    door_collision: bool,
    /// Per-door override of [`DOOR_COLLIDER_HALF_EXTENTS`] (T07-055,
    /// [`Self::set_door_collider_half_extents`]): a caller that loaded the real model gives its
    /// own bind-pose bounds here instead of the generic slab.
    door_collider_half_extents: BTreeMap<EntityId, Vec3>,
    /// Whether a door has a drawn model right now (T07-055, [`Self::set_door_model_resolved`]):
    /// absent means "yes" (so a caller that never calls this, like every test that predates
    /// T07-055, keeps seeing every door collide once [`Self::door_collision`] is on) —
    /// [`Self::door_colliders`] only returns a door's box while both this and the master switch
    /// say so, so a door whose own model never resolved or loaded never blocks even with the
    /// switch on.
    door_resolved: BTreeMap<EntityId, bool>,
    /// How many spawned doors had a non-empty `ep_idOpenAnim` (the data-gated "how many resolve
    /// their animation" count, module docs: this crate cannot load the model itself).
    doors_with_open_anim: usize,
    /// Every spawned `SAnimatedMoverEntity` (T07-012), keyed by its own entity.
    movers: BTreeMap<EntityId, MoverRuntime>,
    /// How many spawned movers had a non-empty `ep_idAnimation`.
    movers_with_animation: usize,
    /// Each mover's own envelope (T07-057, `MoverEnvelope`).
    mover_envelopes: BTreeMap<EntityId, MoverEnvelope>,
    /// The placements the data parents to a mover and their live collision (T07-059,
    /// `mover_parts`).
    mover_parts: mover_parts::MoverParts,
    /// The chapter chain and the current chapter (`chapters` module docs).
    chapters: chapters::Chapters,
    /// Level-flow script commands' state (T09-073, `level_flow` module docs).
    flow: level_flow::LevelFlow,
    /// The script animation commands' state (T09-080).
    anims: macro_anim::MacroAnims,
    /// Barrier and force fields (T09-081, `barriers` module docs).
    barriers: barriers::Barriers,
    /// Each named entity's editor name (`CEntityProperties.4`), or for an entity with no
    /// property record (a spawner) the first script variable bound to it: diagnostics only
    /// ([`Self::entity_name`]).
    names: BTreeMap<EntityId, String>,
    /// Every named event delivered to the scripts since the last [`Self::take_event_log`], when
    /// [`Self::set_event_log`] turned the log on (diagnostics: `ss2-app --demo-compare`).
    event_log: Option<Vec<(String, Option<EntityId>)>>,
    /// Seconds left on the world info's script timer, while it runs (`timer`).
    timer: Option<f32>,
    /// The seconds the running timer was started with (`timer`; the HUD's time bar is full there).
    timer_total: f32,
    /// The world info's script counter (`StartCountDown`, `IncreaseCounter`, `DecreaseCounter`; `timer` module):
    /// the count and the number it counts to, `None` while none runs.
    counter: Option<(i32, i32)>,
    /// T09-020g: the player's birth and the campaign's end sequence (`campaign_end`).
    campaign_end: campaign_end::CampaignEnd,
    /// The macro entities whose `CMacroEntity.4` is 0: the boot does not start their function
    /// (`macro_glue`).
    macro_idle: std::collections::BTreeSet<EntityId>,
    /// `ReportDamage` requests on entities without a puppet runtime to arm (T09-076, `queries`
    /// module docs).
    damage_reports: std::collections::BTreeSet<EntityId>,
    /// Players whose next hurt a script asked to hear of (`ReportDamage`, T09-772).
    player_reports: std::collections::BTreeSet<EntityId>,
    /// Points the world info's `macAddScore` gave since the last
    /// [`Self::take_script_score`] (`score` module).
    script_score: i64,
    /// The game info's mode is single player (`macIsSinglePlayer`): true until co-op lands.
    single_player: bool,
    /// The items the characters hold as tools (`pick` module).
    picks: pick::Picks,
}

/// The fixed tick rate [`TriggerRouter::think`]/[`TriggerRouter::send_after`] convert a delay's
/// seconds into ticks at (`main-loop.md` section 7's own conversion rule,
/// `ss2_sim::due_tick_after`) — matches [`EntityModel::simple`]'s own choice below, not a
/// reading: the original has no fixed tick at all (`main-loop.md` section 2's own "no tick rate"
/// summary), so some rate has to be chosen to turn a delay in seconds into a comparable,
/// deterministic integer for the FIFO tie-break.
const TRIGGER_TICK_HZ: u32 = 60;

impl Default for GameplayWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl GameplayWorld {
    /// A fresh world with this module's classes registered and nothing spawned yet.
    #[must_use]
    pub fn new() -> Self {
        let mut classes = Classes::new();
        let game_classes = register(&mut classes).expect("the gameplay classes are valid");
        Self {
            model: Model(EntityModel::simple(classes, 60)),
            classes: game_classes,
            puppets: BTreeMap::new(),
            friends: Arc::default(),
            player_starts: Vec::new(),
            items: BTreeMap::new(),
            ai_time: 0.0,
            ai_clock: 0.0,
            war: WarRing::default(),
            war_sample_at: 1.0,
            threat_sounds: Vec::new(),
            music: music_glue::MusicState::default(),
            nav: None,
            path_budget: crate::ai_budget::PathBudget::new(crate::ai_budget::PathConfig::default()),
            path_tick: 0,
            think_gate: crate::think_rate::ThinkGate::default(),
            gravity: crate::ground::DEFAULT_GRAVITY,
            markers: crate::markers::Markers::new(),
            tactics: BTreeMap::new(),
            record_entities: BTreeMap::new(),
            patrol_commands: BTreeMap::new(),
            corpses: Vec::new(),
            sounds: Default::default(),
            prop_landings: Vec::new(),
            triggers: TriggerRouter::new(),
            trigger_unsupported_targets: BTreeMap::new(),
            named_event_counts: BTreeMap::new(),
            resolved_cache: BTreeMap::new(),
            no_auto_aim: std::collections::BTreeSet::new(),
            dead_patrol_ends: Vec::new(),
            pending_explosions: Vec::new(),
            death_bursts: Vec::new(),
            death_velocities: std::collections::VecDeque::new(),
            corpse_sinks: Vec::new(),
            water_fx: Vec::new(),
            model_breaks: Vec::new(),
            macros: MacroRuntime::new(TRIGGER_TICK_HZ),
            held_script_events: None,
            macro_pending: Vec::new(),
            macro_load: MacroLoadReport::default(),
            spawner_setups: BTreeMap::new(),
            spawners: Vec::new(),
            spawner_clock: 0.0,
            spawner_objects: BTreeMap::new(),
            boss: boss::BossWorld::default(),
            tools: tools_glue::ToolsWorld::default(),
            spawn_table: crate::spawn_shapes::SpawnTable::new(
                crate::spawn_shapes::SPAWN_TABLE_SEED,
            ),
            spawn_fresh: crate::spawn_shapes::SpawnRng::new(crate::spawn_shapes::SPAWN_TABLE_SEED),
            script_rng: crate::spawn_shapes::SpawnRng::new(1),
            spawn_gravity: 30.0,
            killers: BTreeMap::new(),
            zones: Vec::new(),
            fluids: BTreeMap::new(),
            hazard_clock: 0.0,
            material_clock: 0.0,
            material_last: BTreeMap::new(),
            material_slow: BTreeMap::new(),
            bouncers: BTreeMap::new(),
            bounce_clock: 0.0,
            diamonds: diamonds_glue::DiamondWorld::default(),
            shakers: BTreeMap::new(),
            shake_clock: 0.0,
            burst_shakes: Vec::new(),
            pickup_rules: None,
            refused_items: BTreeMap::new(),
            flights: BTreeMap::new(),
            air_wishes: BTreeMap::new(),
            launch_velocities: BTreeMap::new(),
            spawn_sources: BTreeMap::new(),
            spawn_source_runs: BTreeMap::new(),
            picked_items: BTreeSet::new(),
            picked_by: BTreeMap::new(),
            acting_slot: 0,
            local_slot: 0,
            custom_data: BTreeMap::new(),
            rides: rides_glue::RideState::default(),
            enemy_heights: purge_glue::EnemyHeights::default(),
            gone_without_procedure: BTreeMap::new(),
            spawn_one_count: BTreeMap::new(),
            spawn_effect_files: BTreeMap::new(),
            effect_events: Vec::new(),
            delayed_spawns: Vec::new(),
            carriers_flown: false,
            carrier_classes: BTreeMap::new(),
            carrier_bodies: BTreeMap::new(),
            carrier_launches: Vec::new(),
            carriers_in_flight: BTreeMap::new(),
            next_carrier: 0,
            death_spawners: BTreeMap::new(),
            props: BTreeMap::new(),
            prop_models: BTreeMap::new(),
            prop_mechanisms: BTreeMap::new(),
            prop_joints: Vec::new(),
            external_joints: BTreeMap::new(),
            tethers: BTreeMap::new(),
            joint_hosts: BTreeMap::new(),
            joint_hinges: BTreeMap::new(),
            level_mark: 0,
            hung_still: false,
            motors: BTreeMap::new(),
            plate_feet: BTreeMap::new(),
            hinge_drives: BTreeMap::new(),
            carried: None,
            carrier_proteins: false,
            carrier_slot: 0,
            other_hands: BTreeMap::new(),
            ai_player_slots: Vec::new(),
            replica_ids: BTreeMap::new(),
            replica_made: BTreeSet::new(),
            replica_unmade: BTreeSet::new(),
            replica_burning: BTreeMap::new(),
            replica_looks: BTreeMap::new(),
            replica_told: BTreeMap::new(),
            replica_said_missed: BTreeSet::new(),
            replica_own_models: BTreeMap::new(),
            replica_mode: false,
            replica_shovable: BTreeSet::new(),
            replica_mechanisms: Default::default(),
            tap_messages: None,
            tap_statics: None,
            tap_effects: None,
            replica_shakes: Vec::new(),
            props_revision: 0,
            scenery: breakables::Scenery::default(),
            items_revision: 0,
            death_spawned: std::collections::BTreeSet::new(),
            entity_of_record: BTreeMap::new(),
            slots: SpawnSlots::default(),
            spawned_by: BTreeMap::new(),
            last_spawned: BTreeMap::new(),
            spawn_effective: Effective::new(
                DifficultyTable::default().get(Difficulty::default()),
                &CoopScaling::default(),
                1,
            )
            .expect("1 player at the default difficulty, with no co-op scaling, is always valid"),
            spawners_unreferenced: 0,
            dormant_puppet_templates: 0,
            enemies_just_died: 0,
            trodden: BTreeMap::new(),
            placed_enemies: 0,
            placed_deaths: Vec::new(),
            roster_serial: 0,
            dormant_item_templates: 0,
            dormant_prop_templates: 0,
            players: BTreeMap::new(),
            item_hulls: BTreeMap::new(),
            surfaces: crate::free_body::SurfaceTable::default(),
            model_surfaces: BTreeMap::new(),
            player_hulls: BTreeMap::new(),
            locators: BTreeMap::new(),
            doors: BTreeMap::new(),
            door_placements: BTreeMap::new(),
            door_collision: false,
            door_collider_half_extents: BTreeMap::new(),
            door_bodies: BTreeMap::new(),
            door_resolved: BTreeMap::new(),
            doors_with_open_anim: 0,
            movers: BTreeMap::new(),
            movers_with_animation: 0,
            mover_envelopes: BTreeMap::new(),
            mover_parts: mover_parts::MoverParts::default(),
            chapters: chapters::Chapters::default(),
            flow: level_flow::LevelFlow::default(),
            anims: macro_anim::MacroAnims::default(),
            barriers: barriers::Barriers::default(),
            names: BTreeMap::new(),
            event_log: None,
            timer: None,
            timer_total: 0.0,
            counter: None,
            campaign_end: Default::default(),
            macro_idle: std::collections::BTreeSet::new(),
            damage_reports: std::collections::BTreeSet::new(),
            player_reports: std::collections::BTreeSet::new(),
            script_score: 0,
            single_player: true,
            picks: pick::Picks::default(),
        }
    }

    /// Set the level's own navigation mesh (T07-051, T09-045): `None` clears it, so
    /// [`Self::think_ai`] falls back to the straight line every mover walks. Does not change the spawned
    /// entities or any puppet's own live state.
    pub fn set_nav_graph(&mut self, nav: Option<ss2_world::nav::NavGraph>) {
        self.nav = nav;
    }

    /// The level's navigation mesh, for the next game in the same level (T02-049): play only reads it.
    pub(crate) fn take_nav_graph(&mut self) -> Option<ss2_world::nav::NavGraph> {
        self.nav.take()
    }

    /// Set the level's gravity (T09-125): the pull on a puppet that has no floor under it is the
    /// magnitude of its vertical part; a non-finite or zero gravity keeps the default of the retail
    /// levels ([`crate::ground::DEFAULT_GRAVITY`]).
    pub fn set_gravity(&mut self, gravity: Vec3) {
        let pull = gravity.y.abs();
        self.gravity = if pull.is_finite() && pull > 0.0 {
            pull
        } else {
            crate::ground::DEFAULT_GRAVITY
        };
    }

    /// The registered classes.
    #[must_use]
    pub const fn classes(&self) -> &GameClasses {
        &self.classes
    }

    /// The underlying entity model (read-only: inspect properties, transforms and counts).
    #[must_use]
    pub fn model(&self) -> &EntityModel<SimpleWorld> {
        &self.model
    }

    fn property_f32(&self, id: EntityId, name: &str) -> f32 {
        match self.model.get(id, name) {
            Ok(PropertyValue::F32(v)) => v,
            _ => 0.0,
        }
    }

    fn property_i32(&self, id: EntityId, name: &str) -> i32 {
        match self.model.get(id, name) {
            Ok(PropertyValue::I32(v)) => v,
            _ => 0,
        }
    }

    /// `None` when the property is missing, not text, or stores an empty string (T09-040: a
    /// puppet's own `.ep` path, or no path at all).
    fn property_text(&self, id: EntityId, name: &str) -> Option<String> {
        match self.model.get(id, name) {
            Ok(PropertyValue::Text(v)) if !v.is_empty() => Some(v),
            _ => None,
        }
    }

    /// Build a [`PuppetRuntime`] for an already-spawned entity `id` of a [`GameClasses::puppet`]
    /// leaf (module docs on [`Self::spawn_records`]): shared by the level's own placed puppets
    /// and by `Self::spawn_copy` (T09-018), so a spawner's copy gets exactly the
    /// same health/armour/alignment/AI wiring a placed puppet does. Does not check the class
    /// itself — callers only call this once they already know `id` is a puppet.
    fn build_puppet_runtime(&self, id: EntityId) -> PuppetRuntime {
        let transform = self
            .model
            .world_transform(id)
            .unwrap_or(Transform::IDENTITY);
        let position = Vec3::new(
            transform.translation[0],
            transform.translation[1],
            transform.translation[2],
        );
        let model_transform = transform_matrix(&transform);
        let params_path = self.property_text(id, "params_path");
        let health = self.property_f32(id, "health");
        let armor = self.property_f32(id, "armor");
        let alignment = Alignment::from_raw(self.property_i32(id, "alignment"));
        PuppetRuntime {
            entity: id,
            // `+ 1`: `TargetId(0)` is reserved for `crate::play::PLAYER_TARGET`, and a puppet's
            // own `EntityId` can be `0` (the very first entity a fresh `EntityModel` ever spawns
            // is index 0, generation 0) — without the offset that puppet's target id would
            // collide with the player's own.
            target_id: target_of(id),
            collider_id: ColliderId(id.to_u64()),
            position,
            velocity: Vec3::ZERO,
            velocity_from: position,
            model_transform,
            params_path,
            own_model_params: None,
            health,
            max_health: health,
            invulnerable: false,
            script: ScriptState::default(),
            vigour: Vigour::default(),
            report_damage: false,
            damaged_pending: false,
            armor,
            alignment,
            alive: health > 0.0,
            ai: AiState::default(),
            blackboard: Blackboard::default(),
            attack: None,
            behavior_path: None,
            default_state: None,
            brain: None,
            sniper_multiplier: 1.0,
            death: None,
            corpse: enemy_attacks::CorpseConfig::default(),
            accumulated_damage: 0,
            damage_memory: 0.0,
            death_noted: false,
            kill_score: 0,
            ko: KnockOutState::None,
            ko_restart_gate: 0.0,
            ko_body: None,
            anim: AnimIntent::default(),
            locomotion: moving_anim::Locomotion::default(),
            moved_parts: Vec::new(),
            drawn_parts: Vec::new(),
            action_clock: crate::bone_pose::ActionClock::default(),
            told_deed: None,
            opening_clip: None,
            opening_from: None,
            opening_for: 0.0,
            slot_shows: puppet_anim::SlotShows::default(),
            death_motion: Default::default(),
            death_push: Vec3::ZERO,
            fixed_mount: self.is_fixed_mount(id),
            legged: self.has_class(id, LEGGED_CLASS),
            passive: false,
            kind: crate::foe::Kind::default(),
            foes: crate::foe::FoeMemory::default(),
            damaged_by: None,
            damaged_by_seat: 0,
            touched_by: None,
            coop_strength: damage::CoopEnemyStrength::SOLO,
            just_spawned: false,
            examine: None,
            friends: Arc::default(),
            kin: Arc::default(),
            turn_rate: None,
            gun_accel: None,
            gun: crate::turret::GunMotion::default(),
            hidden: false,
            vanish_at: None,
            rising_until: None,
            motion: None,
            fluid: FluidContact::default(),
            keep_breath: None,
            breath: crate::fluids::Breath::default(),
            turning: facing::Turning::default(),
            actions: ActionRunner::for_key(id.to_u64()),
            moments: MomentLog::default(),
            purge: purge_glue::PurgeMemory::default(),
            senses: Senses::default(),
            nav: Navigator::default(),
            patrol: crate::patrol::PatrolState::new(id.to_u64()),
            moving_range: crate::movers::MovingRange::default(),
            ground: crate::ground::Ground::default(),
            on_arc: false,
            riding: None,
            door_riding: None,
            hull: crate::hull::Hull::STAND_IN,
            steer: crate::steer::Steering::for_key(id.to_u64()),
            steer_switches: crate::steer::Switches::default(),
            stretch: 1.0,
            body: None,
            look: None,
            solids: Default::default(),
            mass: None,
            tools: crate::puppet_tools::HeldTools::default(),
        }
    }

    /// Name the puppet's behaviour file and start state from the record it was placed (or
    /// copied) from, then equip it from what [`Self::resolve_enemy_attacks`] resolved (T09-063).
    /// The record is read directly rather than through a bound property: the behaviour link is
    /// null for the placed puppets without one (`has_no_behavior`), which a bound text property
    /// would count as a member of the wrong type.
    fn attach_behavior(&self, puppet: &mut PuppetRuntime, record: &Record) {
        puppet.behavior_path = record_text(record, "en_pcbCharacterBehavior");
        puppet.default_state = record_text(record, "en_idDefaultState");
        puppet.senses = Senses::from_record(record);
        puppet.kind = crate::foe::Kind::from_record(record);
        puppet.own_model_params =
            template_model_params(record).filter(|own| puppet.params_path.as_ref() != Some(own));
        puppet.nav.settings = NavSettings::from_record(record);
        puppet.stretch = match record.find(&MemberKey::any("en_fStretch")) {
            Some(RecordValue::Float(v)) if v.is_finite() && *v > 0.0 => *v as f32,
            _ => 1.0,
        };
        puppet.steer_switches = crate::steer::Switches {
            feelers: !record_flag(record, "en_bDisableFeelers"),
            deblocking: !record_flag(record, "en_bDisableDeblocking"),
        };
        self.attach_patrol(puppet, record);
        self.equip_from_cache(puppet);
    }

    /// The difficulty's `dif_fEnemyHealthMultiplier` this world gives new enemies (T09-031b).
    fn enemy_health_multiplier(&self) -> Milli {
        self.spawn_effective.modifiers().enemy_health()
    }

    /// Give a puppet created after [`Self::resolve_enemy_attacks`] ran (a spawner's copy) what
    /// that call resolved for its parameter and behaviour files (T09-063): its own nominal speed
    /// from the same range, the same attack profile and the same `.cb` brain. A file pair never
    /// resolved leaves the puppet on the shared stand-in, as before.
    fn equip_from_cache(&self, puppet: &mut PuppetRuntime) {
        let Some(params) = puppet.model_params().map(str::to_owned) else {
            return;
        };
        if let Some(resolved) = self
            .resolved_cache
            .get(&(params, puppet.behavior_path.clone()))
        {
            resolved.apply(puppet, self.ai_time, self.enemy_health_multiplier());
        }
    }

    /// Whether the entity `id` is a placed turret ([`PuppetRuntime::fixed_mount`]).
    fn is_fixed_mount(&self, id: EntityId) -> bool {
        self.has_class(id, crate::turret::TURRET_CLASS)
    }

    /// Whether the entity `id` is of the class called `class`.
    fn has_class(&self, id: EntityId, class: &str) -> bool {
        let registry = self.model.world().registry();
        self.model
            .world()
            .class_of(id)
            .ok()
            .and_then(|c| registry.class_name(c))
            .is_some_and(|name| name == class)
    }

    /// Build an [`ItemRuntime`] for an already-spawned entity `id`, `None` for a class
    /// [`GameClasses::item`] does not recognise or `items::effect_for_class` does not model
    /// (module docs on [`Self::build_puppet_runtime`]: the same share between placed items and
    /// `Self::spawn_copy`'s own item spawnees, T09-018).
    fn build_item_runtime(&self, id: EntityId, record: &Record) -> Option<ItemRuntime> {
        let registry = self.model.world().registry();
        let class = self.model.world().class_of(id).ok()?;
        if !registry.is_a(class, self.classes.item) {
            return None;
        }
        let name = registry.class_name(class)?;
        let mut effect = items::effect_for_class(name)?;
        if let ItemEffect::AmmoPack { amounts } = &mut effect {
            *amounts = pack_amounts(record);
        }
        if let ItemEffect::Repair { amount } = &mut effect {
            *amount = repair_amount(record).unwrap_or(items::REPAIR_AMOUNT);
        }
        let transform = self
            .model
            .world_transform(id)
            .unwrap_or(Transform::IDENTITY);
        let position = Vec3::new(
            transform.translation[0],
            transform.translation[1],
            transform.translation[2],
        );
        let model_transform = transform_matrix(&transform);
        let model_path = self.property_text(id, "model_path");
        let no_gravity = matches!(
            self.model.get(id, "no_gravity"),
            Ok(PropertyValue::Bool(true))
        );
        let hull = model_path
            .as_ref()
            .and_then(|path| self.item_hulls.get(path).copied())
            .unwrap_or(items::STANDARD_ITEM_HULL);
        Some(ItemRuntime {
            entity: id,
            position,
            model_transform,
            model_path,
            body: crate::free_body::FreeBody::new(position, no_gravity).settling(),
            no_gravity,
            hull,
            effect,
            riding: None,
            thrown: false,
            made_as: None,
            taken: 0,
            made_by: EntityId::NULL,
            shown: None,
            stretch: 1.0,
        })
    }

    /// Spawn one entity per `records` (`EntityModel::spawn_records`'s own order and rules), then
    /// build the puppet damage roster from whatever spawned as a [`GameClasses::puppet`]
    /// (`registry.is_a`, so every concrete movement leaf counts). Existing puppets are kept;
    /// spawning twice adds a second roster's worth (callers that reload a level should start a
    /// fresh [`GameplayWorld`]).
    pub fn spawn_records(&mut self, records: &[Record]) -> SpawnReport {
        let report = self.model.spawn_records(records);
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            self.record_entities.insert(record.id, id);
            if !record.name.is_empty() {
                self.names.insert(id, record.name.clone());
            }
            // `CMacroEntity.4`: whether the macro entity starts its function when it is created
            // (the class's own create hook tests it before `StartProgramFunction`; 801 of the
            // retail data's 1,094 are 1). The other 293 are started by a script's
            // `StartFunction`.
            if record.class == "CMacroEntity"
                && matches!(
                    record.find(&MemberKey::named("CMacroEntity", "4")),
                    Some(RecordValue::Int(0))
                )
            {
                self.macro_idle.insert(id);
            }
        }
        let registry = self.model.world().registry();
        let puppet_class = self.classes.puppet;
        // `docs/re/brain-assignment.md` section 1: a placed puppet whose spawner link is set (or
        // that is a multi-spawner template) is a **dormant template** — the original never boots
        // it as a live puppet; its spawner copies its record when a script starts the spawner.
        // 2,195 of the retail data's 2,328 placed puppets are such templates, so making them live
        // here put every enemy of a level on the map, awake and hostile, at load.
        let puppet_ids: Vec<(EntityId, bool, &Record)> = records
            .iter()
            .zip(report.entities.iter())
            .filter_map(|(record, &(_, id))| {
                let id = id?;
                self.model
                    .world()
                    .class_of(id)
                    .is_ok_and(|c| registry.is_a(c, puppet_class))
                    .then_some((record, id))
            })
            .filter_map(|(record, id)| {
                if is_dormant_template(record, "SPuppetEntity") {
                    self.dormant_puppet_templates += 1;
                    None
                } else {
                    Some((id, has_no_behavior(record), record))
                }
            })
            .collect();
        for (id, passive, record) in puppet_ids {
            let mut runtime = self.build_puppet_runtime(id);
            runtime.passive = passive;
            self.attach_behavior(&mut runtime, record);
            if runtime.alignment == Alignment::Evil {
                self.placed_enemies += 1;
            }
            foes_glue::insert_puppet(&mut self.friends, &mut self.puppets, id, runtime);
            self.rides.queue_mounts(id, record);
            self.roster_serial += 1;
        }
        // T09-114: a spawn source the level stores with the spawner (`en_henSpawnSource`), as
        // if a script had set it. **Left out** (**stand-in**): one whose inline configuration names
        // no spawn animation (the Pyramid of `7_7`). Its model has no attachment to release at; the
        // original seems to fall back to the model's origin (read, medium-low), which is not
        // checked against the game, so these spawn at the spawner.
        for record in records.iter().filter(|r| r.class == "SSpawnerEntity") {
            if let Some(RecordValue::Ref(Some(source))) =
                record.find(&MemberKey::named("SSpawnerEntity", "31"))
                && let Some(&spawner) = self.record_entities.get(&record.id)
                && let Some(&source) = self.record_entities.get(source)
                && !spawners::releases_without_animation(record, &self.spawner_objects)
            {
                self.spawn_sources.insert(spawner, source);
            }
        }
        // T09-006: collect every spawned `CChapterInfoEntity` (module docs: player start/respawn
        // markers) so `PlaySession::respawn` can read a chapter's own start health/armour.
        let player_start_class = self.classes.player_start;
        for &(_, id) in &report.entities {
            let Some(id) = id else { continue };
            let registry = self.model.world().registry();
            let is_start = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, player_start_class));
            if !is_start {
                continue;
            }
            let transform = self
                .model
                .world_transform(id)
                .unwrap_or(Transform::IDENTITY);
            let position = Vec3::new(
                transform.translation[0],
                transform.translation[1],
                transform.translation[2],
            );
            self.player_starts.push(PlayerStartInfo {
                position,
                start_health: self.property_f32(id, "start_health"),
                start_armor: self.property_f32(id, "start_armor"),
                next_level: self.property_text(id, "next_level"),
            });
        }
        // T09-016: collect every spawned item pickup whose leaf class `items::effect_for_class`
        // recognises (module docs: a class it does not model yet, e.g. the ammo pack or the
        // repair item, is left out exactly as before this task — not an error).
        // A placed item that a spawner owns is the same kind of dormant template as a puppet
        // (`docs/re/chapter-restore.md`: a placed item hides itself until its spawner makes one).
        // Counted from the records, whether or not the model knows the item's class: an item class
        // the game does not model yet is not live either.
        self.dormant_item_templates += records
            .iter()
            .filter(|r| {
                r.members.iter().any(|m| m.owner == "SBaseItemEntity")
                    && is_dormant_template(r, "SBaseItemEntity")
            })
            .count();
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let Some(item) = self.build_item_runtime(id, record) else {
                continue;
            };
            if is_dormant_template(record, "SBaseItemEntity") {
                continue;
            }
            self.items.insert(id, item);
        }
        // A placed prop a spawner owns is a template too; props have no roster yet, so count them.
        self.dormant_prop_templates += records
            .iter()
            .filter(|r| {
                r.members.iter().any(|m| m.owner == "SPropEntity")
                    && is_dormant_template(r, "SPropEntity")
            })
            .count();
        // T09-021: collect every spawned `CDetectorAreaEntity` into the trigger router
        // (`crate::triggers` module docs). `records` is zipped with `report.entities` directly
        // (both are in the same record order) so the raw record is still at hand for the
        // primitive's own shape/size, which the generic property bindings above do not read.
        let detector_class = self.classes.detector;
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let is_detector = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, detector_class));
            if !is_detector {
                continue;
            }
            let transform = self
                .model
                .world_transform(id)
                .unwrap_or(Transform::IDENTITY);
            let position = Vec3::new(
                transform.translation[0],
                transform.translation[1],
                transform.translation[2],
            );
            let target = match self.model.get(id, "target") {
                Ok(PropertyValue::Entity(e)) if !e.is_null() => Some(e),
                _ => None,
            };
            let players_only = matches!(
                self.model.get(id, "players_only"),
                Ok(PropertyValue::Bool(true))
            );
            let custom = matches!(self.model.get(id, "custom"), Ok(PropertyValue::Bool(true)));
            let [x, y, z, w] = transform.rotation;
            let (shape, radius) = detector_shape_from_record(record, Quat::from_xyzw(x, y, z, w))
                .unwrap_or((
                    crate::triggers::AreaShape::Sphere,
                    crate::triggers::DEFAULT_TRIGGER_RADIUS,
                ));
            let mut area = TriggerArea::new(position, radius);
            area.shape = shape;
            area.target = target;
            area.players_only = players_only;
            area.custom = custom;
            self.triggers.add_area(id, area);
            if mover_parts::has_mover_ancestor(records, record) {
                self.mover_parts.areas.push(id);
            }
        }
        // T09-071 (`docs/re/mechanism-classes-triggers.md`): collect every spawned
        // `SLocatorEntity` into [`Self::locators`] — `IsInside`'s own real target (module docs on
        // `LocatorVolume`/`register`'s own locator section).
        let locator_class = self.classes.locator;
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let is_locator = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, locator_class));
            if !is_locator {
                continue;
            }
            let transform = self
                .model
                .world_transform(id)
                .unwrap_or(Transform::IDENTITY);
            let position = Vec3::new(
                transform.translation[0],
                transform.translation[1],
                transform.translation[2],
            );
            let sphere = matches!(self.model.get(id, "sphere"), Ok(PropertyValue::Bool(true)));
            let stretch = locator_stretch_from_record(record).unwrap_or(DEFAULT_LOCATOR_STRETCH);
            let [qx, qy, qz, qw] = transform.rotation;
            self.locators.insert(
                id,
                LocatorVolume {
                    position,
                    rotation: Quat::from_xyzw(qx, qy, qz, qw),
                    stretch,
                    sphere,
                },
            );
        }
        // T07-012 (`crate::mechanisms` module docs): collect every spawned `SDoorEntity` into its
        // own [`crate::mechanisms::DoorRuntime`], and a sphere trigger area for its detection hull
        // (module docs on the box's own geometry being an open question, T01-306) — reusing
        // `self.triggers`'s own router exactly like a `CDetectorAreaEntity` (T09-021 module docs),
        // targeted at the door itself so `Self::classify_delivered` can route a delivered
        // `GameEvent::Trigger` straight into [`Self::door_touch`], the same path a script-bound
        // detector's own "notify this entity" already takes. Unlike a detector's, the area has no
        // latch (`TriggerArea::door`): every touch touches the door again.
        let door_class = self.classes.door;
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let is_door = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, door_class));
            if !is_door {
                continue;
            }
            let transform = self
                .model
                .world_transform(id)
                .unwrap_or(Transform::IDENTITY);
            let position = Vec3::new(
                transform.translation[0],
                transform.translation[1],
                transform.translation[2],
            );
            let locked = matches!(self.model.get(id, "locked"), Ok(PropertyValue::Bool(true)));
            let closing_delay = self.property_f32(id, "closing_delay");
            let players_only = matches!(
                self.model.get(id, "players_only"),
                Ok(PropertyValue::Bool(true))
            );
            let open_anim = self.property_text(id, "open_anim");
            if open_anim.is_some() {
                self.doors_with_open_anim += 1;
            }
            self.doors
                .insert(id, DoorRuntime::new(locked, closing_delay, players_only));
            let body = doors_glue::DoorBody::of(record);
            let (stretch, no_hull) = (body.stretch(), body.reach().none());
            self.door_bodies.insert(id, body);
            self.door_placements.insert(
                id,
                DoorPlacement {
                    position,
                    model_transform: transform_matrix(&transform) * Mat4::from_scale(stretch),
                    model_path: self.property_text(id, "model_path"),
                    open_anim,
                },
            );
            // T09-158: a door with a detector on neither side has no detection hull
            // (`door-mover-rules.md` section 7): no touch opens it.
            if no_hull {
                continue;
            }
            if let Some(body) = self.door_bodies.get_mut(&id) {
                body.detector = true;
            }
            let mut area = TriggerArea::new(position, DOOR_DETECTION_RADIUS);
            area.target = Some(id);
            area.players_only = players_only;
            area.door = true;
            self.triggers.add_area(id, area);
        }
        // T07-012: collect every spawned `SAnimatedMoverEntity` into its own
        // [`crate::mechanisms::MoverRuntime`]; `OnTrigger`'s own wiring is
        // `Self::classify_delivered`, same as a door's. T07-057: also capture its own spawn-time
        // local placement (`en_qvDefault`, [`MoverEnvelope::default_local`]) — before anything
        // ever calls `Self::think_mechanisms` and starts overwriting it — so a caller that never
        // resolves a real envelope (every test that predates T07-057, or a mover whose own
        // `ep_peacAnimConfig` chain does not resolve, module docs) still has a placement to fall
        // back to, unchanged from today.
        let mover_class = self.classes.mover;
        for (_record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let is_mover = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, mover_class));
            if !is_mover {
                continue;
            }
            if self.property_text(id, "animation").is_some() {
                self.movers_with_animation += 1;
            }
            self.movers.insert(id, MoverRuntime::new());
            let default_local = self
                .model
                .local_transform(id)
                .unwrap_or(Transform::IDENTITY);
            self.mover_envelopes.insert(
                id,
                MoverEnvelope {
                    default_local,
                    clips: Vec::new(),
                    default_clip: None,
                },
            );
        }
        // T09-018 (`docs/re/mechanism-classes-spawners.md`): collect every spawned `SSpawnerEntity`
        // into its own setup, ready for a script's `SpawnSimple` (`Self::trigger_spawner_simple`,
        // T09-072's own entry point). The spawnee template is the raw record `en_henOwner` ("120")
        // points at — looked up by id in `records` directly (module docs on
        // `Self::spawn_copy`), not through the generic `PropertyType::Entity`
        // machinery: it is a full record to copy, not a scalar.
        let spawner_class = self.classes.spawner;
        for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
            let Some(id) = id else { continue };
            let is_spawner = self
                .model
                .world()
                .class_of(id)
                .is_ok_and(|c| registry.is_a(c, spawner_class));
            if !is_spawner {
                continue;
            }
            let Some(RecordValue::Ref(Some(owner_id))) =
                record.find(&MemberKey::named("SSpawnerEntity", "120"))
            else {
                continue;
            };
            let Some(template) = records.iter().find(|r| r.id == *owner_id) else {
                continue;
            };
            // Where the copies appear: a retail spawner has no property record and so no
            // placement of its own (`ss2_sim::wld_records`), and its `en_qvSpawnOrigin` (`.51`) is
            // the zero placement in every stored spawner: the run-time origin is set when it
            // spawns. The placed template (`en_henOwner`) is where the level's author put the
            // spawnee, so its world placement is the origin here (a spawner record that does carry
            // a placement keeps its own). Without this every spawnee appeared at the world's
            // origin (`ss2-app --demo-compare`: all spawned enemies at (0, 0, 0)); with it, the
            // shipped `Demo_0001`'s helicopter, jetpack and rocket turret appear within 0.2 units
            // of where the original's server put them.
            let template_entity = report
                .entities
                .iter()
                .find(|(oid, _)| oid == owner_id)
                .and_then(|&(_, e)| e);
            let origin = if record.placement.is_some() {
                Some(id)
            } else {
                template_entity
            };
            let transform = origin
                .and_then(|e| self.model.world_transform(e).ok())
                .unwrap_or(Transform::IDENTITY);
            let position = Vec3::new(
                transform.translation[0],
                transform.translation[1],
                transform.translation[2],
            );
            self.spawner_setups.insert(
                id,
                SpawnerSetup {
                    entity: id,
                    position,
                    rotation: transform.rotation,
                    ct_group: self.property_i32(id, "ct_group"),
                    ct_total: self.property_i32(id, "ct_total"),
                    delay_initial: self.property_f32(id, "delay_initial"),
                    delay_single: self.property_f32(id, "delay_single"),
                    delay_group: self.property_f32(id, "delay_group"),
                    delay_death: self.property_f32(id, "delay_death"),
                    limit_type: self.property_i32(id, "limit_type"),
                    template: std::sync::Arc::new(template.clone()),
                    extras: std::sync::Arc::new(self.build_spawn_extras(record, template, records)),
                    tweaks: crate::spawner_tweaks::SpawnerTweakEffects::default(),
                },
            );
        }
        // The chapter chain: the first chapter and each chapter's next (`chapters` module docs).
        self.collect_chapters(records, &report);
        // T09-084: the live placed props (crates, barrels) get health, damage and a death spawner.
        self.register_props(records, &report);
        // T09-075: the puppets' death spawners (needs the spawner setups just collected).
        self.collect_death_spawners(records, &report);
        self.collect_level_flow(records, &report);
        self.collect_scenery(records, &report);
        self.collect_placed_deaths();
        self.collect_macro_anims(records, &report);
        self.collect_posed_hulls(records, &report);
        self.collect_barriers(records, &report);
        // T07-059: which static placements a mover carries, with their rest placement.
        self.collect_mover_children(records, &report);
        report
    }

    /// [`Self::spawn_records`] from a level's raw `.wld` bytes.
    ///
    /// # Errors
    /// The bytes could not be read into records ([`GameplayError::Record`]).
    pub fn spawn_level(&mut self, wld_bytes: &[u8]) -> Result<SpawnReport, GameplayError> {
        // Decoded once for every pass below that reads the file's objects (T07-091).
        let parsed =
            ss2_sim::wld_records::ParsedWld::parse(wld_bytes).map_err(GameplayError::Record)?;
        self.spawn_level_in(&parsed)
    }

    /// [`Self::spawn_level`] of a world already decoded (T02-045).
    ///
    /// # Errors
    /// The world could not be read into records ([`GameplayError::Record`]).
    pub fn spawn_level_in(
        &mut self,
        wld: &ss2_sim::wld_records::ParsedWld<'_>,
    ) -> Result<SpawnReport, GameplayError> {
        let records = ss2_sim::wld_records::world_records_in(wld).map_err(GameplayError::Record)?;
        self.level_mark = mark_of(&records);
        // T09-075: the formations, launchers and multi-spawner template lists the spawners point at.
        if let Ok(objects) = ss2_sim::wld_records::spawner_objects_in(wld) {
            self.set_spawner_objects(objects);
        }
        // T09-162: the riders the level places its puppets with.
        if let Ok(objects) = ss2_sim::wld_records::mount_objects_in(wld) {
            self.set_mount_objects(&objects);
        }
        // T09-229: what the joints hang on, for the props they tie.
        self.joint_hosts = ss2_sim::wld_records::joint_hosts_in(wld).unwrap_or_default();
        // T09-915: which of them are hinges, and how far they turn.
        self.joint_hinges = crate::joint_hinges::read(wld);
        let report = self.spawn_records(&records);
        // T06-005: the level's music records.
        self.collect_music(&records, &report);
        // T09-046: the level's path markers and tactics (their movers are objects of the file).
        self.collect_patrol_data(Some(wld), &records, &report);
        self.collect_boss_data(wld, &records, &report);
        // T09-080: the cameras' own animation sets, from the same bytes.
        self.collect_camera_anims(wld, &records, &report);
        // T09-108: and the clips of the static models stored in the world itself.
        self.collect_embedded_anims(&records, &report, |object| {
            ss2_format_mdl::Model::from_object(&wld.container, &wld.decoded, object)
                .ok()
                .map(|m| m.anim_sets)
        });
        // T09-154: the hulls of the prop models stored in the world itself.
        self.collect_in_world_mechanisms(&records, wld);
        // T09-081: the barrier fields' collision meshes, from the same bytes.
        self.attach_barrier_geometry(Some(wld));
        // T09-142: the killers' volumes and the freezing zones.
        self.collect_hazards(Some(wld), &records, &report);
        // T09-166: the bouncers' volumes and directions.
        self.collect_bouncers(Some(wld), &records, &report);
        // T09-346: the force fields' volumes and pushes.
        self.collect_force_fields(Some(wld), &records, &report);
        // T09-020d: the diamond hands, their chain and where their parts stand.
        self.collect_diamonds(Some(wld), &records, &report);
        // T09-255: the camera shakers.
        self.collect_shakers(&records, &report);
        // T09-070: the level's macro entities and programs, booted on the first think.
        self.load_macros(wld, &report);
        // T07-057: every mover's own envelope (module docs, `crate::mechanisms`), resolved from
        // the same bytes. `ss2_sim::wld_records::mover_anim_sets` is keyed by the mover's own
        // entity id (`Record::id`), the same id `records`/`report.entities` share order with —
        // never an error for a mover whose own chain does not resolve (module docs on
        // `MoverEnvelope::anim`), only for bytes `world_records` would already have refused.
        if let Ok(anim_sets) = ss2_sim::wld_records::mover_anim_sets_in(wld) {
            for (record, &(_, id)) in records.iter().zip(report.entities.iter()) {
                let (Some(id), Some(set)) = (id, anim_sets.get(&record.id)) else {
                    continue;
                };
                self.set_mover_clips(id, set.animations.clone());
            }
        }
        Ok(report)
    }

    /// How many placed puppets were not made live at load because a spawner owns them as its
    /// template (`is_dormant_template`; `docs/re/brain-assignment.md` section 1).
    #[must_use]
    pub const fn dormant_puppet_templates(&self) -> usize {
        self.dormant_puppet_templates
    }

    /// A counter that changes whenever a puppet joins the live roster (a spawn) or leaves it (a
    /// death): a renderer that caches one draw per puppet rebuilds when this changes. The count of
    /// living puppets alone is not enough: a death and a spawn in the same frame leave it
    /// unchanged while the roster is different.
    #[must_use]
    pub const fn roster_serial(&self) -> u64 {
        self.roster_serial
    }

    /// How many placed item pickups were not made live at load for the same reason.
    #[must_use]
    pub const fn dormant_item_templates(&self) -> usize {
        self.dormant_item_templates
    }

    /// How many placed props are spawner templates (36 in the retail data). No prop is simulated
    /// or drawn yet, so this only counts them: a future prop roster must skip these records, as
    /// the puppet and item rosters do.
    #[must_use]
    pub const fn dormant_prop_templates(&self) -> usize {
        self.dormant_prop_templates
    }

    /// What [`Self::damage_targets_mut`] lists after the puppets: the bodies that can still burst, the props, the
    /// scenery that breaks and the diamond hands, in that order (T03-100: for what asks about the puppets some other
    /// way and need not list them).
    pub(crate) fn damage_targets_but_puppets_mut(&mut self) -> Vec<&mut dyn DamageTarget> {
        self.corpses
            .iter_mut()
            .filter(|c| c.can_burst())
            .map(|c| c as &mut dyn DamageTarget)
            .chain(
                self.props
                    .values_mut()
                    .filter(|p| p.present())
                    .map(|p| p as &mut dyn DamageTarget),
            )
            .chain(
                self.scenery
                    .roster
                    .values_mut()
                    .filter(|s| !s.gone() && !self.flow.hidden.contains(&s.entity))
                    .map(|s| s as &mut dyn DamageTarget),
            )
            .chain(
                self.diamonds
                    .chain
                    .hands
                    .values_mut()
                    .filter(|h| !h.hulls.is_empty())
                    .map(|h| h as &mut dyn DamageTarget),
            )
            .collect()
    }

    /// Every living puppet, as mutable [`DamageTarget`]s — for
    /// [`crate::weapon_fire::fire_weapon`] and [`crate::projectile::apply_explosion`] (module
    /// docs on why this is a side roster, not the entity model's own properties).
    ///
    /// `damage_targets_but_puppets_mut` is the same list without the puppets, in the same order.
    pub fn damage_targets_mut(&mut self) -> Vec<&mut dyn DamageTarget> {
        // T09-162: a ride with a player in it is reached through the player.
        let ridden = self.player_ridden();
        self.puppets
            .values_mut()
            .filter(|p| p.present() && !ridden.contains(&p.entity))
            .map(|p| p as &mut dyn DamageTarget)
            // T09-303: a hit on a body that can still burst.
            .chain(
                self.corpses
                    .iter_mut()
                    .filter(|c| c.can_burst())
                    .map(|c| c as &mut dyn DamageTarget),
            )
            // T09-084: the props take damage too.
            .chain(
                self.props
                    .values_mut()
                    .filter(|p| p.present())
                    .map(|p| p as &mut dyn DamageTarget),
            )
            // T09-163: and the scenery that breaks.
            .chain(
                self.scenery
                    .roster
                    .values_mut()
                    .filter(|s| !s.gone() && !self.flow.hidden.contains(&s.entity))
                    .map(|s| s as &mut dyn DamageTarget),
            )
            // T09-020d: and the diamond hands.
            .chain(
                self.diamonds
                    .chain
                    .hands
                    .values_mut()
                    .filter(|h| !h.hulls.is_empty())
                    .map(|h| h as &mut dyn DamageTarget),
            )
            .collect()
    }

    /// Every living puppet, as read-only [`DamageTarget`]s (for
    /// [`crate::projectile::ProjectileWorld::step`]'s own homing/collider lookup, which only
    /// reads).
    #[must_use]
    pub fn damage_target_refs(&self) -> Vec<&dyn DamageTarget> {
        let ridden = self.player_ridden();
        self.puppets
            .values()
            .filter(|p| p.present() && !ridden.contains(&p.entity))
            .map(|p| p as &dyn DamageTarget)
            .chain(
                self.props
                    .values()
                    .filter(|p| p.present())
                    .map(|p| p as &dyn DamageTarget),
            )
            .chain(
                self.scenery
                    .roster
                    .values()
                    .filter(|s| !s.gone() && !self.flow.hidden.contains(&s.entity))
                    .map(|s| s as &dyn DamageTarget),
            )
            .chain(
                self.corpses
                    .iter()
                    .filter(|c| c.can_burst())
                    .map(|c| c as &dyn DamageTarget),
            )
            .chain(self.diamond_targets())
            .collect()
    }

    /// How many enemies (evil puppets, as [`Self::kills_total`] counts) the last
    /// [`Self::sync_deaths`] buried, whatever killed them (T09-941).
    #[must_use]
    pub fn enemies_just_died(&self) -> u32 {
        self.enemies_just_died
    }

    /// Destroy (deferred, module docs) every puppet whose health has reached zero, and flush the
    /// entity model so the destroy actually happens now. Returns how many entities were removed
    /// (the puppet and any children it had). **Gameplay death stays immediate** (roadmap T09-004:
    /// the puppet leaves the AI/damage rosters this same call, exactly as before this task) —
    /// only its *draw* lingers, as the [`Corpse`] this pushes onto [`Self::corpses`] just before
    /// destroying it (module docs on [`CORPSE_CLEANUP_SECONDS`]).
    pub fn sync_deaths(&mut self) -> usize {
        // T08-152: on a co-op replica the host alone decides who lives. A hit of its own that brought a copy to zero
        // (a predicted shot) is not a death: settling it took the copy out for good, while the host's enemy went on
        // shooting, and was invisible there.
        self.replica_undo_local_deaths();
        self.replica_drop_local_breaks();
        self.note_deaths();
        // T09-084: the props the last hits broke (their death spawners fire here, so the
        // spawnee exists before the colliders are rebuilt).
        let broken = self.process_prop_breaks() + self.process_static_breaks();
        let dead: Vec<EntityId> = self
            .puppets
            .iter()
            .filter(|(_, p)| !p.alive)
            .map(|(&id, _)| id)
            .collect();
        let enemies = dead
            .iter()
            .filter(|&id| self.puppets[id].alignment == Alignment::Evil);
        self.enemies_just_died = enemies.count() as u32;
        // T09-855: while the dead are still on the roster, so their spawners hear of it.
        self.lose_dead_spawn_sources();
        for id in &dead {
            // T09-855: dying leaves the patrol state, which wakes the script that ordered it.
            if let Some(p) = self.puppets.get_mut(id) {
                p.patrol.stop_patrol();
                if p.patrol.take_latent_end() {
                    self.dead_patrol_ends.push(*id);
                }
            }
            // T09-075: a puppet with a death spawner fires it where it died.
            if self.death_spawners.contains_key(id)
                && let Some(p) = self.puppets.get(id)
            {
                let at = crate::spawn_shapes::Placement {
                    rotation: Quat::from_mat4(&p.model_transform),
                    position: p.position,
                };
                self.fire_death_spawner(*id, at);
            }
            // T09-027b: the scripts waiting for this puppet's death (`DoDying`'s `Died`).
            self.raise_spawner_event("Died", *id);
            // T09-772: scripts wait for a turret's `Destroyed` (stand-in: at its death).
            if self.is_turret_character(*id) {
                self.raise_spawner_event("Destroyed", *id);
            }
            // T09-074: credit this death back to whatever spawner made it, if any
            // (`Self::credit_spawnee_death` module docs) — before the corpse/destroy bookkeeping
            // below, which does not touch `spawned_by`.
            self.credit_spawnee_death(*id);
            // T06-030: the cry of a death that leaves a body (an exploding one sounds with its
            // burst, `CombatFx::Death`).
            self.note_death_sound(*id);
            // T09-190: a puppet that explodes leaves no body (`DoExplode` destroys it); any
            // other falls, lies and sinks.
            let mut body_clip = None;
            if let Some(p) = self.puppets.get(id)
                && !p.explodes()
            {
                // T09-066: one that dies as it lies knocked out goes on lying.
                let down = p.lying();
                let clip = down.map_or_else(
                    || death_clip_of(p, &self.anims.puppet_clips),
                    |d| Some(d.clip()),
                );
                body_clip = Some(clip.as_ref().map(|(name, _)| name.clone()));
                let config = p.corpse;
                let steady = config.steady.unwrap_or(CORPSE_STEADY_SECONDS);
                let sink_delay = config.delay.unwrap_or(CORPSE_SINK_DELAY_SECONDS);
                let sink_seconds = config.period.unwrap_or(CORPSE_SINK_SECONDS);
                let lifetime = clip.as_ref().map_or(0.0, |(_, seconds)| *seconds)
                    + steady
                    + sink_delay
                    + sink_seconds;
                self.corpses.push(Corpse {
                    entity: *id,
                    position: p.position,
                    model_transform: p.model_transform,
                    stretch: p.puppet_stretch(),
                    params_path: p.model_params().map(str::to_owned),
                    clip: clip.map(|(name, _)| name),
                    sink_depth: (p.hull.top - p.hull.bottom) * 0.5,
                    diagonal: Vec3::new(
                        p.hull.radius * 2.0,
                        p.hull.top - p.hull.bottom,
                        p.hull.radius * 2.0,
                    )
                    .length(),
                    sink_seconds,
                    sink_delay,
                    effect_size: config.effect_size,
                    // A configuration of its own brings its own effect, and the one file that has
                    // one names none.
                    effect: !config.own_config,
                    lifetime,
                    remaining: lifetime - down.map_or(0.0, knock_out::KnockedOut::age),
                    drift: Vec3::ZERO,
                    fall: match down {
                        Some(down) => down.killed(p),
                        None => corpse_fall::CorpseFall::of(p),
                    },
                    rest: None,
                    body: p.death.map(|death| corpse_body::CorpseBody {
                        entity: *id,
                        target_id: p.target_id,
                        collider_id: p.collider_id,
                        volumes: corpse_body::corpse_volumes(p),
                        death,
                        accumulated: p.accumulated_damage,
                        burst: false,
                    }),
                });
            }
            // T09-215: what it held stays on the body until its death clip throws it off.
            if let Some(clip) = body_clip {
                self.tools_on_death(*id, clip.as_deref());
            } else {
                self.tools_on_explode(*id);
            }
            let _ = self.model.destroy(*id);
        }
        let gone = self.model.flush_destroyed();
        if !dead.is_empty() {
            self.roster_serial += 1;
        }
        self.note_wrecks();
        self.puppets.retain(|_, p| p.alive);
        gone + broken
    }

    /// Look at the puppets that died since the last call: one whose death record explodes and
    /// whose accumulated damage reaches its threshold leaves a [`PuppetExplosion`] behind
    /// (`DoDying`'s test, `docs/re/puppet-record-members.md` section 5.1). Each death is looked
    /// at once. [`Self::sync_deaths`] calls this first, so no death is lost.
    fn note_deaths(&mut self) {
        // T09-303: the corpses a hit burst.
        self.burst_corpses();
        let mut dying = Vec::new();
        for puppet in self.puppets.values_mut() {
            if puppet.alive || puppet.death_noted {
                continue;
            }
            puppet.death_noted = true;
            // T09-320: `OnShouldDie` of the brain is a threat sound about the dying puppet.
            dying.push(crate::foe::Candidate {
                foe: crate::foe::Foe::Puppet(puppet.entity),
                eye: puppet.eye_point(crate::ai::AiProfile::default().eye_height),
                position: puppet.position,
                alignment: puppet.alignment,
                kind: puppet.kind.clone(),
            });
            if let Some(explosion) = puppet.death
                && puppet.explodes()
            {
                fx_glue::note_death_burst(&mut self.death_bursts, puppet);
                if self.death_velocities.len() >= crate::combat_fx::MAX_QUEUED {
                    self.death_velocities.pop_front();
                }
                self.death_velocities
                    .push_back((puppet.entity, puppet.velocity));
                self.pending_explosions.push(PuppetExplosion {
                    entity: puppet.entity,
                    dealer: puppet.target_id,
                    by_thing: false,
                    collider: puppet.collider_id,
                    position: puppet.position,
                    explosion,
                });
            }
        }
        for candidate in dying {
            self.emit_death(candidate);
        }
    }

    /// The death explosions to apply now (module docs on [`PuppetExplosion`]), oldest first.
    pub fn take_death_explosions(&mut self) -> Vec<PuppetExplosion> {
        self.note_deaths();
        std::mem::take(&mut self.pending_explosions)
    }

    /// Every corpse still drawn (module docs on [`Corpse`]), for `ss2-app` to draw alongside
    /// [`Self::alive_puppets`] — falling back to nothing (not a debug box: module docs' own scope
    /// cut) for one whose model it cannot resolve or load.
    pub fn corpses(&self) -> impl Iterator<Item = &Corpse> + '_ {
        self.corpses.iter()
    }

    /// Age every corpse's own [`CORPSE_CLEANUP_SECONDS`] budget by `dt` seconds and drop the ones
    /// that reach zero (module docs on [`Corpse`]): the app's own per-frame clock, deliberately
    /// **not** `ai_time` ([`Self::think_ai`]'s own clock, which stops advancing the moment the
    /// last puppet dies, module docs on [`Self::corpses`]) — call this every frame regardless of
    /// whether any puppet is still alive, so the last corpse is cleaned up too. Returns how many
    /// were dropped. Does nothing for a non-finite or non-positive `dt`.
    pub fn tick_corpses(&mut self, dt: f32) -> usize {
        if !dt.is_finite() || dt <= 0.0 {
            return 0;
        }
        let before = self.corpses.len();
        // T09-395: a field in the level carries the bodies that lie in it.
        self.apply_force_fields_to_corpses(dt);
        fx_glue::note_corpse_sinks(&mut self.corpse_sinks, &self.corpses, dt);
        for corpse in &mut self.corpses {
            // T09-585: a body does not start to sink before it has landed.
            let landing = corpse.fall.as_ref().is_some_and(|f| f.airborne());
            let sinks_at = corpse.sink_seconds + corpse.sink_delay;
            corpse.remaining = if landing && corpse.remaining > sinks_at {
                (corpse.remaining - dt).max(sinks_at)
            } else {
                corpse.remaining - dt
            };
        }
        self.corpses.retain(|c| c.remaining > 0.0);
        before - self.corpses.len()
    }

    /// Every living puppet's own hit volumes ([`PuppetRuntime::hit_volumes`]: the hulls of its
    /// mechanism at its stretch), for `QueryWorld::set_dynamic` so a hitscan ray or a projectile's shape-cast
    /// can actually touch one, with the props', doors' and movers' colliders.
    #[must_use]
    pub fn colliders(&self) -> Vec<DynamicCollider> {
        let mut all = self.loose_colliders();
        all.reserve(self.mover_part_boxes());
        for part in self.part_assemblies() {
            self.push_part_boxes(&part, &mut all);
        }
        all
    }

    /// Give `world` all of [`Self::colliders`] as its moving colliders. The boxes of the lifts and of the scenery
    /// that is set apart, thousands in some levels, are placed only for what has moved since `world` got them
    /// (T07-101).
    pub fn place_colliders(&self, world: &mut QueryWorld) {
        world.moving_mut().set_loose(self.loose_colliders());
        self.place_parts(world.moving_mut());
    }

    /// Give `moving` the parts set apart, and leave its loose colliders.
    pub(crate) fn place_parts(&self, moving: &mut Moving) {
        moving.set_assemblies(self.part_roster(), self.part_assemblies(), |part, all| {
            self.push_part_boxes(part, all);
        });
    }

    /// Of the `loose` colliders and the parts set apart those alone whose id is among `wanted`, in a world of their own;
    /// what `placed` holds already is not placed again. `others` are added.
    pub(crate) fn world_of(
        &self,
        wanted: &BTreeSet<ColliderId>,
        placed: &QueryWorld,
        mut loose: Vec<DynamicCollider>,
        others: impl Iterator<Item = DynamicCollider>,
    ) -> QueryWorld {
        let mut world = QueryWorld::new();
        loose.retain(|c| wanted.contains(&c.id));
        loose.extend(others);
        let moving = world.moving_mut();
        *moving = placed.moving().assemblies();
        moving.set_loose(loose);
        let parts = self
            .part_assemblies()
            .filter(|part| part.id.is_some_and(|id| wanted.contains(&id)));
        moving.set_assemblies(self.part_roster(), parts, |part, all| {
            self.push_part_boxes(part, all);
        });
        world
    }

    /// All of [`Self::colliders`] but the bodies ([`Self::body_colliders`]) among `bodies`, in a world of their own; what
    /// `placed` holds already is not placed again.
    pub(crate) fn world_without(
        &self,
        bodies: &BTreeSet<ColliderId>,
        placed: &QueryWorld,
    ) -> QueryWorld {
        let mut loose = self.body_colliders();
        loose.retain(|c| !bodies.contains(&c.id));
        loose.extend(self.mechanism_colliders());
        let mut world = QueryWorld::new();
        *world.moving_mut() = placed.moving().assemblies();
        world.moving_mut().set_loose(loose);
        world
    }

    /// Those of [`Self::loose_colliders`] that are a body of their own: the characters and the props.
    pub(crate) fn body_colliders(&self) -> Vec<DynamicCollider> {
        let mut all = Vec::with_capacity(self.puppets.len() * PUPPET_HULLS + self.props.len() * 2);
        self.push_character_colliders(&mut all);
        all.extend(self.prop_colliders());
        all.extend(self.diamond_colliders());
        all
    }

    /// The others of [`Self::loose_colliders`]: the doors and what a mover carries.
    pub(crate) fn mechanism_colliders(&self) -> Vec<DynamicCollider> {
        let mut all: Vec<_> = self.door_colliders().collect();
        self.push_posed_part_colliders(&mut all);
        all
    }

    /// Those of [`Self::colliders`] that are not boxes of a part set apart ([`Self::part_assemblies`]).
    pub(crate) fn loose_colliders(&self) -> Vec<DynamicCollider> {
        // There are hundreds, gathered a few times a tick: the list is made as long as it gets at once.
        let room = self.puppets.len() * PUPPET_HULLS + self.props.len() * 2 + self.doors.len() * 2;
        let mut all = Vec::with_capacity(room);
        self.push_character_colliders(&mut all);
        // T09-084: the props' own boxes, below.
        all.extend(self.prop_colliders());
        // T07-012: a closed (or mid-swing) door's own hulls, module docs on
        // [`Self::door_colliders`] — the same `QueryWorld::set_dynamic` call a caller already
        // makes from this method clears a door's collision once it is fully open.
        all.extend(self.door_colliders());
        // T07-059: a mover's children, at their live placement (module `mover_parts`): the doors among them.
        self.push_posed_part_colliders(&mut all);
        // T09-020d: the diamond hands' hulls.
        all.extend(self.diamond_colliders());
        all
    }

    /// The colliders of the characters a shot may meet: those of [`Self::loose_colliders`] that are on the puppet layer,
    /// which only the living puppets and the bodies that can still burst are, in the same order (T08-146: an enemy's shot
    /// asked for all of them and threw the rest away).
    pub(crate) fn character_colliders(&self) -> Vec<DynamicCollider> {
        let mut all = Vec::with_capacity(self.puppets.len() * 2);
        self.push_character_colliders(&mut all);
        all
    }

    /// The living puppets' own hit volumes (not those of a puppet a player rides), then the bodies that can still burst.
    fn push_character_colliders(&self, all: &mut Vec<DynamicCollider>) {
        let ridden = self.player_ridden();
        // One list of volumes for all the puppets.
        let mut volumes = Vec::new();
        for p in self.puppets.values() {
            if !p.present() || ridden.contains(&p.entity) {
                continue;
            }
            p.hit_volumes_into(&mut volumes);
            all.extend(volumes.drain(..).map(|(position, shape)| DynamicCollider {
                id: p.collider_id,
                layers: crate::hull::PUPPET_LAYER,
                shape,
                position,
                material: PhysMaterialId::default(),
            }));
        }
        // T09-303: the bodies that can still burst.
        all.extend(self.corpse_colliders());
    }

    /// How many puppets are currently alive.
    #[must_use]
    pub fn puppet_count(&self) -> usize {
        self.puppets.values().filter(|p| p.present()).count()
    }

    /// Every living puppet's own world position (for drawing: `crate::debug_viz::draw_puppets`).
    pub fn puppet_positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.puppets
            .values()
            .filter(|p| p.present())
            .map(|p| p.position)
    }

    /// Every living puppet (T09-040): position, world transform and `.ep` path, for `ss2-app` to
    /// resolve and draw a real model with (it has the VFS and the GPU this crate does not),
    /// falling back to `crate::debug_viz::draw_puppets`'s debug box for any it could not resolve
    /// or load.
    pub fn alive_puppets(&self) -> impl Iterator<Item = &PuppetRuntime> + '_ {
        self.puppets.values().filter(|p| p.present())
    }

    /// The living puppet placed by the level record `record` (its id in the world file), if it
    /// is one and is still alive.
    #[must_use]
    pub fn puppet_of_record(&self, record: u32) -> Option<&PuppetRuntime> {
        self.puppet(*self.record_entities.get(&record)?)
    }

    /// The puppet spawned from record/entity `id`, if it is still alive.
    #[must_use]
    pub fn puppet(&self, id: EntityId) -> Option<&PuppetRuntime> {
        self.puppets.get(&id).filter(|p| p.present())
    }

    /// Where the voice of the puppet `id` is and whether it lives (T09-258): hidden ones and bodies too, `None` for one
    /// that is gone.
    #[must_use]
    pub fn puppet_voice_place(&self, id: EntityId) -> Option<(Vec3, bool)> {
        self.puppets.get(&id).map(|p| (p.position, p.alive))
    }

    /// The same puppet, mutably (e.g. to set [`PuppetRuntime::attack`] directly, without going
    /// through [`GameplayWorld::resolve_enemy_attacks`]'s own `.ep` read — a caller with its own
    /// source of per-enemy numbers, or a test).
    #[must_use]
    pub fn puppet_mut(&mut self, id: EntityId) -> Option<&mut PuppetRuntime> {
        self.puppets.get_mut(&id).filter(|p| p.present())
    }

    /// Every `CChapterInfoEntity` spawned so far (T09-006), in spawn order.
    #[must_use]
    pub fn player_starts(&self) -> &[PlayerStartInfo] {
        &self.player_starts
    }

    /// The chapter info nearest to `position` (straight-line distance), if any were spawned.
    /// [`crate::play::PlaySession::respawn`] uses this to find the start health/armour a respawn
    /// at the level's own start point should grant (`docs/re/player-rules.md`: "chapter info
    /// entities are the respawn points").
    #[must_use]
    pub fn nearest_player_start(&self, position: Vec3) -> Option<&PlayerStartInfo> {
        self.player_starts.iter().min_by(|a, b| {
            let da = (a.position - position).length_squared();
            let db = (b.position - position).length_squared();
            da.total_cmp(&db)
        })
    }

    // ---- T09-021: trigger areas and the gameplay event system ---------------------------------
    // `crate::triggers` module docs: design, scope, the once/multi and activator-filter rules.

    /// One tick of the trigger/event system (`crate::triggers::TriggerRouter::think`): tests
    /// every normal-mode trigger area's entry against the hull of a player whose feet are at
    /// `player_position` ([`crate::player_hull`], crouched as [`Self::set_player_hull`] last
    /// said) — tagged with
    /// [`player_entity_id`]`(0)` as its own activator, T09-071, regardless of whether a caller
    /// ever called [`Self::sync_player`] — and every live puppet's own position (a puppet never
    /// activates a `players_only` area, module docs on `crate::triggers`), then delivers whatever
    /// is due (including any earlier [`Self::send_event_after`]), classifying each delivered
    /// [`GameEvent::Trigger`]'s target by class name into
    /// [`Self::trigger_unsupported_targets`] and each [`GameEvent::Named`] by its own name into
    /// [`Self::named_event_counts`]. T09-070: the first call is the chapter boot of the level's
    /// macro scripts ([`Self::boot_macros`]); every call then hands each named event to them and
    /// advances them by `dt` (`crate::macros` module docs), settling the events they send within
    /// the same call. Returns how many areas newly activated this call. Does nothing for a
    /// non-finite or negative `dt`.
    pub fn think_triggers(&mut self, dt: f32, player_position: Vec3) -> usize {
        if !dt.is_finite() || dt < 0.0 {
            return 0;
        }
        // T09-070: the chapter boot runs every macro entity once, before the first trigger test.
        let booted = self.macros.booted();
        self.boot_macros();
        self.step_shakes(dt);
        self.flush_damage_reports();
        self.step_timer(dt);
        // T09-020g: a player born since the last tick is told once the scripts run.
        if booted {
            self.announce_born_player();
        }
        self.step_diamonds(dt);
        let player = player_entity_id(0);
        let crouched = self.player_crouched(player);
        // The dead do not stand in an area: a body is of the category `corpse`, which no detector
        // meets (T08-055 in a team, T09-867 a lone player's).
        let host_dead = self.players.get(&player).is_some_and(|p| !p.alive);
        let mut touchers = Vec::new();
        // T09-855: with no record of slot 0 among others (a dedicated server) there is nobody
        // there to stand in an area.
        let no_host = !self.players.is_empty() && !self.players.contains_key(&player);
        if !host_dead && !no_host {
            touchers.push(Toucher::player(
                player,
                &PlayerHull::posed(player_position, crouched),
            ));
        }
        // T08-035: the other players of a team touch the areas as well.
        for (&id, record) in &self.players {
            if id != player && record.alive {
                let hull = PlayerHull::posed(record.position, self.player_crouched(id));
                touchers.push(Toucher::player(id, &hull));
            }
        }
        // T09-948: what a player passed since the last tick is touched too, but not what lies
        // between the two ends of a teleport.
        let now = touchers.iter().map(|t| (t.entity, t.axis.0)).collect();
        let before = std::mem::replace(&mut self.trodden, now);
        for toucher in &mut touchers {
            let came = before.get(&toucher.entity).map(|at| toucher.axis.0 - *at);
            toucher.came = came
                .filter(|way| way.length() <= MAX_TRACKED_SPEED * dt)
                .unwrap_or_default();
        }
        touchers.extend(
            self.puppets
                .values()
                .filter(|p| p.present())
                .map(|p| Toucher::puppet(p.entity, &p.hull, p.position)),
        );
        self.carry_trigger_areas();
        let report = self.triggers.think(dt, TRIGGER_TICK_HZ, &touchers);
        self.classify_delivered(&report.delivered);
        self.props_touch_detectors();
        self.drop_if_dead();
        if booted && !self.replica_mode {
            self.count_players_for_the_scripts();
        }
        self.think_macros(dt);
        self.forget_born_player();
        report.newly_activated
    }

    // ---- T09-071: the player as a script-visible entity ---------------------------------------
    // module docs above `PlayerRecord`: `GetClosestPlayer`/`GetAllPlayersInRange`/`GetCharacters`/
    // `IsInside`/`GetLastActivator` all read these.

    /// Keep `slot`'s player record fresh (T09-071): called once a tick by
    /// [`crate::play::PlaySession::update`], before [`Self::think_triggers`] (which, for slot 0,
    /// also needs `position` to test the level's own trigger areas — passed to it separately
    /// today, module docs there). Returns the player's own [`EntityId`] ([`player_entity_id`]).
    pub fn sync_player(&mut self, slot: u32, position: Vec3, alive: bool, health: f32) -> EntityId {
        let id = player_entity_id(slot);
        let before = self.players.insert(
            id,
            PlayerRecord {
                position,
                alive,
                health,
            },
        );
        // A replica runs no scripts, so nothing drains its events.
        if let Some(before) = before.filter(|_| !self.replica_mode) {
            // T09-772: a player is a puppet to the scripts: its first hurt after
            // `ReportDamage` is `Damaged`, and its death `Died`.
            if health < before.health && self.player_reports.remove(&id) {
                self.send_player_event("Damaged", id);
            }
            if before.alive && !alive {
                self.send_player_event("Died", id);
            }
        }
        id
    }

    /// Whether `id` is a turret character (`STurretCharacterEntity`).
    fn is_turret_character(&self, id: EntityId) -> bool {
        self.model
            .world()
            .class_of(id)
            .ok()
            .and_then(|c| self.model.world().registry().class_name(c))
            .is_some_and(|n| n.ends_with("TurretCharacterEntity"))
    }

    /// Queue `name` on player `id` for the next round of script events.
    fn send_player_event(&mut self, name: &str, id: EntityId) {
        self.triggers.send_after(
            crate::triggers::GameEvent::Named {
                name: name.into(),
                object: Some(id),
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
    }

    /// Forget `slot`'s player (T08-035: it left the session): its record, hull and seat on a ride.
    pub fn remove_player(&mut self, slot: u32) {
        // T09-855: what he carried stays in the world, for another to take.
        self.empty_hands(slot);
        let id = player_entity_id(slot);
        let _ = self.leave_ride(id);
        self.forget_owed_birth(slot);
        self.players.remove(&id);
        self.player_hulls.remove(&id);
    }

    /// What the player of `slot` took and others still can is there again for that seat: it is
    /// another player's now (T09-855). A Serious Bomb that the rules hide stays hidden.
    pub(crate) fn forget_takes(&mut self, slot: u32) {
        let bit = items::seat_bit(slot);
        let no_bombs = self.pickup_rules.is_some_and(|r| r.disable_serious_bombs);
        for item in self.items.values_mut() {
            if item.taken & bit != 0 && !(no_bombs && item.effect.is_serious_bomb()) {
                item.taken &= !bit;
                self.items_revision += 1;
            }
        }
    }

    /// Where `slot`'s hull really is this tick and whether it is crouched, from
    /// [`crate::play::PlaySession::update`]: what keeps the puppets out of the player
    /// ([`Self::think_ai`]), and the posture of the player's touches.
    pub fn set_player_hull(&mut self, slot: u32, hull: PlayerHull) {
        self.player_hulls.insert(player_entity_id(slot), hull);
    }

    /// `id`'s hull as scripts and triggers test it: standing on the player record's position
    /// ([`Self::sync_player`]), in the posture [`Self::set_player_hull`] last gave. `None` for
    /// anything but a tracked player.
    #[must_use]
    pub fn player_hull(&self, id: EntityId) -> Option<PlayerHull> {
        let record = self.players.get(&id)?;
        Some(PlayerHull::posed(record.position, self.player_crouched(id)))
    }

    fn player_crouched(&self, id: EntityId) -> bool {
        self.player_hulls
            .get(&id)
            .is_some_and(|h| h.height < PLAYER_HULL_HEIGHT)
    }

    /// Every player this world currently tracks, by its own [`EntityId`] (T09-071; multiplayer-
    /// ready — single player only ever fills slot 0).
    pub fn players(&self) -> impl Iterator<Item = (EntityId, &PlayerRecord)> + '_ {
        self.players.iter().map(|(&id, p)| (id, p))
    }

    /// `id`'s own player record, if `id` is a currently-tracked player.
    #[must_use]
    pub fn player(&self, id: EntityId) -> Option<&PlayerRecord> {
        self.players.get(&id)
    }

    /// Whether `id` names a currently-tracked player (as opposed to a puppet or any other
    /// entity) — [`Self::characters`]'s and a caller's own quick test.
    #[must_use]
    pub fn is_player(&self, id: EntityId) -> bool {
        self.players.contains_key(&id)
    }

    /// `id`'s own world position, resolved across every entity kind this slice can place: a
    /// player ([`Self::players`]), a puppet (`Self::puppets`), a trigger area's own volume
    /// centre, or a recognised spawner's own placement — covering the "`this`"/"the spawner
    /// itself" bindings `GetClosestPlayer`/`GetAllPlayersInRange`/`GetCharacters`'s own
    /// `fromEntity` argument overwhelmingly resolves to in the campaign
    /// (`docs/re/spawner-spawn-side.md`'s own "closest player to the spawner"). `None` for any
    /// other class (a macro entity, a chapter info, …) — module docs on
    /// `WorldHost::call`'s own fallback to the world origin, matching
    /// `Sam2Game.dll`'s own default-vector behaviour for an unresolvable handle (read as a
    /// reference, not copied: `BRIEF_COMMON.md`).
    #[must_use]
    pub fn entity_position(&self, id: EntityId) -> Option<Vec3> {
        self.players
            .get(&id)
            .map(|p| p.position)
            .or_else(|| self.puppets.get(&id).map(|p| p.position))
            .or_else(|| self.triggers.area(id).map(|a| a.position))
            .or_else(|| self.spawner_setups.get(&id).map(|s| s.position))
            .or_else(|| self.locators.get(&id).map(|l| l.position))
            // T09-076: anything else the entity model holds (a static model, a dormant template,
            // a marker, ...) is where it was placed; an id the model no longer holds has no
            // placement (the original's null handle).
            .or_else(|| self.model_position(id))
    }

    /// `GetPlayer()` of the world info (T09-559): the player the game info holds. The original's call is
    /// for debugging only and says so; here it is the first player of the game (the lowest
    /// slot, which holds the highest [`EntityId`]), `None` with nobody in it.
    #[must_use]
    pub fn first_player(&self) -> Option<EntityId> {
        self.players.keys().next_back().copied()
    }

    /// `GetClosestPlayer(fromEntity, maxDistance)` (T09-071, `docs/re/level-logic-api.md`,
    /// `docs/re/players-session-classes.md` section 5.1 — read `CWorldInfoEntity::
    /// GetClosestPlayer`/`samGetClosestPlayer_Native` of `Sam2Game.dll` as a reference per
    /// `BRIEF_COMMON.md`, not copied): the player nearest to `from` whose distance is at most
    /// `max_distance` (a non-finite or negative `max_distance` is "unlimited", the original's own
    /// default when the script omits the argument); ties broken by ascending [`EntityId`] (the
    /// iteration order [`Self::players`] already gives — deterministic, not a reading). `None`
    /// when there is no tracked player within range at all.
    #[must_use]
    pub fn closest_player(&self, from: Vec3, max_distance: f32) -> Option<EntityId> {
        let max_distance = if max_distance.is_finite() && max_distance >= 0.0 {
            max_distance
        } else {
            f32::MAX
        };
        self.players
            .iter()
            .filter(|(_, p)| (p.position - from).length() <= max_distance)
            // T08-055: a living player before a dead one, then the nearest.
            .min_by(|(_, a), (_, b)| {
                (!a.alive).cmp(&!b.alive).then_with(|| {
                    (a.position - from)
                        .length_squared()
                        .total_cmp(&(b.position - from).length_squared())
                })
            })
            .map(|(&id, _)| id)
    }

    /// `GetAllPlayersInRange(fromEntity, maxDistance)` (T09-071, same reading as
    /// [`Self::closest_player`]): every tracked player within `max_distance` of `from` (same
    /// "unlimited" default), in ascending [`EntityId`] order (deterministic).
    #[must_use]
    pub fn players_in_range(&self, from: Vec3, max_distance: f32) -> Vec<EntityId> {
        let max_distance = if max_distance.is_finite() && max_distance >= 0.0 {
            max_distance
        } else {
            f32::MAX
        };
        self.players
            .iter()
            .filter(|(_, p)| (p.position - from).length() <= max_distance)
            .map(|(&id, _)| id)
            .collect()
    }

    /// Every living entity whose class is `class_name` or derives from it (`WorldInfo`'s
    /// `macGetAllEntitiesOfClass`, T09-552); none for a name the registry does not know.
    #[must_use]
    pub fn entities_of_class(&self, class_name: &str) -> Vec<EntityId> {
        let registry = self.model.world().registry();
        let Some(wanted) = registry.class_id(class_name) else {
            return Vec::new();
        };
        self.model
            .entities()
            .into_iter()
            .filter(|&id| {
                self.model
                    .world()
                    .class_of(id)
                    .ok()
                    .is_some_and(|actual| registry.is_a(actual, wanted))
            })
            .collect()
    }

    /// `GetCharacters(className, alignment, fromEntity, range)` (T09-071, `docs/re/
    /// level-logic-api.md`; read `CWorldInfoEntity::GetCharacters` of `Sam2Game.dll` as a
    /// reference, not copied): every player and puppet matching every filter given —
    /// `class_name` empty matches anything, non-empty matches a player only by
    /// `PLAYER_CLASS_NAMES` (exact, module docs there) and a puppet by real class derivation
    /// (`ClassRegistry::is_a`, so a superclass name still matches every subclass, same as the
    /// original's own `mdIsDerivedFrom`); `alignment` given filters to that
    /// [`Alignment`] exactly (a player is always [`Alignment::Good`], `crate::damage` module
    /// docs); `from` given (`(position, max_distance)`) filters to that radius. Players first,
    /// then puppets, each in ascending [`EntityId`] order (deterministic, not a reading — the
    /// original returns its own internal iteration order, which this slice does not reproduce).
    #[must_use]
    pub fn characters(
        &self,
        class_name: &str,
        alignment: Option<Alignment>,
        from: Option<(Vec3, f32)>,
    ) -> Vec<EntityId> {
        let in_range = |pos: Vec3| from.is_none_or(|(from, max)| (pos - from).length() <= max);
        let registry = self.model.world().registry();
        let wanted_puppet_class = if class_name.is_empty() {
            None
        } else {
            registry.class_id(class_name)
        };
        let mut out = Vec::new();
        for (&id, p) in &self.players {
            if !class_name.is_empty() && !PLAYER_CLASS_NAMES.contains(&class_name) {
                continue;
            }
            if alignment.is_some_and(|a| a != Alignment::Good) {
                continue;
            }
            if !in_range(p.position) {
                continue;
            }
            out.push(id);
        }
        for (&id, p) in &self.puppets {
            if !class_name.is_empty() {
                // A class, or else the character's name: its parameter file's.
                let matches = match wanted_puppet_class {
                    Some(wanted) => self
                        .model
                        .world()
                        .class_of(id)
                        .ok()
                        .is_some_and(|actual| registry.is_a(actual, wanted)),
                    None => p
                        .params_path
                        .as_deref()
                        .and_then(|path| path.rsplit(['/', '\\']).next())
                        .and_then(|file| file.split('.').next())
                        .is_some_and(|stem| stem.eq_ignore_ascii_case(class_name)),
                };
                if !matches {
                    continue;
                }
            }
            if alignment.is_some_and(|a| a != p.alignment) {
                continue;
            }
            if !in_range(p.position) {
                continue;
            }
            out.push(id);
        }
        out
    }

    fn classify_delivered(&mut self, delivered: &[GameEvent]) {
        for event in delivered {
            match event {
                // T07-012: a door's own detection-hull area targets itself (`spawn_records`), and
                // any other trigger area/script bound to a door or mover now actually acts on it
                // — `OnHullTouched`/`OnTrigger` (`crate::mechanisms` module docs) — instead of
                // only being counted as unsupported.
                GameEvent::Trigger { target, .. } if self.doors.contains_key(target) => {
                    self.door_touch(*target);
                }
                GameEvent::Trigger { target, .. } if self.movers.contains_key(target) => {
                    self.mover_on_trigger(*target);
                }
                // `CChapterInfoEntity::OnTrigger`: a detector area that targets a chapter
                // activates it (`chapters` module docs).
                GameEvent::Trigger { target, .. } if self.chapters.contains(*target) => {
                    self.activate_chapter(*target);
                }
                GameEvent::Trigger { target, .. } => {
                    let name = self
                        .model
                        .world()
                        .class_of(*target)
                        .ok()
                        .and_then(|c| self.model.world().registry().class_name(c))
                        .unwrap_or("<unknown>")
                        .to_string();
                    *self.trigger_unsupported_targets.entry(name).or_insert(0) += 1;
                }
                GameEvent::Named { name, object } => {
                    *self.named_event_counts.entry(name.clone()).or_insert(0) += 1;
                    if let Some(log) = &mut self.event_log {
                        log.push((name.clone(), *object));
                    }
                    self.deliver_macro_event(name, *object);
                }
            }
        }
    }

    // ---- T07-012: mechanisms (doors and animated movers) --------------------------------------
    // `crate::mechanisms` module docs: design, scope, what is simplified.

    /// An entity's name for diagnostics: its editor name, else the first level-script variable
    /// bound to it (spawners have no editor name of their own).
    #[must_use]
    pub fn entity_name(&self, id: EntityId) -> Option<&str> {
        self.names.get(&id).map(String::as_str)
    }

    /// Every spawned entity that has a name, in id order: how a tool or a test finds the places a
    /// level's scripts talk about.
    pub fn named_entities(&self) -> impl Iterator<Item = (EntityId, &str)> + '_ {
        self.names.iter().map(|(&id, n)| (id, n.as_str()))
    }

    /// Turn the named-event log on or off (off by default; turning it off drops what it held).
    pub fn set_event_log(&mut self, on: bool) {
        self.event_log = on.then(|| self.event_log.take().unwrap_or_default());
    }

    /// The named events delivered to the scripts since the last call (event name, the object it
    /// is on), oldest first; empty while the log is off ([`Self::set_event_log`]).
    pub fn take_event_log(&mut self) -> Vec<(String, Option<EntityId>)> {
        self.event_log
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// Every spawned door, by entity.
    pub fn doors(&self) -> impl Iterator<Item = (EntityId, &DoorRuntime)> + '_ {
        self.doors.iter().map(|(&id, d)| (id, d))
    }

    /// How many `SDoorEntity` placements were spawned.
    #[must_use]
    pub fn door_count(&self) -> usize {
        self.doors.len()
    }

    /// How many spawned doors had a non-empty `ep_idOpenAnim` (the data-gated "resolves its
    /// animation" count, module docs: by record property, not by actually loading a model).
    #[must_use]
    pub fn doors_with_open_anim(&self) -> usize {
        self.doors_with_open_anim
    }

    /// The door spawned as `id`, if any.
    #[must_use]
    pub fn door(&self, id: EntityId) -> Option<&DoorRuntime> {
        self.doors.get(&id)
    }

    /// The door spawned as `id`'s own world placement and model/animation reference
    /// ([`DoorPlacement`], T07-055), if any.
    #[must_use]
    pub fn door_placement(&self, id: EntityId) -> Option<&DoorPlacement> {
        self.door_placements.get(&id)
    }

    /// `OnHullTouched` (`door-mover-rules.md` section 4) on the door spawned as `id`; does
    /// nothing for any other entity.
    pub fn door_touch(&mut self, id: EntityId) {
        if let Some(door) = self.doors.get_mut(&id) {
            door.touch();
        }
    }

    /// `Open`/`AssureOpened` (section 4).
    pub fn door_open(&mut self, id: EntityId) {
        if let Some(door) = self.doors.get_mut(&id) {
            door.script_open();
        }
    }

    /// `Lock`/`AssureLocked` (section 4).
    pub fn door_lock(&mut self, id: EntityId) {
        if let Some(door) = self.doors.get_mut(&id) {
            door.script_lock();
        }
    }

    /// `Unlock` (section 4).
    pub fn door_unlock(&mut self, id: EntityId) {
        if let Some(door) = self.doors.get_mut(&id) {
            door.script_unlock();
        }
    }

    /// Overwrite door `id`'s own open-animation length once a caller (`ss2-app`, which can load
    /// the real model) has resolved it (`crate::mechanisms` module docs on
    /// [`DoorRuntime::anim_len`]'s own placeholder) — mid-move, the door keeps its current
    /// [`DoorRuntime::openness`], only the rate changes (no snap).
    pub fn set_door_anim_len(&mut self, id: EntityId, seconds: f32) {
        if seconds.is_finite()
            && seconds > 0.0
            && let Some(door) = self.doors.get_mut(&id)
        {
            door.anim_len = seconds;
        }
    }

    /// Overwrite door `id`'s own box collider half-extents (T07-055), once a caller resolved the
    /// real model's own bind-pose bounds — replaces the generic doorway slab (`DOOR_COLLIDER_
    /// HALF_EXTENTS`) for this door only. Ignored for a non-finite or non-positive extent on any
    /// axis, or a door that was never spawned.
    pub fn set_door_collider_half_extents(&mut self, id: EntityId, half_extents: Vec3) {
        let finite_positive = half_extents.x.is_finite()
            && half_extents.x > 0.0
            && half_extents.y.is_finite()
            && half_extents.y > 0.0
            && half_extents.z.is_finite()
            && half_extents.z > 0.0;
        if finite_positive && self.doors.contains_key(&id) {
            self.door_collider_half_extents.insert(id, half_extents);
        }
    }

    /// Mark whether door `id` has a real, drawn model right now (T07-055, `Self::door_colliders`'s
    /// own docs): `ss2-app` calls this with `true` for every door its own render step actually
    /// drew and `false` for the rest, right after resolving/loading them, so
    /// [`Self::set_door_collision`] can be turned on unconditionally once the level's doors are
    /// drawn and still never block on one whose model never resolved or loaded.
    pub fn set_door_model_resolved(&mut self, id: EntityId, resolved: bool) {
        if self.doors.contains_key(&id) {
            self.door_resolved.insert(id, resolved);
        }
    }

    /// Every spawned mover, by entity.
    pub fn movers(&self) -> impl Iterator<Item = (EntityId, &MoverRuntime)> + '_ {
        self.movers.iter().map(|(&id, m)| (id, m))
    }

    /// How many `SAnimatedMoverEntity` placements were spawned.
    #[must_use]
    pub fn mover_count(&self) -> usize {
        self.movers.len()
    }

    /// How many spawned movers had a non-empty `ep_idAnimation`.
    #[must_use]
    pub fn movers_with_animation(&self) -> usize {
        self.movers_with_animation
    }

    /// The mover spawned as `id`, if any.
    #[must_use]
    pub fn mover(&self, id: EntityId) -> Option<&MoverRuntime> {
        self.movers.get(&id)
    }

    /// Play the mover spawned as `target`'s default clip once for `anim_len` seconds (the clip
    /// `ep_idAnimation` names, else its set's first: `MoverEnvelope`'s own docs) — a diagnostic's
    /// or a test's way in; a script's `PlayAnim(id)` goes through [`Self::mover_play_named`],
    /// which picks the clip the script names. A caller that cannot resolve the real length passes
    /// [`crate::mechanisms::DEFAULT_MOVER_ANIM_LEN`].
    pub fn mover_play(&mut self, target: EntityId, anim_len: f32) {
        self.mover_play_default(target, anim_len, false);
    }

    /// As [`Self::mover_play`], looping.
    pub fn mover_play_loop(&mut self, target: EntityId, anim_len: f32) {
        self.mover_play_default(target, anim_len, true);
    }

    fn mover_play_default(&mut self, target: EntityId, anim_len: f32, looping: bool) {
        let clip = self
            .mover_envelopes
            .get(&target)
            .and_then(|e| e.default_clip);
        if let Some(mover) = self.movers.get_mut(&target) {
            mover.start(clip, anim_len, looping);
        }
    }

    /// `PlayAnim(id)`/`PlayAnimWait(id)` (`looping` false) and `PlayAnimLoop(id)`/`Start(id)`
    /// (`looping` true) on the mover spawned as `target` (T07-060, `door-mover-rules.md` section
    /// 8; `crate::mechanisms` module docs): `clip` is the id the script passed, `None` when it
    /// passed none (the mover's own `ep_idAnimation`). The clip of that name becomes current and
    /// plays from its start with its own length ([`crate::mechanisms::mover_clip_seconds`]); a
    /// name the mover's set does not have plays nothing (the mover stays at its default
    /// placement), as in the original. A mover whose set was never resolved (no clips at all)
    /// plays nothing either, for [`crate::mechanisms::DEFAULT_MOVER_ANIM_LEN`] seconds.
    pub fn mover_play_named(&mut self, target: EntityId, clip: Option<&str>, looping: bool) {
        let name = match clip {
            Some(name) => Some(name.to_string()),
            None => self.property_text(target, "animation"),
        };
        let (index, len) = self
            .mover_envelopes
            .get(&target)
            .and_then(|e| {
                let name = name.as_deref()?;
                let i = e
                    .clips
                    .iter()
                    .position(|a| a.name.eq_ignore_ascii_case(name))?;
                Some((
                    Some(i),
                    crate::mechanisms::mover_clip_seconds(&e.clips[i], looping),
                ))
            })
            .unwrap_or((None, crate::mechanisms::DEFAULT_MOVER_ANIM_LEN));
        if let Some(mover) = self.movers.get_mut(&target) {
            mover.start(index, len, looping);
        }
    }

    /// The clip current on the mover spawned as `id` (T07-060, `en_idCurrentAnimation`): `None`
    /// for any other entity, for a mover nothing has played yet, and for one whose last
    /// `PlayAnim(id)` named a clip its set does not have.
    #[must_use]
    pub fn mover_clip(&self, id: EntityId) -> Option<&ss2_format_ans::Animation> {
        let index = self.movers.get(&id)?.clip?;
        self.mover_envelopes.get(&id)?.clips.get(index)
    }

    /// `Stop` (section 8).
    pub fn mover_stop(&mut self, target: EntityId) {
        if let Some(mover) = self.movers.get_mut(&target) {
            mover.stop();
        }
    }

    /// `OnTrigger` (section 8) on the mover spawned as `id`; does nothing for any other entity.
    pub fn mover_on_trigger(&mut self, id: EntityId) {
        if let Some(mover) = self.movers.get_mut(&id) {
            let was_moving = matches!(mover.state, crate::mechanisms::MoverState::Moving);
            mover.on_trigger();
            self.flow_mover_triggered(id, was_moving);
        }
    }

    /// Advance every door's and mover's own state machine by `dt` seconds
    /// (`crate::mechanisms::DoorRuntime::tick`/`MoverRuntime::tick`) — call every frame
    /// ([`crate::play::PlaySession::update`]). Does nothing for a non-finite or negative `dt`.
    ///
    /// T07-057: once every mover has ticked, re-samples each one's own world placement from its
    /// envelope (`crate::mechanisms::sample_mover_placement`, `MoverEnvelope`) and gives it to
    /// `EntityModel::set_local_transform` — the move becomes visible to every reader of
    /// `EntityModel::world_transform` this same tick: the mover's own placement, and, through the
    /// model's generic parent tree (unrelated to this task — every class the data parents to a
    /// mover already wires up this way at spawn, `docs/re/wld-root.md`'s own "the placement is
    /// relative to the parent record"), every placement the data parents to it
    /// (`mechanism-classes-movers.md` section 3's own "parent for other entities"). A mover with
    /// no resolved envelope (module docs on `MoverEnvelope::anim`) keeps re-applying its own
    /// unchanged default placement — a no-op, not a skip, so a later [`Self::set_mover_envelope`]
    /// call takes effect on the very next tick without anything else to wire up.
    ///
    /// T09-164: in between, the `CSamMacroEvent`s each moving mover's current clip passed this tick
    /// (`crate::mechanisms::mover_clip_events`) are sent as named events of the mover, delivered by
    /// the next [`Self::think_triggers`] to the scripts that wait for them.
    pub fn think_mechanisms(&mut self, dt: f32) {
        if !dt.is_finite() || dt < 0.0 {
            return;
        }
        self.tick_props(dt);
        self.tick_scenery(dt);
        for door in self.doors.values_mut() {
            door.tick(dt);
        }
        for mover in self.movers.values_mut() {
            mover.tick(dt);
        }
        // T09-164: the `CSamMacroEvent`s the current clip passed this tick, raised on the mover
        // for the scripts that wait for them (`crate::mechanisms::mover_clip_events`).
        let mut raised: Vec<(EntityId, String)> = Vec::new();
        for (&id, mover) in &self.movers {
            let (Some((from, to)), Some(env)) =
                (mover.event_window(), self.mover_envelopes.get(&id))
            else {
                continue;
            };
            let Some(anim) = mover.clip.and_then(|i| env.clips.get(i)) else {
                continue;
            };
            for event in crate::mechanisms::mover_clip_events(anim, from, to, mover.looping) {
                if let Some(name) = crate::mechanisms::macro_event_name(event) {
                    raised.push((id, name.to_string()));
                }
            }
        }
        for (id, name) in raised {
            self.triggers.send_after(
                GameEvent::Named {
                    name,
                    object: Some(id),
                },
                0.0,
                TRIGGER_TICK_HZ,
            );
        }
        self.place_movers();
    }

    /// Put every mover at the pose its current clip gives it now, which the model's readers (the
    /// mover's own and its children's world placement) see from then on. [`Self::think_mechanisms`]
    /// does this at its end; a caller that needs the placements a script's `PlayAnim` has just
    /// asked for before the next tick (the chapter teleport of `TeleportPlayersToCurentChapter`,
    /// T09-623) calls it itself. A clip that has just started is at its first pose.
    pub fn place_movers(&mut self) {
        let updates: Vec<(EntityId, Transform)> = self
            .movers
            .iter()
            .filter_map(|(&id, mover)| {
                let env = self.mover_envelopes.get(&id)?;
                let anim = mover.clip.and_then(|i| env.clips.get(i));
                let local = match anim {
                    Some(anim) => crate::mechanisms::sample_mover_placement(
                        mover.elapsed(),
                        mover.looping,
                        anim,
                        env.default_local,
                    ),
                    None => env.default_local,
                };
                Some((id, local))
            })
            .collect();
        for (id, local) in updates {
            let _ = self.model.set_local_transform(id, local);
        }
    }

    /// Give the mover spawned as `id` a set of one clip to sample (T07-057, module docs on
    /// [`crate::mechanisms::sample_mover_placement`]): a test's shortcut for
    /// [`Self::set_mover_clips`]. Does nothing for any other entity (not a spawned mover).
    pub fn set_mover_envelope(&mut self, id: EntityId, anim: ss2_format_ans::Animation) {
        self.set_mover_clips(id, vec![anim]);
    }

    /// Give the mover spawned as `id` every clip of its animation set (T07-060):
    /// [`Self::spawn_level`] calls this once per mover whose `ep_peacAnimConfig` resolves
    /// (`ss2_sim::wld_records::mover_anim_sets`); a test, or any other loader with its own way to
    /// reach the same data, can call it directly. Does nothing for any other entity.
    pub fn set_mover_clips(&mut self, id: EntityId, clips: Vec<ss2_format_ans::Animation>) {
        let named = self.property_text(id, "animation").and_then(|name| {
            clips
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(&name))
        });
        if let Some(env) = self.mover_envelopes.get_mut(&id) {
            env.default_clip = named.or((!clips.is_empty()).then_some(0));
            env.clips = clips;
        }
    }

    /// How many spawned movers have a real envelope to sample right now (T07-057's own
    /// data-gated count; at least one clip, `MoverEnvelope`'s own docs).
    #[must_use]
    pub fn movers_with_envelope(&self) -> usize {
        self.mover_envelopes
            .values()
            .filter(|e| !e.clips.is_empty())
            .count()
    }

    /// Every entity the data parents to some mover, summed over every spawned mover (T07-057's
    /// own data-gated "parented children" count; `EntityModel::children_of`, the generic parent
    /// tree [`Self::think_mechanisms`] now keeps moving).
    #[must_use]
    pub fn mover_child_count(&self) -> usize {
        self.movers
            .keys()
            .filter_map(|&id| self.model.children_of(id).ok())
            .map(|children| children.len())
            .sum()
    }

    /// The one-shot length of a mover's own default clip, in seconds (T07-057,
    /// `ss2_format_ans::Animation::span_seconds`; `MoverEnvelope`'s own docs), or
    /// [`crate::mechanisms::DEFAULT_MOVER_ANIM_LEN`] for a mover with no clip — what
    /// [`Self::mover_play`]'s callers pass (scripts go through [`Self::mover_play_named`]).
    pub(crate) fn mover_anim_len(&self, id: EntityId) -> f32 {
        self.mover_envelopes
            .get(&id)
            .and_then(|e| e.clips.get(e.default_clip?))
            .map(|a| a.span_seconds() as f32)
            .unwrap_or(crate::mechanisms::DEFAULT_MOVER_ANIM_LEN)
    }

    /// A mover's own current world placement (T07-057): `None` for any other entity, or one this
    /// world never spawned. Live every tick [`Self::think_mechanisms`] runs, whether or not the
    /// mover has a resolved envelope (module docs on `MoverEnvelope::anim`'s own `None` case).
    #[must_use]
    pub fn mover_position(&self, id: EntityId) -> Option<Vec3> {
        if !self.movers.contains_key(&id) {
            return None;
        }
        let t = self.model.world_transform(id).ok()?;
        Some(Vec3::from_array(t.translation))
    }

    /// Turn door collision on or off (off by default, see the `door_collision` field): T07-055
    /// turns it on once doors are drawn with their real model and bounds.
    pub fn set_door_collision(&mut self, on: bool) {
        self.door_collision = on;
    }

    /// Schedule `event` for delivery `seconds` from now (`0.0`: as soon as the next
    /// [`Self::think_triggers`] call drains it), the general delayed-send entry point
    /// (`crate::triggers::TriggerRouter::send_after`) independent of any trigger area.
    pub fn send_event_after(&mut self, event: GameEvent, seconds: f32) {
        self.triggers.send_after(event, seconds, TRIGGER_TICK_HZ);
    }

    /// The players died (T09-079): every puppet's foe is dead, so its next think tick raises the
    /// `AllFoesDied` moment and loses the foe (`foe-manager-numbers.md` section 2.3 step 3).
    pub fn player_died(&mut self) {
        for puppet in self.puppets.values_mut() {
            if puppet
                .blackboard
                .foe
                .is_some_and(crate::foe::Foe::is_player)
            {
                puppet.moments.foes_died();
            }
        }
    }

    /// Something to hear (T06-030), for the app to play.
    pub(crate) fn queue_world_sound(&mut self, event: crate::world_sounds::WorldSound) {
        self.sounds.push(event);
    }

    /// How many sounds and death cries wait for the app.
    pub(crate) fn world_sounds_pending(&self) -> (usize, usize) {
        self.sounds.pending()
    }

    /// Drop what was queued since `pending` was read (a replica's replayed step, T08-071).
    pub(crate) fn truncate_world_sounds(&mut self, pending: (usize, usize)) {
        self.sounds.truncate(pending);
    }

    /// Use `file` for the empty click of a shot with no shots left ([`crate::world_sounds::read_no_ammo_click`]).
    pub fn set_no_ammo_click(&mut self, file: String) {
        self.sounds.set_no_ammo_click(file);
    }

    /// A shooting puppet at `position` has no shots left (T09-246): the empty click plays there.
    pub(crate) fn click_empty(&mut self, position: Vec3) {
        self.sounds.click_empty(position);
    }

    /// What broke, was picked up and so on since the last call (`crate::world_sounds`).
    pub fn take_world_sounds(&mut self) -> Vec<crate::world_sounds::WorldSound> {
        self.sounds.take()
    }

    /// The death cry of puppet `id`, unless it explodes.
    fn note_death_sound(&mut self, id: EntityId) {
        let Some(p) = self.puppets.get(&id) else {
            return;
        };
        if p.explodes() {
            return;
        }
        let request = crate::action_run::SoundRequest {
            entity: id,
            position: p.position,
            scheme_id: crate::world_sounds::DEATH_EVENT.to_owned(),
            params_path: p.model_params().map(str::to_owned),
        };
        self.sounds.push_death(request);
    }

    /// The scheme sounds puppets said since the last call (`CBAPlaySound`, T09-086), in puppet
    /// order, for the app to play. Cleared by the call.
    pub fn drain_sound_requests(&mut self) -> Vec<crate::action_run::SoundRequest> {
        let mut said = std::mem::take(&mut self.sounds.deaths);
        let from_actions = said.len();
        said.extend(
            self.puppets
                .values_mut()
                .flat_map(|p| p.actions.take_sounds()),
        );
        // T08-037: copied for the co-op clients (the death cries were copied as they were queued).
        for request in &said[from_actions..] {
            self.sounds.tap_voice(request);
        }
        said
    }

    /// Every spawned trigger area, by entity (T09-021).
    pub fn trigger_areas(&self) -> impl Iterator<Item = (EntityId, &TriggerArea)> + '_ {
        self.triggers.areas()
    }

    /// How many trigger areas were spawned (T09-021).
    #[must_use]
    pub fn trigger_area_count(&self) -> usize {
        self.triggers.len()
    }

    /// Every spawned `SLocatorEntity`, by entity (T09-071).
    pub fn locators(&self) -> impl Iterator<Item = (EntityId, &LocatorVolume)> + '_ {
        self.locators.iter().map(|(&id, l)| (id, l))
    }

    /// `IsInside(player)` against the locator spawned as `id`
    /// ([`LocatorVolume::touches_box`] of the hull's box); `None` when `id` is not a spawned
    /// locator.
    #[must_use]
    pub fn locator_has_player(&self, id: EntityId, player: &PlayerHull) -> Option<bool> {
        let (low, high) = player.bounds();
        self.locators.get(&id).map(|l| l.touches_box(low, high))
    }

    /// `IsInside(puppet)` against the locator spawned as `id` ([`LocatorVolume::touches_box`] of
    /// the puppet's hull's box); `None` when `id` is not a spawned locator or `puppet` not a
    /// live puppet.
    #[must_use]
    pub fn locator_has_puppet(&self, id: EntityId, puppet: EntityId) -> Option<bool> {
        let puppet = self.puppet(puppet)?;
        let side = Vec3::new(puppet.hull.radius, 0.0, puppet.hull.radius);
        let low = puppet.position - side + Vec3::Y * puppet.hull.bottom;
        let high = puppet.position + side + Vec3::Y * puppet.hull.top;
        self.locators.get(&id).map(|l| l.touches_box(low, high))
    }

    /// `IsInside(point)` against the locator spawned as `id` ([`LocatorVolume::contains`]);
    /// `None` when `id` is not a spawned locator.
    #[must_use]
    pub fn locator_is_inside(&self, id: EntityId, point: Vec3) -> Option<bool> {
        self.locators.get(&id).map(|l| l.contains(point))
    }

    /// `Recharge` on the trigger area spawned as `id` (T09-021, `crate::triggers::recharge`):
    /// re-arms a normal-mode area so its next entry fires again.
    pub fn recharge_trigger(&mut self, id: EntityId) -> bool {
        self.triggers.recharge(id)
    }

    /// `RegisterCustomDetection`/`UnregisterCustomDetection` (T09-021,
    /// `crate::triggers::register_custom`/`unregister_custom`) on the trigger area spawned as
    /// `id`.
    pub fn register_custom_detection(&mut self, area: EntityId, entity: EntityId) -> bool {
        self.triggers.register_custom(area, entity)
    }

    /// See [`Self::register_custom_detection`].
    pub fn unregister_custom_detection(&mut self, area: EntityId, entity: EntityId) -> bool {
        self.triggers.unregister_custom(area, entity)
    }

    /// `entity` touching the custom-mode trigger area spawned as `id`
    /// (`crate::triggers::TriggerRouter::touch_custom`): `true` exactly when `entity` was
    /// registered (and so just fired and was removed); delivers the resulting
    /// `"CustomDetection"` event (and classifies it) at once.
    pub fn touch_custom_detection(&mut self, area: EntityId, entity: EntityId) -> bool {
        let report = self.triggers.touch_custom(area, entity);
        let fired = !report.delivered.is_empty();
        self.classify_delivered(&report.delivered);
        fired
    }

    /// A [`GameEvent::Trigger`]'s target, counted by its own class name (T09-021, module docs on
    /// [`Self::think_triggers`]): for the data-gated "how many are supported" count and for
    /// tests.
    #[must_use]
    pub fn trigger_unsupported_targets(&self) -> &BTreeMap<String, usize> {
        &self.trigger_unsupported_targets
    }

    /// A [`GameEvent::Named`] event, counted by its own name (T09-021, module docs).
    #[must_use]
    pub fn named_event_counts(&self) -> &BTreeMap<String, usize> {
        &self.named_event_counts
    }

    /// Every item pickup still in the world (T09-016, `crate::items` module docs): for a debug
    /// marker per one (`crate::debug_viz::draw_items`) and the data-gated "counts per kind" test.
    pub fn item_positions(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.items.values().map(|i| i.position)
    }

    /// Every item pickup still in the world (T09-061): position, world transform and model path,
    /// for `ss2-app` to resolve and draw a real model with (it has the VFS and the GPU this crate
    /// does not), falling back to [`crate::debug_viz::draw_items`]'s debug box for any it could
    /// not resolve or load — the same split [`GameplayWorld::alive_puppets`] already offers for
    /// puppets.
    ///
    /// T09-052: an item this screen's seat has taken in co-op (and that stays for the others) is
    /// not listed: it is hidden for that seat only.
    pub fn alive_items(&self) -> impl Iterator<Item = &ItemRuntime> + '_ {
        let seat = self.local_slot;
        self.items
            .values()
            .filter(move |i| !items::taken_by(i.taken, seat))
    }

    /// T09-052: sets the co-op pickup rules (`None`: one seat, a taken item is removed).
    /// T10-151: with the Serious Bombs disabled their pickups are as if every seat had taken them, which is told to the
    /// clients like any other item that is hidden.
    pub fn set_pickup_rules(&mut self, rules: Option<crate::coop_rules::CoopRules>) {
        let hides =
            |r: Option<crate::coop_rules::CoopRules>| r.is_some_and(|r| r.disable_serious_bombs);
        let (before, now) = (hides(self.pickup_rules), hides(rules));
        self.pickup_rules = rules;
        if before || now {
            // (Who had taken one before the rule hid them all is not kept: they are there for everybody again.)
            let bombs = self
                .items
                .values_mut()
                .filter(|i| i.effect.is_serious_bomb());
            bombs.for_each(|i| i.taken = if now { u8::MAX } else { 0 });
        }
    }

    /// Every item pickup still in the world, with the effect its own leaf class would grant
    /// (T09-016) — for a caller counting placed items per family (e.g. the data-gated
    /// Branchester test).
    pub fn item_effects(&self) -> impl Iterator<Item = ItemEffect> + '_ {
        self.items.values().map(|i| i.effect)
    }

    /// The `WeaponIndex` of every weapon the level can put before the player: those lying in it, those a spawner
    /// makes copies of and those its chapters give (T08-112). One may be named more than once.
    #[must_use]
    pub fn level_weapons(&self) -> Vec<u16> {
        let made = self
            .spawner_templates()
            .filter_map(|template| items::effect_for_class(&template.class));
        let chapters = self.all_chapter_weapons();
        self.item_effects()
            .chain(made)
            .flat_map(|effect| match effect {
                ItemEffect::Weapon { index, .. } => vec![index],
                ItemEffect::ComboWeapons { weapons, .. } => weapons.to_vec(),
                _ => Vec::new(),
            })
            // T08-112: and what the chapters hand out (the player has the first chapter's already).
            .chain((0..u32::BITS as u16).filter(|i| chapters & (1 << i) != 0))
            .collect()
    }

    /// How many item pickups are still in the world (T09-016).
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Touch every item pickup whose hull `player`'s hull reaches ([`items::touches_item`]) with
    /// `vitals`/`pickups`/`weapons` (`items::try_apply`'s own pickup test and effect), destroying
    /// (deferred, like [`Self::sync_deaths`]) and dropping from this world's own item roster exactly the ones
    /// actually granted — the rest (refused at the cap, or an ammunition/weapon pickup with no
    /// `weapons` supplied yet) are left untouched for a later call. A taken item raises `Picked`;
    /// one that is not needed raises it too, and its spawner `OnePicked`
    /// (module `item_hulls`). Does nothing at all while
    /// `vitals` is not alive (`item-classes.md` section 5 rule 1: only a living player puppet's
    /// hull touches an item).
    pub fn collect_pickups(
        &mut self,
        player: &PlayerHull,
        vitals: &mut PlayerVitals,
        pickups: &mut PlayerPickups,
        mut weapons: Option<&mut PlayerWeapons>,
    ) -> Vec<PickedUp> {
        let mut out = Vec::new();
        if !vitals.is_alive() {
            return out;
        }
        let mut granted = Vec::new();
        let mut refused = Vec::new();
        // T09-321: a repair item mends what the player rides.
        let ride = self.ride_of(player_entity_id(self.acting_slot));
        let mut ride = ride.and_then(|(id, _)| self.puppets.get_mut(&id));
        for (&id, item) in &self.items {
            // T09-175: what a character holds is out of the player's reach.
            if self.picks.is_held(id)
                || items::taken_by(item.taken, self.acting_slot)
                || !items::touches_item(item.model_transform, &item.hull, player)
            {
                continue;
            }
            // Without somewhere to put it, an ammunition or weapon pickup was not asked.
            let asked = weapons.is_some()
                || !matches!(
                    item.effect,
                    ItemEffect::Ammo { .. }
                        | ItemEffect::Weapon { .. }
                        | ItemEffect::AmmoPack { .. }
                        | ItemEffect::ComboWeapons { .. }
                );
            let picked = if let ItemEffect::Repair { amount } = item.effect {
                ride.as_deref_mut().filter(|r| r.present()).and_then(|r| {
                    let (health, picked) = items::repairs(amount, r.health, r.max_health)?;
                    r.health = health;
                    pickups.add_score(picked.score);
                    Some(picked)
                })
            } else {
                items::try_apply(item.effect, vitals, pickups, weapons.as_deref_mut())
            };
            match picked {
                Some(picked) => {
                    granted.push(id);
                    out.push(picked);
                }
                None if asked => refused.push(id),
                None => {}
            }
        }
        if !granted.is_empty() {
            for id in &granted {
                // T06-030: the item's own pickup sound.
                // T08-063: a pickup of another seat is heard where the item lay, not as the own.
                // T09-052: in co-op a pickup that stays is hidden for the taker only.
                let stays = self.items.get(id).is_some_and(|i| {
                    items::stays_for_others(&i.effect, self.pickup_rules.as_ref())
                });
                let item = if stays {
                    let seat = self.acting_slot;
                    self.items.get_mut(id).map(|i| {
                        i.taken |= items::seat_bit(seat);
                        i.clone()
                    })
                } else {
                    self.items.remove(id)
                };
                let at = item.as_ref().map(|i| i.model_transform.w_axis.truncate());
                if let Some(model) = item.and_then(|i| i.model_path) {
                    let sound = if self.acting_slot == self.local_slot {
                        crate::world_sounds::WorldSound::PickedUp { model }
                    } else {
                        crate::world_sounds::WorldSound::OtherPickup {
                            model,
                            position: at.unwrap_or_default(),
                        }
                    };
                    self.sounds.push(sound);
                }
                self.refused_items.remove(id);
                self.picked_items.insert(*id);
                self.picked_by.insert(*id, self.acting_slot);
                // T09-083: an item a spawner made counts as picked for it and its scripts.
                self.credit_spawnee_pick(*id);
                // T09-142: and the item itself says so (`item-classes.md` section 5 rule 3).
                self.raise_spawner_event("Picked", *id);
                if stays {
                    self.items_revision += 1;
                } else if self.model.children_of(*id).is_ok_and(|c| c.is_empty()) {
                    let _ = self.model.destroy(*id);
                }
                // T09-867: else it is only hidden, as the original hides every item that is taken:
                // the secret, the objective or the script that hangs on it is still needed.
            }
            self.model.flush_destroyed();
        }
        for id in refused {
            self.touch_unneeded_item(id);
        }
        out
    }

    /// Resolve every living puppet's own [`PuppetRuntime::attack`] from its own `params_path`
    /// through `vfs` (T09-048, `crate::enemy_attacks` module docs). A puppet whose path is
    /// missing, does not parse, is not a legged puppet, or has neither a melee nor a shoot
    /// record is given [`EnemyAttackProfile::fallback`] of `fallback` instead (still `Some`, so
    /// it is *this* snapshot of `fallback` from now on, not a live read of whatever
    /// [`GameplayWorld::think_ai`] is later called with) — [`EnemyAttackCounts`] reports how many
    /// of each. Calling this at all is optional: a puppet whose [`PuppetRuntime::attack`] is
    /// still `None` (never resolved) keeps T09-041's exact old behaviour in `think_ai` — the one
    /// shared profile `think_ai` is called with, read live, every tick.
    pub fn resolve_enemy_attacks(
        &mut self,
        vfs: &dyn Vfs,
        fallback: &AiProfile,
    ) -> EnemyAttackCounts {
        self.resolve_enemies_with(vfs, fallback, EnemyFiles::default())
    }

    /// Read what [`Self::resolve_enemy_attacks`] will want to know of the enemies from the game's files, on the threads
    /// of the load ([`ss2_core::crew`]); nothing without helpers, for it reads what it misses itself. Every answer
    /// depends on the files alone.
    pub(crate) fn enemy_files(&self, vfs: &dyn Vfs) -> EnemyFiles {
        let mut read = EnemyFiles::default();
        if has_helpers() {
            let mut templates = self.spawner_template_kinds();
            templates.extend(self.mount_kinds());
            self.read_rides(vfs, &templates, &mut read.rides);
            let mut kinds: std::collections::BTreeSet<_> = templates.into_iter().collect();
            kinds.extend(self.puppet_kinds());
            let kinds: Vec<_> = kinds.into_iter().collect();
            read.files.read_ahead(vfs, &kinds);
        }
        read
    }

    /// [`Self::resolve_enemy_attacks`], with what [`Self::enemy_files`] has read.
    pub(crate) fn resolve_enemies_with(
        &mut self,
        vfs: &dyn Vfs,
        fallback: &AiProfile,
        read: EnemyFiles,
    ) -> EnemyAttackCounts {
        let mut counts = EnemyAttackCounts::default();
        let EnemyFiles { mut files, rides } = read;
        // T09-084: what the models of the props (and of their substitutes) say about breaking.
        self.resolve_props(vfs);
        self.resolve_doors(vfs);
        self.resolve_portals(vfs);
        self.resolve_barrier_models(vfs);
        self.resolve_item_hulls(vfs);
        self.resolve_diamond_hulls(vfs);
        self.resolve_model_surfaces(vfs);
        self.resolve_script_tools(vfs);
        // T09-063: each file is read once however many puppets share it, and the spawners'
        // templates are resolved too (they are data, not puppets, but every copy a spawner
        // makes later is equipped from the same cache, `Self::equip_from_cache`).
        let mut templates = self.spawner_template_kinds();
        templates.extend(self.mount_kinds());
        self.resolve_rides(vfs, &templates, rides);
        for (params, behavior) in templates {
            let resolved = files.resolve(vfs, Some(&params), behavior.as_deref(), fallback);
            self.resolved_cache
                .entry((params, behavior))
                .or_insert(resolved);
        }
        // T09-095: the templates with a moment handler of their own.
        for (id, handler, params, behavior) in self.spawner_template_orders() {
            let resolved = files.resolve(vfs, Some(&params), Some(&behavior), fallback);
            if let Some(mut brain) = resolved.brain
                && let Ok(def) = brain.def.with_instance(&handler)
            {
                let key = format!("{behavior}#handler{id}");
                let clips = files.clip_table(vfs, &params, &key, &def, &brain.attacks);
                brain.def = Arc::new(def);
                self.set_orders(id, brain, clips.or(resolved.clips));
                counts.orders += 1;
            }
        }
        let now = self.ai_time;
        let enemy_health = self.enemy_health_multiplier();
        for puppet in self.puppets.values_mut() {
            let resolved = files.resolve(
                vfs,
                puppet.model_params(),
                puppet.behavior_path.as_deref(),
                fallback,
            );
            if resolved.speed_range.is_some() {
                counts.resolved += 1;
            } else {
                counts.fallback += 1;
            }
            if resolved.brain.is_some() {
                counts.behaviors += 1;
            } else if resolved.behavior_failed {
                counts.behaviors_missing += 1;
            }
            resolved.apply(puppet, now, enemy_health);
            // T09-020c: the animations of the placed puppet's own moments (what a script's
            // `ExecuteAIMoment` runs: Prince Chan's `Gong`, `LeftSweep`, `RightSweep`) are
            // resolved for its model with its behaviour's; without them the moment cannot start.
            if let (Some(instance), Some(params), Some(brain)) = (
                puppet.script.instance.clone(),
                puppet.model_params().map(str::to_owned),
                puppet.brain.as_mut(),
            ) && let Ok(def) = brain.def.with_instance(&instance)
            {
                let key = format!(
                    "{}#{}",
                    puppet.behavior_path.as_deref().unwrap_or_default(),
                    puppet.entity.to_u64()
                );
                let clips = files.clip_table(vfs, &params, &key, &def, &brain.attacks);
                brain.def = Arc::new(def);
                if clips.is_some() {
                    puppet.actions.set_clips(clips);
                }
            }
            if let Some(params) = puppet.model_params().map(str::to_owned) {
                self.resolved_cache
                    .insert((params, puppet.behavior_path.clone()), resolved);
            }
        }
        self.no_auto_aim.append(&mut files.no_auto_aim);
        // T09-215: the tools the parameter files mount, for the presentation to load.
        self.add_tool_specs(files.tool_specs.into_values().flatten());
        // T09-080: what a script's `PlayAnim*` on a character needs.
        for (params, model) in files.puppet_models {
            if let Some((clips, lerp)) = model {
                self.anims.puppet_clips.insert(params, (clips, lerp));
            }
        }
        for (params, spine) in files.spines {
            if let Some(spine) = spine {
                self.anims.puppet_spines.insert(params, spine);
            }
        }
        counts
    }

    /// The (parameter file, behaviour file) pair of every spawner's templates (a spawner's copies
    /// are made from them later): its own template and, for a multi-spawner, every one of its
    /// template list.
    fn spawner_template_kinds(&self) -> Vec<(String, Option<String>)> {
        self.spawner_templates()
            .filter_map(|template| {
                Some((
                    template_model_params(template)?,
                    puppet_file(template, "en_pcbCharacterBehavior"),
                ))
            })
            .collect()
    }

    /// Every record a spawner copies its spawnees from.
    fn spawner_templates(&self) -> impl Iterator<Item = &Record> {
        self.spawner_setups.values().flat_map(|setup| {
            let listed = setup.extras.multi.iter().flat_map(|m| &m.templates);
            std::iter::once(&*setup.template).chain(listed.map(|(t, _)| &**t))
        })
    }

    /// The moment handlers those templates carry (T09-095), each once: its id, itself, and the
    /// template's parameter and behaviour files.
    fn spawner_template_orders(
        &self,
    ) -> Vec<(u32, Arc<ss2_format_cb::MomentHandler>, String, String)> {
        let mut seen = std::collections::BTreeSet::new();
        self.spawner_templates()
            .filter_map(|template| {
                let (id, handler) = self.own_handler(template)?;
                let params = template_model_params(template)?;
                let behavior = puppet_file(template, "en_pcbCharacterBehavior")?;
                seen.insert(id)
                    .then(|| (id, handler.clone(), params, behavior))
            })
            .collect()
    }

    /// Every distinct (parameter file, behaviour file) pair of the level's puppets, of its
    /// spawners' templates and of the riders either is made with (T03-109), in sorted order: the kinds
    /// of enemy the level can ever have. A puppet with no parameter file is left out.
    #[must_use]
    pub fn puppet_kinds(&self) -> Vec<(String, Option<String>)> {
        let mut kinds: std::collections::BTreeSet<(String, Option<String>)> =
            self.spawner_template_kinds().into_iter().collect();
        kinds.extend(self.mount_kinds());
        for puppet in self.puppets.values() {
            if let Some(params) = puppet.model_params() {
                kinds.insert((params.to_owned(), puppet.behavior_path.clone()));
            }
        }
        kinds.into_iter().collect()
    }

    /// Resolve every living puppet's own [`PuppetRuntime::kill_score`] from its own
    /// `params_path` through `vfs` (T09-050, `crate::kill_score` module docs) — mirrors
    /// [`Self::resolve_enemy_attacks`]'s own separate pass, and for the same reason (no [`Vfs`]
    /// at spawn time). Returns how many puppets resolved a non-zero score (informational only:
    /// `0` is itself the documented "no parameter file" answer, not a sign of failure). Calling
    /// this at all is optional, like [`Self::resolve_enemy_attacks`]: a puppet whose score is
    /// never resolved this way is credited `0` on a kill, not a guessed number.
    pub fn resolve_kill_scores(&mut self, vfs: &dyn Vfs) -> usize {
        let mut resolved = 0;
        for puppet in self.puppets.values_mut() {
            puppet.kill_score = kill_score::resolve_one(vfs, puppet.params_path.as_deref());
            if puppet.kill_score != 0 {
                resolved += 1;
            }
        }
        resolved
    }

    /// The kill score of the puppet whose own [`DamageTarget::target_id`] is `target` (T09-050)
    /// — `0` for a target that is not a puppet at all (the player, or one already destroyed by
    /// [`Self::sync_deaths`]) or whose score was never resolved ([`Self::resolve_kill_scores`]).
    /// Called *before* [`Self::sync_deaths`] runs for the tick's own fatal hits
    /// (`crate::play::PlaySession::update`/`fire_weapon_shot` module docs), so the puppet is still
    /// here to look up — already marked dead by the very hit being credited, which is why this
    /// must not require it to be alive.
    #[must_use]
    pub fn kill_score_of(&self, target: TargetId) -> i64 {
        self.puppets
            .values()
            .find(|p| p.target_id == target)
            .map_or(0, |p| p.kill_score)
    }

    /// One AI tick (T09-041's state machine, T09-048's own per-puppet attack richness, T09-042's
    /// blackboard and band lookup, T09-043's own mover catalogue, `crate::ai`/
    /// `crate::enemy_attacks`/`crate::movers` module docs): every living puppet perceives
    /// `player_positions` (shared [`AiProfile`] sight range/field of view/eye height) and records
    /// the result in its own [`PuppetRuntime::blackboard`] (`crate::ai::Blackboard::observe_sight`)
    /// — then the band lookup ([`crate::ai::Blackboard::observe_band`]) re-chooses
    /// [`crate::ai::Blackboard::mover`] the instant the band's own identifier changes
    /// (`brain-movement.md` section 3.1's keep rule), and that mover (`crate::movers::steer`) —
    /// not a hard-coded chase — is what actually moves the puppet towards the foe's **live**
    /// position while seen, or its **last-seen** one once it drops out of sight
    /// (`crate::ai::Blackboard::steer_target`, `brain-movement.md` section 1.1) — never freezing
    /// in place while still chasing — until `crate::ai::FOE_FORGET_TIME` passes with it still
    /// unseen (`crate::ai::Blackboard::should_forget`), at which point the foe is forgotten and
    /// the puppet returns to [`crate::ai::AiPhase::Idle`]. Once within that steering target's own
    /// engage range (the farther of [`PuppetRuntime::attack`]'s own band distances,
    /// `crate::enemy_attacks::EnemyAttackProfile::engage_range`), it attacks: whichever of melee
    /// or shoot `crate::ai::band_lookup` resolves to at the current horizontal distance
    /// (`crate::enemy_attacks` module docs: "T09-042 update") — never both the same tick; being
    /// "in range" no longer freezes the puppet by itself (`crate::ai::step`'s own module docs) —
    /// whether it actually stands still now depends on which mover the melee/shoot band itself
    /// selected (`crate::movers::default_mover_for_band`). Moves its own entity model transform
    /// (so hitscans/explosions and any future renderer agree) and its own
    /// [`PuppetRuntime::position`]/[`PuppetRuntime::model_transform`]/[`PuppetRuntime::ai`]/
    /// [`PuppetRuntime::blackboard`] in lock step; a puppet's own rotation is kept as-is (no
    /// facing yet). Returns every attack that fired this tick, for the caller to apply
    /// (`crate::ai` module docs: "Damage"). Does nothing (and returns no attacks, and does not
    /// advance this world's own AI clock) if `dt` is not finite and positive.
    pub fn think_ai<S: SpatialQuery>(
        &mut self,
        physics: &S,
        player_positions: &[Vec3],
        profile: &AiProfile,
        dt: f32,
    ) -> Vec<AttackEvent> {
        let mut events = Vec::new();
        if !dt.is_finite() || dt <= 0.0 {
            return events;
        }
        self.advance_ai_clock(dt);
        let now = self.ai_time;
        for puppet in self.puppets.values_mut() {
            puppet.note_velocity(dt);
        }
        self.vanish_due(now);
        // T07-061: a mover's part carries whoever stands on it, before they move on their own.
        self.carry_puppet_riders();
        // T09-132: and a door.
        self.carry_puppet_door_riders();
        // T09-548: so does a mover a script's `Link` tied something to.
        self.carry_tethered();
        self.step_vigour(dt);
        // T09-098: which puppets that may swim stand in water now, before they look up bands.
        self.step_fluid_contacts();
        // T09-410: and which of them hold their breath or drown.
        self.step_puppet_breath(dt);
        // T09-079: the world-info entity counts the puppets that have a foe once per second
        // (`UpdateHostilityGraph`; players never count, a puppet without a behaviour has no foe
        // manager).
        while now >= self.war_sample_at {
            let fighting = self
                .puppets
                .values()
                .filter(|p| p.alive && !p.passive && p.blackboard.foe.is_some())
                .count();
            self.war.push(fighting);
            self.war_sample_at += 1.0;
        }
        let war = self.war;
        // T09-088: `dif_fEnemySpeedMultiplier` of the level's difficulty (`crate::motion` docs).
        let enemy_speed =
            self.spawn_effective.modifiers().enemy_speed().thousandths() as f32 / 1000.0;
        // T09-031b: `dif_fThinkFrequencyMultiplier`: the think period is divided by it.
        let think_multiplier = self
            .spawn_effective
            .modifiers()
            .think_frequency()
            .thousandths() as f32
            / 1000.0;
        // T09-096: `dif_fInitialDelayMultiplier`: how long an enemy waits before it reacts.
        let reaction_scale = self
            .spawn_effective
            .modifiers()
            .initial_delay()
            .thousandths() as f32
            / 1000.0;
        let perception = profile.perception();
        // T09-171: everybody who can be fought, where they stand at the start of the tick.
        let roster = self.foe_roster(player_positions, profile.eye_height);
        // T09-109: the screams due this tick (`crate::senses` module docs).
        self.group_screams(physics, &roster, &perception, profile.eye_height, now);
        let nav = self.nav.as_ref();
        // T09-045: the path requests the budget answers this tick (`crate::navigation`); the
        // others stand until their turn.
        let granted: std::collections::BTreeSet<u64> = self
            .path_budget
            .take(self.path_tick)
            .into_iter()
            .map(|request| request.key)
            .collect();
        let path_tick = self.path_tick;
        self.path_tick += 1;
        // T09-081: the enabled barrier fields, where they stand this tick; they keep the puppets
        // that they stop out (`crate::entities::BarrierSet::constrain`).
        let barrier_set = self.barrier_set();
        let barrier_modes = &self.barriers;
        // T09-125: the floor under the puppets (`crate::ground`).
        let door_ids = self.door_floor_ids();
        let owned_ids = self.owned_part_ids();
        let ground_env = crate::ground::GroundEnv {
            physics,
            nav,
            gravity: self.gravity,
            platforms: self.has_closing_colliders(),
            doors: &door_ids,
            owned: &owned_ids,
        };
        // T09-132: a door or a lift that closed on a puppet standing still puts it out of its way.
        if self.has_closing_colliders() {
            for puppet in self.puppets.values_mut() {
                if !puppet.can_be_wedged() {
                    continue;
                }
                let limits = puppet.nav.settings.ground_limits(puppet.motion.as_ref());
                let hull = puppet.hull;
                if let Some(free) =
                    puppet
                        .ground
                        .unwedge(&ground_env, &limits, &hull, puppet.position)
                {
                    place_puppet(&mut self.model, puppet, free, 0.0);
                }
            }
        }
        // T09-130: the puppets that keep each other out, and the players ([`crate::hull::Crowd`]).
        let mut crowd = crate::hull::Crowd::new();
        // T09-235, **stand-in** (T09-172): a boss whose model hull is wider than
        // [`ORDINARY_BOSS_RADIUS`] is not in it (T09-262: the others are as any character). Its hull
        // is taken from its model (129 m of radius for Kwongo), so the characters around it were
        // pushed out of it a metre a tick and the catapults' crews shook in place; nothing stops
        // such a boss either (below).
        for puppet in self
            .puppets
            .values()
            .filter(|p| p.present() && !p.walks_free())
        {
            // T09-795: nor do they walk into a rolling ball.
            if puppet.walks_on_ground() || puppet.vigour.is_ball() {
                crowd.add_puppet(
                    puppet.entity.to_u64(),
                    crate::hull::Body {
                        feet: puppet.position,
                        radius: puppet.hull.radius,
                        bottom: puppet.hull.bottom,
                        top: puppet.hull.top,
                    },
                );
            }
        }
        // T09-171: the bodies a blow at another puppet has to reach.
        let bodies: BTreeMap<EntityId, crate::enemy_bullets::PlayerBody> = self
            .puppets
            .values()
            .filter(|p| p.present())
            .map(|p| {
                let body = crate::enemy_bullets::PlayerBody {
                    feet: p.position + Vec3::Y * p.hull.bottom,
                    radius: p.hull.radius,
                    height: p.hull.top - p.hull.bottom,
                };
                (p.entity, body)
            })
            .collect();
        // A player's position here is what the puppets look at (its eye); the body they keep out
        // of stands on its feet.
        // The list leaves out the dead and the unseen; the hulls are kept by seat.
        let seats = &self.ai_player_slots;
        let player_feet: Vec<Vec3> = player_positions
            .iter()
            .enumerate()
            .map(|(index, &position)| {
                let hull = self
                    .player_hulls
                    .get(&player_entity_id(foes_glue::seat_of(seats, index)));
                hull.map_or(position, |h| h.feet)
            })
            .collect();
        for &feet in &player_feet {
            crowd.add_player(feet);
        }
        // What a flier keeps out of (`air` module docs).
        let breakables = self.flier_obstacles();
        // T09-220: the rides a player sits in, and how fast he drives them.
        let ridden = self.player_ridden();
        let ride_motion = self.ride_motions();
        // T09-523: who sits on a ride (the brain hears `StartRiding` and `StopRiding`).
        let seated = self.seated_riders();
        // T09-884: whom no leap touches: a rider, whose ride is touched, and (T09-910) a boss too wide for the crowd,
        // inside whose hull everybody around it stands.
        let untouched: BTreeSet<EntityId> = self
            .puppets
            .values()
            .filter(|p| p.present() && p.walks_free())
            .map(|p| p.entity)
            .chain(seated.iter().copied())
            .collect();
        // T09-235: the puppets on a launch arc, which the arc moves, not their legs.
        let in_flight = &self.flights;
        // T09-114: the spawn sources that play their spawn animation.
        let source_runs = &self.spawn_source_runs;
        let path_budget = &mut self.path_budget;
        let (path_markers, tactics) = (&self.markers, &self.tactics);
        // T09-740: the aircraft that flew into something that never breaks.
        let scenery = &self.scenery;
        let mut crashed: Vec<EntityId> = Vec::new();
        // T09-939: the walkers that something stopped, and the way they wanted to go.
        let mut shoves: Vec<(Vec3, Vec3, crate::prop_push::Pusher)> = Vec::new();
        let mut macro_events: Vec<(EntityId, String)> = Vec::new();
        let mut moment_swings: Vec<(EntityId, String)> = Vec::new();
        // T09-246: where a shot with no shots left clicked.
        let mut empty_clicks: Vec<Vec3> = Vec::new();
        // T09-017b: the quiet puppets far from every player are stepped on the scheduler's ticks
        // only (`crate::think_rate`); the others, and every puppet with no player to measure
        // from, are stepped every tick as before.
        let quiet: Vec<(u64, f32)> = if player_positions.is_empty() {
            Vec::new()
        } else {
            self.puppets
                .values()
                .filter(|p| !in_flight.contains_key(&p.entity) && crate::think_rate::is_quiet(p))
                .map(|p| {
                    let nearest = player_positions
                        .iter()
                        .map(|&at| at.distance(p.position))
                        .fold(f32::INFINITY, f32::min);
                    (p.entity.to_u64(), nearest)
                })
                .collect()
        };
        let stepped = self.think_gate.plan(path_tick, &quiet);
        for key in stepped {
            // Whoever is stepped now has its sight refreshed, from the nearest player's eye.
            let Some(puppet) = self.puppets.get(&EntityId::from_u64(key)) else {
                continue;
            };
            let eye = puppet.eye_point(profile.eye_height);
            let seen = player_positions
                .iter()
                .min_by(|a, b| a.distance(eye).total_cmp(&b.distance(eye)))
                .is_some_and(|&from| clear_line(physics, from, eye, puppet.collider_id()));
            self.think_gate.note_seen(key, seen);
        }
        let think_gate = &self.think_gate;
        // T09-347: a puppet that plays its disappear animation does not think (`vanish_at`).
        for puppet in self
            .puppets
            .values_mut()
            .filter(|p| p.present() && p.vanish_at.is_none())
        {
            puppet.forget_damage(dt);
            puppet.on_arc = in_flight.contains_key(&puppet.entity);
            puppet.death_motion.tick(puppet.position, dt);
            // The shove of the hits it took (`DeathMotion::push`) and a melee kick's, stopped by
            // a wall.
            let brake = puppet
                .motion
                .as_ref()
                .and_then(|m| m.environment(puppet.medium()))
                .map(|e| e.deceleration);
            let airborne = puppet.ground.is_falling();
            let shove = puppet.death_motion.shove_step(dt, brake, airborne);
            if shove != Vec3::ZERO {
                let chest = Vec3::new(0.0, 0.8, 0.0);
                let side = shove.normalize_or_zero() * puppet.hull.radius;
                if clear_line(
                    physics,
                    puppet.position + chest,
                    puppet.position + shove + side + chest,
                    puppet.collider_id(),
                ) {
                    puppet.position += shove;
                    puppet.death_motion.shoved(shove);
                    // One in the air goes on with its jump; one on a floor, or carried into
                    // one that rises (a ramp), looks for its floor again.
                    let under = shove.length() + 0.05;
                    if puppet.ground.is_falling()
                        && clear_line(
                            physics,
                            puppet.position + Vec3::Y * under,
                            puppet.position + Vec3::Y * 0.02,
                            puppet.collider_id(),
                        )
                    {
                        puppet.ground.carried_to(puppet.position);
                    }
                } else {
                    puppet.death_motion.stop_shove();
                }
            }
            puppet.moments.note_riding(seated.contains(&puppet.entity));
            // T06-090: a ride with a player in it sounds as he drives it.
            if !ridden.contains(&puppet.entity) {
                puppet.vigour.ask_nothing();
            }
            if puppet.ko_restart_gate > 0.0 {
                puppet.ko_restart_gate = (puppet.ko_restart_gate - dt).max(0.0);
            }
            // Roadmap T09-058 ("Wire it into `think_ai`"): a knocked-out puppet skips steering
            // and attacking entirely for the rest of `KnockOutState::Down`'s own countdown
            // (`docs/re/puppet-legged-sequences.md` section 1: "it doesn't move or attack") —
            // `OnKOFinished` (`remaining` reaching 0) falls straight through to resume AI the
            // same tick it gets up, rather than waiting one more tick idle.
            if knock_out::lie(
                &mut self.model,
                puppet,
                &self.anims.puppet_clips,
                &ground_env,
                dt,
            ) {
                // T09-004: outranks every other intent (`puppet_anim::resolve_intent`).
                puppet.anim = AnimIntent::KnockedOut;
                puppet.moments.discard_hits();
                puppet.actions.interrupt();
                continue;
            }
            // A flier goes on flying what its launcher gave it (below); a walker stands.
            let rising = puppet.rising_until.is_some_and(|until| until > now);
            if rising && !puppet.flies() {
                let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
                puppet.anim = puppet_anim::resolve_intent(false, None, 0.0, run_threshold);
                puppet.actions.interrupt();
                animate_movement(puppet, &self.anims.puppet_clips, Movement::default(), dt);
                // One that was thrown goes on along its arc.
                if !puppet.on_arc {
                    settle_in_place(&mut self.model, puppet, &ground_env, dt);
                }
                continue;
            }
            let source_run = source_runs.get(&puppet.entity);
            if let Some(run) = source_run.filter(|r| r.stands()) {
                // T09-114: a spawn source that stopped stands while it lets its spawnees go,
                // turned to where it throws them (T09-804); its brain resumes afterwards.
                if let Some((heading, rate)) = run.facing() {
                    let turn = facing::wrap(heading - facing::heading_of(puppet_forward(puppet)));
                    let at = puppet.position;
                    place_puppet(
                        &mut self.model,
                        puppet,
                        at,
                        turn.clamp(-rate * dt, rate * dt),
                    );
                }
                let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
                puppet.anim = puppet_anim::resolve_intent(false, None, 0.0, run_threshold);
                puppet.actions.interrupt();
                animate_movement(puppet, &self.anims.puppet_clips, Movement::default(), dt);
                settle_in_place(&mut self.model, puppet, &ground_env, dt);
                continue;
            }
            if ridden.contains(&puppet.entity) {
                // T09-220: a ride a player sits in is his to drive (`brain-rides.md`: the ride's
                // brain is put out of play while he rides): its own brain neither moves nor turns
                // nor shoots it, and the player standing in its middle pushes it nowhere (the
                // crowd's push out of him flung a ridden dinosaur aside). It steps as fast as it
                // is driven.
                let velocity = ride_motion
                    .get(&puppet.entity)
                    .map_or(Vec3::ZERO, |v| Vec3::new(v.x, 0.0, v.z));
                let speed = velocity.length();
                let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
                puppet.anim = puppet_anim::resolve_intent(false, None, speed, run_threshold);
                let step = Movement {
                    speed: if speed > facing::MIN_WANTED_SPEED {
                        speed
                    } else {
                        0.0
                    },
                    relative: facing::wrap(
                        facing::heading_of(velocity) - facing::heading_of(puppet_forward(puppet)),
                    ),
                    turn_rate: 0.0,
                };
                animate_movement(puppet, &self.anims.puppet_clips, step, dt);
                continue;
            }
            if puppet.passive {
                // No behaviour file, no think loop (`PuppetRuntime::passive`): nothing looks,
                // chases, aims or shoots.
                let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
                puppet.anim = puppet_anim::resolve_intent(false, None, 0.0, run_threshold);
                let standing = Movement::default();
                animate_movement(puppet, &self.anims.puppet_clips, standing, dt);
                settle_in_place(&mut self.model, puppet, &ground_env, dt);
                continue;
            }
            if think_gate.coasts(puppet.entity.to_u64()) {
                // T09-017b: a quiet puppet far from the players between two of its steps stays
                // settled and keeps its idle animation moving, like a passive one.
                let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
                puppet.anim = puppet_anim::resolve_intent(false, None, 0.0, run_threshold);
                animate_movement(puppet, &self.anims.puppet_clips, Movement::default(), dt);
                settle_in_place(&mut self.model, puppet, &ground_env, dt);
                continue;
            }
            // `GetViewOrigin`: the body record's eye point at the puppet's stretch (T09-147).
            let eye = puppet.eye_point(profile.eye_height);
            // T09-109, T09-171: the foe manager (`crate::foe`): who the puppet may fight, what
            // it senses and sees, and whom it takes, keeps and changes.
            let chosen_foe = foes_glue::choose_foe(
                puppet,
                &roster,
                &perception,
                physics,
                eye,
                now,
                reaction_scale,
                &self.ai_player_slots,
            );
            let sight_los = chosen_foe.is_some_and(|(_, _, line)| line);
            let seen = chosen_foe.map(|(foe, position, _)| (foe, position));
            let health_ratio = if puppet.max_health > 0.0 {
                (puppet.health / puppet.max_health).clamp(0.0, 1.0)
            } else {
                0.0
            };
            puppet.blackboard.observe_sight(seen, health_ratio, now);
            // A hunted foe is not given up for being out of sight.
            if puppet.blackboard.should_forget(now) && puppet.foes.rank != crate::foe::Rank::Hunting
            {
                puppet.blackboard.forget();
            }
            let foe_position = puppet
                .blackboard
                .foe
                .and_then(|f| roster.get(f))
                .map(|c| c.eye);
            let target = puppet.blackboard.steer_target(foe_position);
            // A brain measures its bands to where the foe **is** (`CacheAreaData`), seen or not.
            let measured = puppet.brain.as_ref().and(foe_position).or(target);
            let horizontal_distance = measured
                .map(|t| Vec3::new(t.x - puppet.position.x, 0.0, t.z - puppet.position.z).length());
            let puppet_rnd = enemy_attacks::deterministic_unit(puppet.entity);
            // T09-088: the speed the puppet wants in the medium it is in now, with its own share
            // of `GetCurrentVelocityMultiplier` (the band's is applied by `brain::plan`).
            let evil = puppet.brain.as_ref().is_some_and(|b| b.def.alignment == 1);
            let floor_speed = self
                .material_slow
                .get(&puppet.entity)
                .copied()
                .unwrap_or(1.0);
            let nominal = puppet.nominal_speed(puppet_rnd, profile.chase_speed)
                * motion::puppet_speed_multiplier(puppet.motion.as_ref(), evil, enemy_speed)
                * floor_speed;
            // T09-086: what the `.cb` actions need to know of the puppet's surroundings.
            // T09-087: `CanSeeFoe(0)` is a line of sight to the foe itself, whether or not the
            // perception sees it this tick (its cone and range are the foe manager's).
            // T09-171: a puppet foe's own body is not in the way to it. T09-020c: nor are the
            // bodies of other puppets in the way to a player (the line is the foe manager's,
            // `crate::senses` "What blocks a line"): Prince Chan never swung at a player his
            // minions stood around.
            let foe_visible = sight_los
                || foe_position.is_some_and(|p| {
                    foes_glue::clear_of_walls(puppet, &perception, physics, eye, p)
                });
            let foe_flat = foe_position
                .map(|p| Vec3::new(p.x - puppet.position.x, 0.0, p.z - puppet.position.z))
                .and_then(Vec3::try_normalize);
            let mut exec_ctx = brain::ExecContext {
                horizontal_distance,
                reach_distance: seen.map(|(_, foe)| (foe - eye).length()),
                foe_visible,
                // Measured from the nearest point of the line from its feet to its eyes: a
                // big puppet's eyes are many metres up (T09-147).
                foe_distance: foe_position.map(|p| distance_to_segment(p, puppet.position, eye)),
                turn_time: 0.0,
                look_speed: 0.0,
                aiming: puppet.aiming(),
                foe_angle_deg: foe_flat.map(|d| {
                    puppet_forward(puppet)
                        .dot(d)
                        .clamp(-1.0, 1.0)
                        .acos()
                        .to_degrees()
                }),
                melee_slack: MELEE_REACH_SLACK,
                puppet_rnd,
                model: puppet.world_from_model(),
                // T09-113: the foe's body: the player's hull as the session reported it
                // ([`Self::set_player_hull`]), else a standing one hung from the eye the AI is
                // given.
                foe_body: puppet.blackboard.foe.and_then(|foe| match foe {
                    crate::foe::Foe::Player(i) => {
                        let eye = *player_positions.get(i)?;
                        let seat = foes_glue::seat_of(&self.ai_player_slots, i);
                        let hull = self.player_hulls.get(&player_entity_id(seat));
                        Some(hull.map_or_else(
                            || crate::enemy_bullets::PlayerBody::below_eye(eye),
                            crate::enemy_bullets::PlayerBody::of,
                        ))
                    }
                    crate::foe::Foe::Puppet(id) => bodies.get(&id).copied(),
                }),
                now,
                closest_player: crate::ai::closest_index(puppet.position, player_positions),
                mover_is_area: puppet.blackboard.mover_reason == crate::ai::MoverReason::Area,
                mover_held: false,
                legged: !puppet.fixed_mount,
                forward: puppet_forward(puppet),
                // T09-121: a legged flier's look goes up and down with its flight; an aircraft's
                // front is level.
                look_pitch: if puppet.flies()
                    && self.rides.air_lean(puppet.params_path.as_deref()).is_none()
                {
                    crate::air_pass::look_pitch(puppet.vigour.velocity())
                } else {
                    0.0
                },
                flies: puppet.flies(),
                foe_direction: measured
                    .map(|t| Vec3::new(t.x - puppet.position.x, 0.0, t.z - puppet.position.z))
                    .and_then(Vec3::try_normalize),
                nominal_speed: nominal,
                melee_busy: profile.attack_cooldown,
                position: puppet.position,
                foe_point: measured.map(|t| foe_floor(t, &player_feet)),
                airborne: puppet.ground.is_falling(),
                ammo: puppet.script.ammo,
                // T09-089, T09-884, **stand-in** for the hull contact: the two bodies' circles meet
                // and overlap in height.
                touching: puppet
                    .actions
                    .leap_way()
                    .and_then(|way| leap_touch(puppet, way, &player_feet, &bodies, &untouched)),
            };
            // T09-079: the brain's event moments (boot, state change, the foe's death, a new foe,
            // the hits) are raised before this tick's band lookup, so what they start (a state
            // change, an animation) is what the rest of the tick works with.
            ai_moments::raise_events(
                puppet,
                &MomentEnv {
                    now,
                    dt,
                    horizontal_distance,
                    melee_busy: profile.attack_cooldown,
                    puppet_rnd,
                    think_multiplier,
                    exec: &exec_ctx,
                    players: player_positions,
                    foe_position,
                    candidate_seen: seen.is_some(),
                    war,
                },
            );
            // T09-020a: `ExecuteAIMoment`; T09-020c: the blows of the animation it started.
            if let Some(animation) = ai_moments::raise_forced(
                puppet,
                &MomentEnv {
                    now,
                    dt,
                    horizontal_distance,
                    melee_busy: profile.attack_cooldown,
                    puppet_rnd,
                    think_multiplier,
                    exec: &exec_ctx,
                    players: player_positions,
                    foe_position,
                    candidate_seen: seen.is_some(),
                    war,
                },
            ) {
                moment_swings.push((puppet.entity, animation));
            }
            // T09-063: a puppet with a real `.cb` behaviour looks its bands up in the behaviour's
            // own state and medium (`crate::brain::plan`); the stand-in below is for the rest.
            // T09-868: at the pace of the mover's calls, not each tick.
            let move_period = puppet.brain.as_ref().map(|b| {
                let apart = measured.map_or(0.0, |foe| puppet.position.distance(foe));
                crate::navigation::move_period_of(b.def.think_period.as_ref(), apart)
            });
            let band_distance = move_period.and_then(|period| {
                let (state, medium) = (puppet.blackboard.state, puppet.medium() as u8);
                puppet.blackboard.band_clock.distance(
                    horizontal_distance,
                    puppet.blackboard.foe.map(|foe| (foe, state, medium)),
                    now,
                    period,
                    // An action may end in this tick, and the brain thinks at once then.
                    puppet.actions.is_busy() || puppet.ai.attack_cooldown <= dt,
                )
            });
            let brain_plan = puppet.brain.as_ref().map(|b| {
                brain::plan(
                    b,
                    puppet.blackboard.state,
                    band_distance,
                    nominal,
                    profile.attack_cooldown,
                    puppet_rnd,
                    puppet.medium(),
                )
            });
            // T09-042: the band lookup (`brain-movement.md` section 2) replaces T09-048's old
            // hand-rolled "melee if in radius, else shoot if gated" chain — only for a puppet
            // whose own record resolved ([`PuppetRuntime::attack`]'s own docs); one that never
            // did (`None`) keeps a single-band melee-only list built from the one shared
            // `profile`'s numbers.
            let (engagement, pending, matched) = match (&brain_plan, &puppet.attack) {
                (Some(plan), _) => (plan.engagement, PendingAttack::Brain, plan.matched),
                (None, Some(attack)) => {
                    let (bands, len) = attack.bands();
                    let matched =
                        horizontal_distance.and_then(|d| crate::ai::band_lookup(&bands[..len], d));
                    let (pending, attack_cooldown) = match matched.map(|m| m.id) {
                        Some(BandId::Melee) => (
                            PendingAttack::Melee(attack.melee.map_or(0.0, |m| m.damage)),
                            profile.attack_cooldown,
                        ),
                        Some(BandId::Shoot) => {
                            let shoot = attack.shoot.as_ref();
                            (
                                PendingAttack::Shoot(
                                    shoot.and_then(|s| s.projectile),
                                    shoot.map_or(1, |s| s.blast_count),
                                    shoot.and_then(|s| s.bullets),
                                ),
                                shoot.map_or(profile.attack_cooldown, |s| s.cooldown()),
                            )
                        }
                        // Beyond every band: `step` only fires inside `engage_range`, which is
                        // derived from the same two band distances (`engage_range` is their
                        // farther one), so this arm should not be reached with `fired == true`;
                        // kept total rather than panicking.
                        // Never reached here: this arm only has a stand-in profile's two bands
                        // (a real band has a `brain_plan`), so `Area` cannot match either.
                        None | Some(BandId::Area(_)) => {
                            (PendingAttack::Melee(0.0), profile.attack_cooldown)
                        }
                    };
                    (
                        Engagement {
                            chase_speed: nominal,
                            engage_range: attack.engage_range(),
                            attack_cooldown,
                        },
                        pending,
                        matched,
                    )
                }
                (None, None) => {
                    let bands = [Band {
                        id: BandId::Melee,
                        distance: profile.attack_range,
                    }];
                    let matched =
                        horizontal_distance.and_then(|d| crate::ai::band_lookup(&bands, d));
                    (
                        Engagement {
                            chase_speed: profile.chase_speed * floor_speed,
                            engage_range: profile.attack_range,
                            attack_cooldown: profile.attack_cooldown,
                        },
                        PendingAttack::Melee(profile.attack_damage),
                        matched,
                    )
                }
            };
            // T09-043: `en_fRnd`'s own stand-in (`crate::enemy_attacks` module docs), shared with
            // `nominal_speed` rather than drawn again — feeds the melee/shoot band's own default
            // mover (`crate::movers::default_mover_for_band`'s `circle_right` draw).
            puppet.blackboard.observe_band_with(
                matched,
                brain_plan
                    .as_ref()
                    .map_or(horizontal_distance, |_| band_distance)
                    .unwrap_or(-1.0),
                now,
                puppet_rnd,
                brain_plan.as_ref().map(|p| p.mover),
            );
            // T09-064: a circling mover turns round on its own clock (`CircleClock`).
            if matches!(
                puppet.blackboard.mover,
                crate::movers::MoverKind::CircleAroundFoe { .. }
            ) {
                let mut rng = puppet
                    .blackboard
                    .action_rng
                    .take()
                    .unwrap_or_else(|| ActionRng::for_key(puppet.entity.to_u64()));
                puppet.blackboard.tick_circling(
                    brain_plan.as_ref().and_then(|p| p.circle_flip),
                    now,
                    &mut rng,
                );
                puppet.blackboard.action_rng = Some(rng);
            }
            // T09-086: the generic behaviour a list/animation/wait/local-move action started
            // keeps running here, and holds the think point back until it ends.
            exec_ctx.mover_is_area = puppet.blackboard.mover_reason == crate::ai::MoverReason::Area;
            exec_ctx.mover_held = !matches!(
                puppet.blackboard.mover_reason,
                crate::ai::MoverReason::None | crate::ai::MoverReason::Area
            );
            // `GetCurrentNominalVelocity` includes the band's multipliers (a local move walks by it).
            exec_ctx.nominal_speed = engagement.chase_speed;
            // T09-087: `GetMatchDesiredLookTime`: the look's way to the foe (T09-868), or for one without a look the
            // turn to him at the standing turn rate.
            if let (Some(look), Some(limits), Some(foe)) = (
                puppet.look,
                puppet.body.and_then(|b| b.look),
                exec_ctx.foe_body,
            ) {
                let at = foe.feet + Vec3::Y * (foe.height * 0.9);
                exec_ctx.turn_time = crate::spine_look::direction_to(eye, at)
                    .map_or(0.0, |wanted| look.time_to(&limits, wanted));
                exec_ctx.look_speed = limits.speed;
            } else if let (Some(angle), Some(motion)) = (exec_ctx.foe_angle_deg, puppet.motion)
                && let Some(env) = motion.environment(puppet.medium())
            {
                let ava = brain_plan
                    .as_ref()
                    .map_or_else(VelocityAdjuster::default, |p| p.velocity);
                let rate = env.turn_rate(false, puppet_rnd, &ava) * puppet.patrol.turn_multiplier();
                if rate > 0.0 {
                    exec_ctx.turn_time = angle.to_radians() / rate;
                }
            }
            let action_tick = puppet.actions.tick(puppet.brain.as_ref(), &exec_ctx, dt);
            // T09-246: the shots its series started come off its shot counts; one due with none left
            // clicks instead.
            let ammo_use = puppet.actions.take_ammo_use();
            for (count, spent) in puppet.script.ammo.iter_mut().zip(ammo_use.spent) {
                if let Some(n) = count {
                    *n = (*n - spent).max(0);
                }
            }
            if ammo_use.dry {
                empty_clicks.push(puppet.position);
            }
            if action_tick.attack_ended {
                foes_glue::try_other_foe(puppet, &roster, &perception, physics, eye, now);
            }
            // T09-046: the puppet's tactic and patrol (`crate::tactics`, `crate::patrol`): a
            // pending tactic replaces any mover, the tactic's mover walks the puppet along markers
            // or like a band mover, and the brain's patrol walks it marker to marker while it has
            // no foe.
            let own_collider = puppet.collider_id();
            let patrol = puppet.patrol_tick(&patrol_glue::PatrolEnv {
                markers: path_markers,
                tactics,
                now,
                dt,
                destination: target,
                horizontal_distance,
                speed: nominal,
                forced: matches!(
                    action_tick.movement,
                    action_run::Movement::Forced(_) | action_run::Movement::Fly { .. }
                ),
                line_clear: &|a, b| clear_line(physics, a, b, own_collider),
            });
            macro_events.extend(
                patrol
                    .events
                    .iter()
                    .map(|name| (puppet.entity, (*name).to_string())),
            );
            // The marker's `Die` or `Disappear`: its events are told, nothing else is done.
            if !puppet.alive || puppet.hidden {
                puppet.moments.discard_hits();
                puppet.actions.interrupt();
                path_budget.cancel(puppet.entity.to_u64());
                puppet.nav.reset();
                continue;
            }
            if patrol.suppress_navigation && (puppet.nav.is_navigating() || puppet.nav.is_failed())
            {
                path_budget.cancel(puppet.entity.to_u64());
                puppet.nav.reset();
            }
            // T09-045: the brain's navigation mover (`crate::navigation`). The base mover asks for
            // navigation when the line to the foe's last seen position is not free on the nav
            // mesh; the navigation mover then walks a path of waypoints over the mesh, and a failed
            // plan leaves the puppet standing for a while.
            let effective_mover = match (patrol.drive, action_tick.movement) {
                (patrol_glue::Drive::Steer(spec), _) => spec.mover,
                (_, action_run::Movement::Forced(forced)) => forced,
                _ => puppet.blackboard.mover,
            };
            // Whether the running mover can ask for navigation at all (`UsesNavigation`).
            let mover_uses_navigation = match patrol.drive {
                patrol_glue::Drive::Free | patrol_glue::Drive::Steer(_) => {
                    effective_mover != crate::movers::MoverKind::DontMove
                }
                patrol_glue::Drive::Goal(_) => patrol.uses_navigation,
                patrol_glue::Drive::Stand => false,
            } && !patrol.suppress_navigation;
            let nav_command = match (nav, target) {
                // A running animation, wait or local move overrules the mover this tick (below):
                // the navigation mover waits with its path.
                (Some(_), Some(_))
                    if puppet.blackboard.foe.is_some()
                        && !matches!(
                            action_tick.movement,
                            action_run::Movement::Free | action_run::Movement::Forced(_)
                        ) =>
                {
                    NavCommand::Mover
                }
                (Some(graph), Some(destination)) if puppet.blackboard.foe.is_some() => {
                    let key = puppet.entity.to_u64();
                    puppet.nav.pass_reach = puppet.motion.map_or(0.0, |m| m.pass_speed) * dt;
                    // T09-899, T09-938: a way ends where a foe stands, as the original's does, not where it is looked at: that point may
                    // be nearer to a floor over its head than to its own.
                    let over_feet = Vec3::Y
                        * match puppet.blackboard.foe {
                            Some(crate::foe::Foe::Player(i)) => player_positions
                                .get(i)
                                .zip(player_feet.get(i))
                                .map_or(0.0, |(eye, feet)| eye.y - feet.y),
                            Some(foe) => roster.get(foe).map_or(0.0, |c| c.eye.y - c.position.y),
                            None => 0.0,
                        }
                        .max(0.0);
                    let out = puppet.nav.drive(&NavInput {
                        graph,
                        // T09-411: a floating puppet's route is on the bed under it.
                        position: puppet.ground.bed().map_or(puppet.position, |y| {
                            Vec3::new(puppet.position.x, y, puppet.position.z)
                        }),
                        destination: destination - over_feet,
                        last_seen: puppet.blackboard.foe_last_seen - over_feet,
                        now,
                        limits: puppet.nav.settings.limits(puppet.motion.as_ref()),
                        eligible: !puppet.fixed_mount
                            && puppet.medium() != Medium::Air
                            && !puppet.nav.settings.disabled
                            && puppet.senses.allowed_moving_range < 0.0
                            && mover_uses_navigation,
                        plan_granted: granted.contains(&key),
                        fall: puppet
                            .nav
                            .settings
                            .ground_limits(puppet.motion.as_ref())
                            .fall,
                        key,
                        period: puppet
                            .brain
                            .as_ref()
                            .and_then(|b| b.def.think_period.as_ref()),
                    });
                    puppet.blackboard.set_navigation(out.mode);
                    if out.wants_plan {
                        // Nearer puppets are served first; waiting ages a request.
                        let distance = horizontal_distance.unwrap_or(f32::INFINITY);
                        let priority = if distance < 30.0 {
                            3
                        } else if distance < 80.0 {
                            2
                        } else {
                            1
                        };
                        let cost = distance.min(1_000.0) as u32 / 2 + 50;
                        // A full queue drops the request: the puppet asks again next tick.
                        let _ = path_budget.submit(
                            crate::ai_budget::PathRequest {
                                key,
                                priority,
                                cost,
                            },
                            path_tick,
                        );
                    } else {
                        path_budget.cancel(key);
                    }
                    out.command
                }
                _ => {
                    if puppet.nav.is_navigating() || puppet.nav.is_failed() {
                        path_budget.cancel(puppet.entity.to_u64());
                        puppet.nav.reset();
                        if puppet.blackboard.is_navigating() {
                            puppet.blackboard.set_navigation(NavMode::Released);
                        }
                    }
                    NavCommand::Mover
                }
            };
            // T09-121: a tactic's air-attack mover flies its passes; a walker walks at its foe.
            let air_spec = match patrol.drive {
                patrol_glue::Drive::Steer(spec)
                    if nav_command == NavCommand::Mover && puppet.medium() == Medium::Air =>
                {
                    spec.air
                }
                _ => None,
            };
            let air_goal = match air_spec {
                Some((factor, freeze, fly_away)) => {
                    let ctx = crate::brain::ExecContext {
                        position: puppet.position,
                        forward: puppet_forward(puppet),
                        foe_point: target,
                        nominal_speed: nominal,
                        ..Default::default()
                    };
                    puppet
                        .patrol
                        .air
                        .get_or_insert_with(|| {
                            crate::air_pass::AirPass::flat(factor, freeze, fly_away)
                        })
                        .goal(&ctx)
                }
                None => {
                    puppet.patrol.air = None;
                    None
                }
            };
            let movement_goal_override = match (nav_command, patrol.drive) {
                (NavCommand::Goto(goal), _) => Some(goal),
                (NavCommand::Mover, patrol_glue::Drive::Goal(goal)) => Some(goal),
                _ => air_goal,
            };
            // T09-046: a tactic's circle or stay-in-area mover reads its own ranges.
            let band_ranges = (
                matched.map(|m| m.start).unwrap_or(0.0),
                matched.map(|m| m.end).unwrap_or(0.0),
                puppet.blackboard.area_ratio,
            );
            let (band_start, band_end, area_ratio) = match patrol.drive {
                patrol_glue::Drive::Steer(spec) if nav_command == NavCommand::Mover => {
                    match spec.ranges {
                        Some((inner, outer)) => {
                            let d = horizontal_distance.unwrap_or(outer);
                            let ratio = if d <= inner {
                                1.0
                            } else {
                                (1.0 - (d - inner) / (outer - inner).max(1e-3)).clamp(0.0, 1.0)
                            };
                            (inner, outer, ratio)
                        }
                        None => band_ranges,
                    }
                }
                _ => band_ranges,
            };
            // T09-486: a stand-in band list has no active range, its last band's own edge stands in.
            let next_band_distance = matched.map_or(crate::ai::NO_BAND_NEXT_DISTANCE, |m| {
                m.next.unwrap_or(m.end)
            });
            // A tactic's or patrol's speed: the nominal speed, the band's velocity adjuster and the
            // mover's own multipliers (`GetCurrentVelocityMultiplier`).
            let engagement = if patrol.drive == patrol_glue::Drive::Free {
                engagement
            } else {
                Engagement {
                    chase_speed: nominal
                        * brain_plan.as_ref().map_or(1.0, |p| p.velocity.speed)
                        * patrol.speed_factor,
                    ..engagement
                }
            };
            // A brain thinks whether or not it sees its foe (`ThinkPoint`); each action asks for
            // the sight it needs ([`brain::execute_in`]). A stand-in attack needs a foe **seen this
            // tick** (a puppet steering to the foe's last-seen
            // point is in range of that point, not of the foe) and, for melee, real 3-D reach:
            // the band test above is horizontal only, so without this a puppet one floor below
            // the player, or standing at the player's old position, would still hit.
            let attack_allowed = !action_tick.blocking
                && !puppet.script.ai_disabled
                && !rising
                && !source_run.is_some_and(spawners::SourceRun::is_releasing)
                && match pending {
                    PendingAttack::Brain => true,
                    PendingAttack::Melee(_) => seen.is_some_and(|(_, foe)| {
                        let reach = puppet
                            .attack
                            .as_ref()
                            .map_or(profile.attack_range, |a| a.melee.map_or(0.0, |m| m.range));
                        (foe - eye).length() <= reach + MELEE_REACH_SLACK
                    }),
                    PendingAttack::Shoot(..) => seen.is_some(),
                };
            let mut steering = crate::ai::Steering {
                attack_allowed,
                // T09-113: a shooting series may force its own mover on the puppet while it runs.
                // T09-045: a navigation mover walks to its own waypoint instead, and a failed
                // plan stands.
                mover: match (nav_command, patrol.drive) {
                    _ if puppet.script.ai_disabled || rising => crate::movers::MoverKind::DontMove,
                    (NavCommand::Goto(_), _) => crate::movers::MoverKind::TowardsFoe,
                    (NavCommand::Stand, _) => crate::movers::MoverKind::DontMove,
                    (NavCommand::Mover, patrol_glue::Drive::Goal(_)) => {
                        crate::movers::MoverKind::TowardsFoe
                    }
                    (NavCommand::Mover, patrol_glue::Drive::Stand) => {
                        crate::movers::MoverKind::DontMove
                    }
                    (NavCommand::Mover, _) => effective_mover,
                },
                foe_seen_on_last_test: puppet.blackboard.foe_seen_on_last_test,
                band_start,
                band_end,
                next_band_distance,
                area_ratio,
                puppet_rnd,
                time_since_start: now - puppet.blackboard.mover_started,
                move_period,
                movement_goal_override,
            };
            // T09-831: a puppet tied to a place does not leave it after its foe. The marker
            // movers, a patrol and a path are not held (`ValidateAndSetGoalPoint`).
            let range = puppet.senses.allowed_moving_range;
            let mut tied = false;
            if range >= 0.0 {
                let centre = puppet
                    .moving_range
                    .centre(puppet.position, puppet.blackboard.foe);
                let held = nav_command == NavCommand::Mover
                    && match patrol.drive {
                        patrol_glue::Drive::Free | patrol_glue::Drive::Steer(_) => true,
                        patrol_glue::Drive::Goal(_) => patrol.uses_navigation,
                        patrol_glue::Drive::Stand => false,
                    };
                if held {
                    tied = steering.confine(
                        puppet.position,
                        target,
                        engagement.chase_speed,
                        dt,
                        (centre, range),
                    );
                }
            }
            // T09-044: whenever the attack pacing says an attack is due, the brain's own action
            // selection (`crate::action_select::handle_moment`, moment `Action`) decides what
            // starts: the band's `Action` list from `enemy_attacks::band_handler` (a single
            // weight-1 action until a `.cb` reader supplies real lists, T09-063), drawn with this
            // puppet's own random stream. Nothing started -> nothing fires and the pacing timer
            // restarts (`crate::ai::step_gated`).
            let situation = ai_moments::build_situation(
                puppet,
                matched,
                brain_plan
                    .as_ref()
                    .map_or(puppet.blackboard.distance_ratio, |p| p.distance_ratio),
                &MomentEnv {
                    now,
                    dt,
                    horizontal_distance,
                    melee_busy: profile.attack_cooldown,
                    puppet_rnd,
                    think_multiplier,
                    exec: &exec_ctx,
                    players: player_positions,
                    foe_position,
                    candidate_seen: seen.is_some(),
                    war,
                },
            );
            let band_handler = matched.map(|m| enemy_attacks::band_handler(m.id));
            let flying_boss = puppet.flies_free();
            let rng = puppet
                .blackboard
                .action_rng
                .get_or_insert_with(|| ActionRng::for_key(puppet.entity.to_u64()));
            let mut chosen: Option<AttackAction> = None;
            // T09-063: what the real behaviour's chosen action did, and where it may act.
            let mut executed: Option<brain::Executed> = None;
            // T09-086: the generic behaviour that just ended restarts the action timer
            // (`ResetActionTime`): the next think point is one think period away.
            if let Some(plan) = &brain_plan {
                brain::retime_think(
                    &mut puppet.ai,
                    plan,
                    puppet.blackboard.state,
                    action_tick.blocking,
                    || {
                        brain::next_think(
                            plan,
                            steering.area_ratio,
                            puppet_rnd,
                            think_multiplier,
                            &mut *rng,
                        )
                    },
                );
                if action_tick.finished {
                    puppet.ai.start_think(brain::next_think(
                        plan,
                        steering.area_ratio,
                        puppet_rnd,
                        think_multiplier,
                        &mut *rng,
                    ));
                }
                if !action_tick.blocking && puppet.moments.take_think_at_once() {
                    puppet.ai.start_think(0.0);
                }
            }
            // T09-877: a boss whose mover has a move period of its own goes to the goal it was given.
            let seldom = puppet
                .brain
                .as_ref()
                .filter(|_| flying_boss)
                .and_then(|b| b.def.states.get(usize::from(puppet.blackboard.state)))
                .filter(|state| state.holds_goals(Medium::Air));
            let held = match (seldom, target, measured) {
                (Some(state), Some(goal), Some(foe))
                    if steering.mover == crate::movers::MoverKind::TowardsFoe
                        && steering.movement_goal_override.is_none()
                        && !tied
                        && matches!(action_tick.movement, action_run::Movement::Free) =>
                {
                    let asking = crate::goal_point::Asking {
                        now,
                        at: puppet.position,
                        goal,
                        through: puppet.blackboard.foe_seen_on_last_test,
                        busy: puppet.actions.is_busy(),
                        band: matched.map(|m| m.id),
                        reach: puppet.motion.map_or(0.0, |m| m.pass_speed) * dt,
                    };
                    let apart = puppet.position.distance(foe);
                    let period = move_period.unwrap_or(0.0);
                    Some(crate::goal_point::HeldGoal::look(
                        &mut puppet.blackboard.held_goal,
                        &asking,
                        |band| state.goal_period(Medium::Air, band, apart, period),
                    ))
                }
                _ => {
                    puppet.blackboard.held_goal = None;
                    None
                }
            };
            let holds_goals = seldom.is_some();
            let step = crate::ai::step_moving(
                &mut puppet.ai,
                puppet.position,
                held.map(|way| way.point).or(target),
                &steering,
                &engagement,
                dt,
                &mut || {
                    let handlers = match (&puppet.brain, &brain_plan) {
                        (Some(b), Some(plan)) => brain::handlers(b, puppet.blackboard.state, plan),
                        _ => Handlers {
                            band: band_handler.as_ref(),
                            ..Handlers::default()
                        },
                    };
                    let handled = handle_moment(
                        handlers,
                        Moment::Action,
                        &situation,
                        &mut *rng,
                        &mut |action| match (action, &puppet.brain) {
                            (AttackAction::Behavior(index), Some(b)) => {
                                executed = brain::execute_in(
                                    b,
                                    *index,
                                    &exec_ctx,
                                    &mut puppet.actions,
                                    &situation,
                                );
                                executed.is_some()
                            }
                            _ => true,
                        },
                    );
                    if let Outcome::Action(action) = handled.outcome {
                        chosen = Some(*action);
                    }
                    // A real behaviour paces itself by its band's period graph, and a started
                    // action keeps the puppet busy for its own duration (`crate::brain` docs).
                    let next_think = brain_plan.as_ref().map(|plan| {
                        brain::next_think(
                            plan,
                            steering.area_ratio,
                            puppet_rnd,
                            think_multiplier,
                            &mut *rng,
                        )
                    });
                    crate::ai::ThinkResult {
                        started: handled.started() && chosen.is_some(),
                        next_think,
                    }
                },
            );
            let (new_position, fired) = (step.position, step.fired);
            // What actually fired is what the selection chose (the band's pre-computed
            // `pending` only paced the attack).
            let pending = match chosen {
                Some(AttackAction::Melee) => PendingAttack::Melee(
                    puppet
                        .attack
                        .as_ref()
                        .map_or(profile.attack_damage, |a| a.melee.map_or(0.0, |m| m.damage)),
                ),
                Some(AttackAction::Shoot) => {
                    let shoot = puppet.attack.as_ref().and_then(|a| a.shoot.as_ref());
                    PendingAttack::Shoot(
                        shoot.and_then(|s| s.projectile),
                        shoot.map_or(1, |s| s.blast_count),
                        shoot.and_then(|s| s.bullets),
                    )
                }
                Some(AttackAction::Behavior(_)) => {
                    if let Some(brain::Executed::ChangeState(state)) = executed {
                        // `SetDesiredState`: the next think point switches (T09-079).
                        puppet.moments.request_state(state);
                    }
                    // A swing or a series of shots is a latent behaviour of the runner now: its
                    // blows and shots come out of `action_run::finish_tick` as the animation
                    // reaches them (T09-087).
                    PendingAttack::Brain
                }
                None => pending,
            };
            if fired {
                match pending {
                    PendingAttack::Melee(damage) => {
                        events.push(AttackEvent {
                            attacker: puppet.entity,
                            kind: AttackKind::Melee { damage },
                            geometry: crate::ai::AttackGeometry::None,
                        });
                    }
                    // A first blast with bullets fires them (T09-112); one with neither a
                    // projectile nor bullets paces itself and fires nothing.
                    PendingAttack::Shoot(_, _, Some(shot)) => {
                        events.push(AttackEvent {
                            attacker: puppet.entity,
                            kind: AttackKind::Bullets { shot },
                            geometry: crate::ai::AttackGeometry::None,
                        });
                    }
                    PendingAttack::Shoot(Some(projectile), blast_count, None) => {
                        events.push(AttackEvent {
                            attacker: puppet.entity,
                            kind: AttackKind::Shoot {
                                projectile,
                                blast_count,
                            },
                            geometry: crate::ai::AttackGeometry::None,
                        });
                    }
                    PendingAttack::Shoot(None, _, None) | PendingAttack::Brain => {}
                }
            }
            // T09-086: what the actions did to the puppet (list members' blows and shots, state
            // changes, death, foe changes, sounds).
            macro_events.extend(
                action_run::finish_tick(puppet, player_positions, now, &mut events)
                    .into_iter()
                    .map(|name| (puppet.entity, name)),
            );
            if !puppet.alive {
                continue;
            }
            // T09-004: this tick's own live animation intent (`crate::puppet_anim` module docs'
            // own priority order) — knock-out was already handled above (an early `continue`), so
            // only a freshly fired attack and this tick's own locomotion speed are left.
            let fire_kind = match (fired, pending) {
                (true, PendingAttack::Melee(_)) => Some(AttackFireKind::Melee),
                (true, PendingAttack::Shoot(..)) => Some(AttackFireKind::Shoot),
                _ => None,
            };
            // T09-086: a running animation, wait, local move or list overrules the mover.
            let new_position = match action_tick.movement {
                action_run::Movement::Free | action_run::Movement::Forced(_) => new_position,
                action_run::Movement::Halt | action_run::Movement::FaceFoe => puppet.position,
                action_run::Movement::Step { by, .. } | action_run::Movement::Leap { by, .. } => {
                    puppet.position + by
                }
                action_run::Movement::Fly { to, speed } => {
                    let way = Vec3::new(to.x - puppet.position.x, 0.0, to.z - puppet.position.z);
                    let speed = speed.unwrap_or(engagement.chase_speed);
                    puppet.position + way.clamp_length_max(speed * dt)
                }
            };
            // T09-287: what the mover asks of a rolling ball, which turns to no way first.
            let mover_step = new_position - puppet.position;
            // T09-097: the body turns (`crate::facing`), and a puppet that is not facing its way
            // does not walk.
            let mut turned = 0.0;
            let mut new_position = new_position;
            let mut thrust = true;
            if !puppet.fixed_mount
                && let Some(motion) = puppet.motion
                && let Some(env) = motion.environment(puppet.medium())
            {
                let mover_looks_ahead = patrol.look_at_foe.map_or_else(
                    || brain_plan.as_ref().is_some_and(|p| !p.look_at_foe),
                    |look| !look,
                );
                let (walk, look_ahead) = match action_tick.movement {
                    action_run::Movement::Free | action_run::Movement::Forced(_) => {
                        (step.heading, mover_looks_ahead)
                    }
                    action_run::Movement::Halt => (None, mover_looks_ahead),
                    action_run::Movement::FaceFoe => (None, false),
                    action_run::Movement::Step { by, look_ahead } => (
                        Vec3::new(by.x, 0.0, by.z).try_normalize().filter(|_| {
                            Vec3::new(by.x, 0.0, by.z).length() / dt > facing::MIN_WANTED_SPEED
                        }),
                        look_ahead,
                    ),
                    action_run::Movement::Leap { by, .. } => {
                        (Vec3::new(by.x, 0.0, by.z).try_normalize(), true)
                    }
                    action_run::Movement::Fly { to, .. } => (
                        Vec3::new(to.x - puppet.position.x, 0.0, to.z - puppet.position.z)
                            .try_normalize(),
                        true,
                    ),
                };
                let walk = walk.filter(|_| {
                    !matches!(
                        action_tick.movement,
                        action_run::Movement::Free | action_run::Movement::Forced(_)
                    ) || engagement.chase_speed > facing::MIN_WANTED_SPEED
                });
                let foe = foe_position.or(target);
                let throw = source_run.and_then(spawners::SourceRun::facing);
                let look = match foe {
                    // T09-804: a source that goes on moving looks where it throws.
                    _ if throw.is_some() => facing::Look::At(throw.map_or(0.0, |t| t.0)),
                    None => facing::Look::Nothing,
                    Some(_) if look_ahead => facing::Look::Ahead,
                    Some(f) => Vec3::new(f.x - puppet.position.x, 0.0, f.z - puppet.position.z)
                        .try_normalize()
                        .map_or(facing::Look::Nothing, |d| {
                            facing::Look::At(facing::heading_of(d))
                        }),
                };
                // T09-831: at the last marker of a patrol it turns the way the marker faces.
                let look = patrol.face.map_or(look, facing::Look::At);
                let ava = brain_plan
                    .as_ref()
                    .map_or_else(VelocityAdjuster::default, |p| p.velocity);
                let yaw = facing::heading_of(puppet_forward(puppet));
                let patrol_turn = puppet.patrol.turn_multiplier();
                let input = facing::TurnInput {
                    yaw,
                    dt,
                    want: walk.map(facing::heading_of),
                    look,
                    moving_rate: env.turn_rate(true, puppet_rnd, &ava) * patrol_turn,
                    standing_rate: env.turn_rate(false, puppet_rnd, &ava) * patrol_turn,
                    allowed_angle: puppet.patrol.thrust_angle(motion.allowed_angle),
                    abilities: puppet.abilities(),
                    cone: facing::body_cone(
                        action_tick.movement,
                        look_ahead || patrol.face.is_some(),
                        motion.look_cone.to_radians(),
                    ),
                };
                // T09-858: an aircraft's turn slows as it comes round.
                let result = if motion.turn_ease > 0.0 {
                    puppet.turning.step_eased(&input, motion.turn_ease)
                } else {
                    puppet.turning.step(&input)
                };
                turned = result.turned;
                // A body in the air and a flier on its pass go on while they turn.
                let committed = matches!(
                    action_tick.movement,
                    action_run::Movement::Leap { .. }
                        | action_run::Movement::Fly { speed: None, .. }
                );
                if walk.is_some() && !result.thrust && !committed {
                    new_position = puppet.position;
                    thrust = false;
                }
            }
            // T09-105: the walk the puppet wants, before anything holds it back.
            let asked = Vec3::new(
                new_position.x - puppet.position.x,
                0.0,
                new_position.z - puppet.position.z,
            );
            // T09-253: a puppet a launch pad threw steers by this while its air window is open.
            if in_flight.contains_key(&puppet.entity) && dt > 0.0 {
                self.air_wishes.insert(puppet.entity, asked / dt);
            }
            // A fixed mount never changes place: whatever the chase mover asked for is dropped and
            // the gun turns towards the foe instead (`crate::turret`).
            let free_flight = puppet.flies_free()
                && matches!(
                    action_tick.movement,
                    action_run::Movement::Free | action_run::Movement::Forced(_)
                );
            let new_position = if puppet.fixed_mount || in_flight.contains_key(&puppet.entity) {
                // A puppet on its launch arc (`entities_flight`) is where the arc takes it: its
                // legs walking it over the ground below would be undone by
                // [`Self::step_flights`] in the same tick, metres away.
                puppet.position
            } else if free_flight {
                // T09-020b: a flying boss goes up and down too (`air` module docs).
                use crate::movers::MoverKind;
                let speed = engagement.chase_speed;
                // The behaviour's altitude over the foe's feet; the body rests on the floor the
                // foe stands on at the lowest.
                let aloft = target.zip(puppet.brain.as_ref()).and_then(|(foe, brain)| {
                    let feet = player_feet.iter().copied().min_by(|a, b| {
                        a.distance_squared(foe).total_cmp(&b.distance_squared(foe))
                    })?;
                    let height = air::wanted_height(
                        brain.def.altitude_min.as_ref(),
                        brain.def.altitude_max.as_ref(),
                        puppet.position.distance(feet),
                    )?;
                    Some((feet, height.max(-puppet.hull.bottom)))
                });
                let adjust = |point: Vec3, feet: Vec3, height: f32| {
                    let step = speed * air::MOVE_PERIOD;
                    air::adjust_altitude(puppet.position, point, feet.y, height, step)
                };
                // T09-020d: a scripted patrol flies its markers even with the AI off (Kleerofski
                // to his diamond), as the brain's patrol does not need the AI.
                let goal = match (steering.mover, steering.movement_goal_override) {
                    // T09-855: a clipped goal keeps the mover's altitude.
                    (_, Some(point)) if tied => Some((
                        aloft.map_or(point, |(feet, h)| adjust(point, feet, h)),
                        false,
                    )),
                    (_, Some(marker)) => Some((marker, puppet.patrol.air.is_some())),
                    (MoverKind::DontMove, _) => None,
                    // T09-877: it flies on only the way it faces, and brakes until it does.
                    _ if held.is_some() && !thrust => None,
                    (MoverKind::TowardsFoe, None) if held.is_some() => {
                        held.map(|way| (way.point, way.through))
                    }
                    // `CMCTowardsFoe`: at the foe, at the altitude over him, on through him.
                    (MoverKind::TowardsFoe, None) => {
                        target.map(|t| (aloft.map_or(t, |(feet, h)| adjust(feet, feet, h)), true))
                    }
                    _ => Some((
                        aloft.map_or(new_position, |(feet, h)| adjust(new_position, feet, h)),
                        false,
                    )),
                };
                let (drive, brake) = puppet.patrol_thrust();
                let thrust = puppet
                    .motion
                    .as_ref()
                    .and_then(|m| m.environment(puppet.medium()))
                    .map_or((0.0, 0.0), |env| {
                        (env.acceleration * drive, env.deceleration * brake)
                    });
                let to = match goal {
                    Some((goal, pass)) => {
                        puppet.vigour.end_coast();
                        air::fly(
                            &mut puppet.vigour,
                            puppet.position,
                            goal,
                            pass,
                            speed,
                            thrust,
                            dt,
                        )
                    }
                    None if holds_goals => {
                        puppet.vigour.brake_flight(puppet.position, thrust.1, dt)
                    }
                    None => puppet.vigour.coast(puppet.position, thrust.1, dt),
                };
                let to = if holds_goals && (tied || steering.movement_goal_override.is_none()) {
                    puppet
                        .vigour
                        .meet_level(physics, puppet.position, to, &puppet.hull)
                } else {
                    to
                };
                // A scripted flight to a marker goes where it is sent.
                if steering.movement_goal_override.is_some() && !tied && puppet.patrol.air.is_none()
                {
                    to
                } else {
                    let floor = aloft.map_or(to.y, |(feet, _)| feet.y - puppet.hull.bottom);
                    let to = Vec3::new(to.x, to.y.max(floor.min(puppet.position.y)), to.z);
                    air::keep_out(puppet.position, to, &puppet.hull, &breakables)
                }
            } else if let Some((top, accel)) = self.rides.ball_motor(puppet.params_path.as_deref())
            {
                let own_top = top;
                // T09-287: a rolling ball drives at its foe, on through him, or else the way its
                // mover or its patrol asks, at its own speed (`crate::ball_drive`).
                let from = puppet.position;
                let aim = steering.movement_goal_override.or_else(|| {
                    target.filter(|_| steering.mover == crate::movers::MoverKind::TowardsFoe)
                });
                let way = aim.map_or(mover_step, |a| a - from);
                let way = Vec3::new(way.x, 0.0, way.z).normalize_or_zero();
                let adjust = brain_plan.as_ref().map(|p| p.velocity);
                let top = top
                    * motion::puppet_speed_multiplier(puppet.motion.as_ref(), evil, enemy_speed)
                    * adjust.map_or(1.0, |v| v.speed)
                    * patrol.speed_factor;
                let accel =
                    accel * adjust.map_or(1.0, |v| v.acceleration) * puppet.patrol_thrust().0;
                let (push_damage, push_rest) =
                    self.rides.ball_push_rule(puppet.params_path.as_deref());
                puppet.vigour.note_ball(push_damage, push_rest, own_top);
                // T09-297: after a push the motor rests, and the ball rolls on as it was set going.
                let spin = if puppet.vigour.motor_resting(dt) {
                    puppet.vigour.spin()
                } else {
                    crate::ball_drive::turned(puppet.vigour.spin(), way, top, accel, dt)
                };
                let radius = (-puppet.hull.bottom).max(puppet.hull.radius.min(0.5));
                let (to, mut velocity, spin) = crate::ball_drive::roll(
                    physics,
                    (
                        self.rides.ball_surface(puppet.params_path.as_deref()),
                        &self.surfaces,
                    ),
                    self.gravity,
                    from,
                    (puppet.vigour.velocity(), spin),
                    radius,
                    dt,
                );
                let kept = if barrier_set.is_empty() {
                    to
                } else {
                    let barred = BarrierBody::puppet(barrier_modes.mode_of(puppet.entity));
                    barrier_set.constrain(from, to, &barred)
                };
                if kept != to {
                    velocity = (kept - from) / dt;
                }
                puppet.vigour.set_velocity(velocity);
                puppet.vigour.set_spin(spin);
                kept
            } else if puppet.walks_on_ground() {
                // T09-130: the feelers and the de-blocking turn the step, then the hull keeps the
                // puppet out of the barrier fields, the other puppets and the level's solid
                // things, and the floor under the place it goes to is looked for (T09-125,
                // `crate::ground`); the horizontal speed is what the animation sees.
                let mut limits = puppet.nav.settings.ground_limits(puppet.motion.as_ref());
                let hull = puppet.hull;
                let from = puppet.position;
                // A puppet on a route of the mesh is not stopped by the level's static collision
                // (`crate::hull` docs).
                // T09-020a, **stand-in**: nothing stops a boss on its path, nor turns it aside.
                // The hull taken from its model (130 m of radius for the first one) catches on
                // the arena's scenery and on every puppet around it.
                // T09-262: a boss of an ordinary size (Kleerofski) is stopped by the walls, the
                // bodies and the props as every character is.
                let free = puppet.walks_free();
                limits.huge = free;
                let statics = !free;
                let me = crate::hull::Body {
                    feet: from,
                    radius: hull.radius,
                    bottom: hull.bottom,
                    top: hull.top,
                };
                let key = puppet.entity.to_u64();
                let mut wanted = new_position - from;
                // T09-411: a swimmer on its way goes up and down too (`ground::water_drive`): to
                // the marker it is sent to, or to the feet of the foe it goes at (on a route too:
                // the route's points are on the bed). One that goes some other way, or whose action
                // moves or holds it, keeps its depth.
                if puppet.medium() == Medium::Water {
                    let marker = steering
                        .movement_goal_override
                        .filter(|_| !matches!(nav_command, NavCommand::Goto(_)));
                    let foe = target
                        .filter(|_| steering.mover == crate::movers::MoverKind::TowardsFoe)
                        .map(|t| foe_floor(t, &player_feet));
                    let own_move = matches!(
                        action_tick.movement,
                        action_run::Movement::Free | action_run::Movement::Forced(_)
                    );
                    let stays = engagement.chase_speed <= facing::MIN_WANTED_SPEED
                        || (marker.is_none()
                            && steering.mover == crate::movers::MoverKind::DontMove);
                    let vertical = match marker.or(foe) {
                        _ if !own_move => Some(0.0),
                        _ if stays => None,
                        Some(goal) if thrust => {
                            let diving = puppet.water_pose() == Some(WaterPose::Dive);
                            let (flat, vertical) = crate::ground::water_drive(
                                diving,
                                from,
                                goal,
                                engagement.chase_speed,
                            );
                            wanted *= flat;
                            Some(vertical)
                        }
                        // Still turning to its goal.
                        Some(_) => Some(0.0),
                        None => (wanted.x != 0.0 || wanted.z != 0.0).then_some(0.0),
                    };
                    puppet.ground.drive_in_water(vertical);
                }
                puppet.vigour.note_charge(wanted, dt, nominal);
                let leaping = matches!(action_tick.movement, action_run::Movement::Leap { .. });
                if let action_run::Movement::Leap { up: Some(up), .. } = action_tick.movement {
                    puppet.ground.leap(from, up);
                }
                let steered = if free || leaping {
                    wanted
                } else {
                    let walk = crate::steer::Walk {
                        at: from,
                        wanted,
                        dt,
                        acceleration: puppet
                            .motion
                            .as_ref()
                            .and_then(|m| m.environment(puppet.medium()))
                            .map_or(0.0, |env| env.acceleration),
                        touch: puppet.ground.last_touch(),
                        turns_aside: !puppet.circles(),
                    };
                    puppet
                        .steer
                        .adjust(puppet.steer_switches, &walk, &mut |probe| {
                            crate::hull::feel(physics, from, probe)
                        })
                };
                // T09-099: it gets up to its speed and skids to a stop (`crate::inertia`); a boss that nothing
                // stops and an action's own move go as they are told.
                let own_walk = !free
                    && !puppet.fixed_mount
                    && !puppet.ground.is_falling()
                    && matches!(
                        action_tick.movement,
                        action_run::Movement::Free
                            | action_run::Movement::Forced(_)
                            | action_run::Movement::Halt
                            | action_run::Movement::FaceFoe
                    );
                let env = puppet
                    .motion
                    .as_ref()
                    .and_then(|m| m.environment(puppet.medium()));
                let driven = match env {
                    Some(env) if own_walk => {
                        let ava = brain_plan
                            .as_ref()
                            .map_or_else(VelocityAdjuster::default, |p| p.velocity);
                        let (drive, brake) = puppet.patrol_thrust();
                        // T09-800: by the floor's material and slope.
                        let grip = puppet.ground.floor_contact().map_or(1.0, |(material, n)| {
                            crate::inertia::floor_grip(self.surfaces.get(material).friction, n)
                        });
                        let forces = crate::inertia::Forces {
                            drive: env.acceleration * ava.acceleration * drive * grip,
                            brake: env.deceleration * ava.deceleration * brake * grip,
                        };
                        crate::inertia::step(puppet.vigour.walk(now, dt), steered, forces, dt)
                    }
                    _ => steered,
                };
                let skids = steered.length_squared() < 1e-12 && driven != Vec3::ZERO;
                if skids {
                    limits.step_down = limits.step_down.min(crate::inertia::SKID_DROP);
                    limits.fall = limits.fall.min(crate::inertia::SKID_DROP);
                }
                // What the ramp leaves of the wanted step is not held back by anything.
                let share = if steered.length_squared() > 1e-12 {
                    driven.length() / Vec3::new(steered.x, 0.0, steered.z).length().max(1e-6)
                } else {
                    1.0
                };
                let steered = driven;
                let target = Vec3::new(from.x + steered.x, new_position.y, from.z + steered.z);
                let barred = BarrierBody::puppet_sized(
                    barrier_modes.mode_of(puppet.entity),
                    hull.radius,
                    hull.top,
                )
                .walking();
                let target = if free || barrier_set.is_empty() {
                    target
                } else {
                    barrier_set.constrain(from, target, &barred)
                };
                let target = if free {
                    target
                } else {
                    crowd.constrain(key, &me, from, target)
                };
                // What it steps up on a sloped field: at most as much as it goes along.
                let along = Vec3::new(target.x - from.x, 0.0, target.z - from.z).length();
                let ceiling = target.y.max(from.y) + crate::hull::RIDE + along;
                // T09-020f: nor does a prop (the Transformer walks into the 16-ton weight that
                // hangs from the crane of `6_5_bossarena`'s hangar and would stand there for good).
                let mut landed = puppet.ground.resolve_with(
                    &ground_env,
                    &limits,
                    (!free).then_some(crate::ground::Walls {
                        hull: &hull,
                        statics,
                    }),
                    from,
                    target,
                    dt,
                );
                // A sloped field is a floor to those it stops: the neanderthals of `1_3_village`
                // walk up the outside of the one around the village and drop over the fence.
                if !free
                    && let Some(top) = barrier_set.floor_under(landed, ceiling, &barred)
                    && top >= landed.y
                {
                    landed.y = top;
                    puppet.ground.held_by_field(landed);
                }
                crowd.moved(key, landed);
                let want = Vec3::new(wanted.x, 0.0, wanted.z).length() * share.min(1.0);
                let moved = Vec3::new(landed.x - from.x, 0.0, landed.z - from.z);
                // Its own walk only: not what a crowd or a wall pushed it on top of that.
                let own = moved.clamp_length_max(Vec3::new(steered.x, 0.0, steered.z).length());
                puppet.vigour.set_walk(own / dt, now);
                puppet.steer.note_progress(landed, want, dt);
                // T09-064: a circling puppet that a wall stopped turns round (`OnWallHit`;
                // stand-in: the wall the ground step met, `Ground::last_block`).
                if puppet.ground.last_block().is_some() {
                    if own_walk && let Some(env) = env {
                        let mass = puppet.mass.unwrap_or(crate::solid_bodies::PLAYER_MASS);
                        let by = crate::prop_push::Pusher {
                            feet: landed + Vec3::Y * hull.bottom,
                            height: hull.top - hull.bottom,
                            radius: hull.radius,
                            over: crate::hull::RIDE,
                            drive: mass * env.acceleration,
                            mass,
                        };
                        shoves.push((steered / dt, driven / dt, by));
                    }
                    puppet.circle_wall_hit(now);
                }
                landed
            } else {
                // T09-199: a flier flies in three dimensions, at the height its behaviour wants
                // over its foe, and does not fly into the players (`crate::air_flight`).
                let steered = thrust
                    && matches!(
                        action_tick.movement,
                        action_run::Movement::Free
                            | action_run::Movement::Forced(_)
                            | action_run::Movement::Fly { .. }
                    );
                let (pass, speed) = match action_tick.movement {
                    action_run::Movement::Fly { to, speed } => (Some(to), speed),
                    _ => (None, None),
                };
                let new_position = if puppet.medium() == Medium::Air {
                    let from = puppet.position;
                    let altitude = target.zip(puppet.brain.as_ref()).and_then(|(foe, brain)| {
                        let floor = foe_floor(foe, &player_feet);
                        let height = crate::air_flight::wanted_height(
                            brain.def.altitude_min.as_ref(),
                            brain.def.altitude_max.as_ref(),
                            from.distance(floor),
                        )?;
                        Some(floor.y + height.max(-puppet.hull.bottom))
                    });
                    // One that is turning to its way does not fly (T09-097), and an action's own
                    // move is its own; either still slides off a player's head.
                    let flight = crate::air_flight::Flight {
                        from,
                        step: new_position - from,
                        marker: pass.or(steering.movement_goal_override.map(|p| match altitude {
                            Some(y) if tied => Vec3::new(p.x, y, p.z),
                            _ => p,
                        })),
                        foe: target,
                        towards_foe: steering.mover == crate::movers::MoverKind::TowardsFoe,
                        altitude,
                        speed: speed.unwrap_or(engagement.chase_speed),
                        period: move_period.unwrap_or(crate::air_flight::MOVE_PERIOD),
                        dt,
                    };
                    // T09-208: the flight accelerates and brakes as the air record says.
                    let (drive, brake) = puppet.patrol_thrust();
                    let thrust = puppet
                        .motion
                        .as_ref()
                        .and_then(|m| m.environment(Medium::Air))
                        .map_or((0.0, 0.0), |env| {
                            (env.acceleration * drive, env.deceleration * brake)
                        });
                    let aim = steered.then(|| {
                        let mut aim = crate::air_flight::aim(&flight);
                        // T09-121: a pass is flown through its point, not braked for it.
                        aim.pass |= pass.is_some() || puppet.patrol.air.is_some();
                        aim
                    });
                    // T09-789: a scripted flight to a marker goes where it is sent.
                    let sent = steering.movement_goal_override.is_some()
                        && !tied
                        && pass.is_none()
                        && puppet.patrol.air.is_none();
                    // T09-870: round what is in the way, as a walker.
                    let aim = match aim {
                        Some(aim) if pass.is_none() && !sent && !puppet.flies_free() => {
                            let walk = crate::steer::Walk {
                                at: from,
                                wanted: Vec3::ZERO,
                                dt,
                                acceleration: thrust.0,
                                touch: puppet.ground.last_touch(),
                                turns_aside: !puppet.circles(),
                            };
                            let switches = puppet.steer_switches;
                            Some(air::steer_round(
                                &mut puppet.steer,
                                switches,
                                aim,
                                walk,
                                &mut |probe| crate::hull::feel(physics, from, probe),
                            ))
                        }
                        other => other,
                    };
                    // T09-250: one with nowhere to fly to keeps what a launcher gave it.
                    let coasting = puppet.vigour.is_coasting();
                    // T09-100: an aircraft flies by its three motors, and brakes when it may not
                    // fly on; a step of its action's own stays one.
                    let motors = self
                        .rides
                        .air_motors(puppet.params_path.as_deref())
                        .filter(|_| steered || new_position == from);
                    let flown = if let Some(motors) = motors {
                        let drive = crate::air_flight::Drive {
                            to: aim,
                            yaw: facing::heading_of(puppet_forward(puppet)) + turned,
                            strafes: puppet.abilities() & crate::motion::MA_CAN_STRAFE_H != 0,
                            thrust: (drive, brake),
                            slowing: false,
                        };
                        // Thrown by a launcher (T09-250), it is steered or braked on from that velocity.
                        puppet.vigour.end_coast();
                        let radius = puppet.motion.map_or(0.0, |m| m.steer_radius);
                        let adjust = puppet.motion.and_then(|m| m.steer_limit);
                        let adjust = adjust.map(|limit| (limit, turned));
                        puppet
                            .vigour
                            .fly_motors(&motors, from, &drive, radius, adjust, dt)
                    } else if let Some(aim) = aim.filter(|a| a.speed > 0.0 || !coasting) {
                        puppet.vigour.end_coast();
                        air::fly(
                            &mut puppet.vigour,
                            from,
                            aim.point,
                            aim.pass,
                            aim.speed,
                            thrust,
                            dt,
                        )
                    } else if holds_goals && new_position == from {
                        puppet.vigour.brake_flight(from, thrust.1, dt)
                    } else {
                        puppet.vigour.coast(new_position, thrust.1, dt)
                    };
                    // T09-514: what an aircraft asked of this step, before the players' bodies
                    // cut it, is the speed its contact kick goes by (a flying boss kicks by
                    // `entities_air`'s own rule).
                    if !puppet.flies_free() {
                        puppet.vigour.note_charge(flown - from, dt, nominal);
                    }
                    let me = crate::hull::Body {
                        feet: from,
                        radius: puppet.hull.radius,
                        bottom: puppet.hull.bottom,
                        top: puppet.hull.top,
                    };
                    let clear = crowd.keep_flier_out(puppet.entity.to_u64(), &me, from, flown);
                    // T09-208: the standing breakable things stop an aircraft as they stop a
                    // flying boss, but for its scripted flight to a marker.
                    let kept = if sent {
                        clear
                    } else {
                        air::keep_out(from, clear, &puppet.hull, &breakables)
                    };
                    if kept != clear {
                        puppet.vigour.hold_flight(clear, kept);
                    }
                    let kept = match target {
                        Some(foe) if pass.is_some() || puppet.patrol.air.is_some() => {
                            let floor = foe_floor(foe, &player_feet).y - puppet.hull.bottom;
                            crate::air_pass::above_floor(from.y, kept, floor)
                        }
                        _ => kept,
                    };
                    // T09-740: the level stops an aircraft (`air` module docs).
                    if holds_goals && !sent {
                        puppet.vigour.meet_level(physics, from, kept, &puppet.hull)
                    } else if sent || puppet.flies_free() {
                        kept
                    } else {
                        let (at, wall, touch) = air::meet_level(physics, from, kept, &puppet.hull);
                        puppet.ground.note_touch(touch);
                        if let Some(wall) = wall {
                            if wall.triangle.is_some_and(|t| scenery.never_breaks(t))
                                && puppet.dies_on(wall.normal, (flown - from) / dt, nominal)
                            {
                                crashed.push(puppet.entity);
                            }
                            puppet.vigour.slide_flight(wall.normal);
                        }
                        at
                    }
                } else {
                    new_position
                };
                if barrier_set.is_empty() {
                    new_position
                } else {
                    barrier_set.constrain(
                        puppet.position,
                        new_position,
                        &BarrierBody::puppet(barrier_modes.mode_of(puppet.entity)),
                    )
                }
            };
            let speed = if dt > 0.0 {
                Vec3::new(
                    new_position.x - puppet.position.x,
                    0.0,
                    new_position.z - puppet.position.z,
                )
                .length()
                    / dt
            } else {
                0.0
            };
            let run_threshold = puppet_anim::run_threshold_of(puppet, profile.chase_speed);
            // T09-732: a puppet wedged in a crowd stands.
            let stands = puppet.walks_on_ground() && puppet.steer.stands();
            puppet.anim = puppet_anim::with_turn(
                puppet_anim::resolve_intent(
                    false,
                    fire_kind,
                    if stands { 0.0 } else { speed },
                    run_threshold,
                ),
                turned,
            );
            if let Some(clip) = puppet.actions.animation() {
                puppet.anim = AnimIntent::Scripted;
                puppet.slot_shows.advance(
                    clip,
                    puppet.actions.animation_play(),
                    puppet.actions.animation_events(),
                    dt,
                );
            } else {
                puppet.slot_shows.stop();
            }
            if puppet.fixed_mount {
                // T09-225: the gun speeds up and slows down at its record's acceleration, and
                // tilts towards what it aims at (the foe's shoot target).
                if let Some(target) = target {
                    let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
                    let rate = puppet.turn_rate.unwrap_or(crate::turret::DEFAULT_TURN_RATE);
                    let accel = puppet.gun_accel.unwrap_or((f32::INFINITY, f32::INFINITY));
                    if let Some(turned) = crate::turret::aimed_spin(
                        rotation,
                        puppet.position,
                        target,
                        rate,
                        accel,
                        &mut puppet.gun,
                        dt,
                    ) {
                        let transform =
                            Transform::new(turned.to_array(), puppet.position.to_array());
                        if self
                            .model
                            .set_world_transform(puppet.entity, transform)
                            .is_ok()
                        {
                            puppet.model_transform =
                                Mat4::from_rotation_translation(turned, puppet.position);
                        }
                    }
                    if let Some(pitch) = crate::turret::pitch_towards(eye, target) {
                        puppet.gun.tilt_towards(pitch, rate, accel, dt);
                    }
                } else {
                    puppet.gun.stop();
                }
            }
            if !puppet.fixed_mount {
                // A puppet that wants to walk and gets nowhere at all stands.
                // T09-732: nor does one that is wedged in a crowd or against a wall, which gets next to
                // nothing of what it asks for, run on the spot.
                let walking =
                    speed > facing::MIN_WANTED_SPEED && asked.length_squared() > 0.0 && !stands;
                let step = Movement {
                    speed: if walking { asked.length() / dt } else { 0.0 },
                    relative: facing::wrap(
                        facing::heading_of(asked)
                            - facing::heading_of(puppet_forward(puppet))
                            - turned,
                    ),
                    turn_rate: turned / dt,
                };
                // T06-037: the moving sounds go by what the mover asked, not by the place gained.
                puppet
                    .vigour
                    .note_wish(if dt > 0.0 { asked.length() / dt } else { 0.0 });
                animate_movement(puppet, &self.anims.puppet_clips, step, dt);
            }
            let before = puppet.position;
            place_puppet(&mut self.model, puppet, new_position, turned);
            // T09-513: an aircraft leans into what it flies.
            if let Some(lean) = self.rides.air_lean(puppet.params_path.as_deref()) {
                let velocity = if dt > 0.0 {
                    (puppet.position - before) / dt
                } else {
                    Vec3::ZERO
                };
                lean_puppet(&mut self.model, puppet, &lean, velocity, self.gravity, dt);
            }
        }
        // T09-450: the pose the puppets' own clips give their bones, for what a shot meets.
        // T09-871: the upper body is turned first, so that what a shot meets is where it is seen.
        self.turn_looks(now);
        self.follow_bones(dt);
        for (entity, animation) in moment_swings {
            self.land_moment_swing(entity, &animation);
        }
        for at in empty_clicks {
            self.click_empty(at);
        }
        // T09-086: `CBAThrowMacroEvent`: the named event, with the puppet as its object.
        self.crash_aircraft(&crashed);
        self.shove_props(&shoves, dt, physics);
        for (entity, name) in macro_events {
            self.send_event_after(
                GameEvent::Named {
                    name,
                    object: Some(entity),
                },
                0.0,
            );
        }
        // T07-061: what each puppet stands on now, for the next tick's carry.
        self.note_puppet_riders();
        self.note_puppet_door_riders();
        events
    }
}

/// What a puppet's movement step did, as its animation sees it (T09-105).
#[derive(Clone, Copy, Debug, Default)]
struct Movement {
    /// The speed over the ground it wants, metres per second; 0 when it does not move.
    speed: f32,
    /// The heading of the walk seen from the body's, radians, positive to the left.
    relative: f32,
    /// How fast the body turns, radians per second, positive to the left.
    turn_rate: f32,
}

/// The pose (`moving_anim::pose`) `puppet`'s body is in: the one a script forces, else what its
/// medium and movement make it.
pub(crate) fn body_pose(puppet: &PuppetRuntime) -> i32 {
    let status = &puppet.actions.status;
    status.forced_pose.map_or_else(
        || match puppet.medium() {
            // T09-131: a land puppet in the air (walked off a ledge, jumped, thrown) is in the
            // fall pose.
            Medium::Land if puppet.on_arc || puppet.ground.in_fall_pose() => {
                moving_anim::pose::FALL
            }
            Medium::Land if status.crouching() => moving_anim::pose::CROUCH,
            Medium::Land => moving_anim::pose::STAND,
            Medium::Air => moving_anim::pose::FLY,
            Medium::Water if puppet.water_pose() == Some(WaterPose::Dive) => {
                moving_anim::pose::DIVE
            }
            Medium::Water => moving_anim::pose::SWIM,
        },
        |p| p as i32,
    )
}

/// What `puppet`'s moving-animation scheme is asked, going `direction` at the speed class `speed`.
fn moving_selector(puppet: &PuppetRuntime, direction: i32, speed: i32) -> moving_anim::Selector {
    let status = &puppet.actions.status;
    moving_anim::Selector {
        pose: body_pose(puppet),
        direction,
        speed,
        readiness: i32::from(puppet.blackboard.foe.is_some()),
        shield: status.shield as i32,
        emotion: status.emotion as i32,
        // The tools attached to it, in the order taken (the chooser looks at four).
        tools: puppet
            .tools
            .tools
            .iter()
            .map(|t| t.spec.id.clone())
            .collect(),
    }
}

/// The clip `puppet` falls dead with, and its length (T09-190).
fn death_clip_of(
    puppet: &PuppetRuntime,
    clips: &BTreeMap<String, (Arc<crate::model_clips::ModelClips>, f32)>,
) -> Option<(String, f32)> {
    let (clips, _) = clips.get(puppet.model_params()?)?;
    let yaw = facing::heading_of(puppet_forward(puppet));
    let direction = moving_anim::fall_direction(puppet.death_push, yaw);
    let wanted = moving_selector(puppet, direction, puppet.locomotion.class());
    moving_anim::death_clip(clips, &wanted, puppet.entity.to_u64())
}

/// Choose and advance `puppet`'s movement animation from its model's moving-animation scheme.
fn animate_movement(
    puppet: &mut PuppetRuntime,
    clips: &BTreeMap<String, (Arc<crate::model_clips::ModelClips>, f32)>,
    movement: Movement,
    dt: f32,
) {
    let Some((clips, _)) = puppet.model_params().and_then(|p| clips.get(p)) else {
        return;
    };
    let medium = puppet.medium();
    let slow_limit = puppet
        .motion
        .and_then(|m| m.environment(medium).map(|e| e.slow_limit))
        .unwrap_or(moving_anim::DEFAULT_SLOW_LIMIT);
    // A crouching puppet that walks again leaves the crouch: its next desired velocity replaces
    // the downward one at once (the original keeps the pose 0.25 s after a jump only, and none
    // jumps here while crouching; it halves the animation speed of a crouching walker, which a
    // puppet that leaves the crouch to walk never is).
    if movement.speed > 0.0 && puppet.actions.status.crouching() {
        puppet.actions.status.desired_tempo = None;
    }
    let direction = if movement.speed > 0.0 {
        moving_anim::walking_direction(facing::quadrant(movement.relative, puppet.abilities()))
    } else {
        moving_anim::standing_direction(movement.turn_rate)
    };
    let wanted = moving_selector(puppet, direction, moving_anim::speed::IDLE);
    let step = moving_anim::Step {
        speed: movement.speed,
        slow_limit,
        // The whole size: a bigger body covers more ground with one step.
        stretch: puppet.puppet_stretch(),
        dt,
    };
    let seed = puppet.entity.to_u64();
    // T09-020g: the parts the upper-body override for this state moves (the Pyramid opens its
    // doors on its crystal when frightened), chosen as it is drawn. Only a body with armour of
    // its own has them: the rest are hit at rest, as before.
    let chain = clips.moving_schemes();
    let body = puppet
        .tools
        .has_armour()
        .then(|| moving_anim::choose(chain, &wanted))
        .flatten()
        .and_then(|all| moving_anim::choose_body(chain, &wanted, all))
        .map(|b| b.animation.as_str());
    let target = body.filter(|clip| !clips.moved_parts(clip).is_empty());
    puppet.open_towards(clips, target, dt);
    // T09-325: a change between stand and crouch plays the scheme's pose-change clip first.
    if !puppet.locomotion.follow_pose(clips, &wanted, step, seed) {
        puppet.locomotion.update(clips, wanted, step, seed);
    }
}

impl PuppetRuntime {
    /// Take the override clip `target` (none: close) `dt` seconds further, and move the parts'
    /// hulls with it (T09-270).
    fn open_towards(
        &mut self,
        clips: &crate::model_clips::ModelClips,
        target: Option<&str>,
        dt: f32,
    ) {
        if self.opening_clip.as_deref() != target {
            self.opening_from = self.opening_clip.take();
            self.opening_clip = target.map(str::to_string);
            self.opening_for = 0.0;
        }
        self.opening_for += dt;
        let weight = self.opening_weight();
        let parts =
            |clip: &Option<String>| clip.as_deref().map_or(&[][..], |c| clips.moved_parts(c));
        self.moved_parts = crate::model_clips::blend_moved(
            parts(&self.opening_from),
            parts(&self.opening_clip),
            weight,
        );
        if weight >= 1.0 {
            self.opening_from = None;
        }
    }

    /// How far the change to [`Self::opening_clip`] has come, 0 to 1.
    #[must_use]
    pub fn opening_weight(&self) -> f32 {
        (self.opening_for / crate::model_clips::OPENING_LERP).clamp(0.0, 1.0)
    }
}

/// Move `puppet` to `new_position` and turn it by `turned` radians about the vertical axis, in its
/// own record and in the entity model; nothing happens when it neither moves nor turns.
fn place_puppet(
    model: &mut EntityModel<SimpleWorld>,
    puppet: &mut PuppetRuntime,
    new_position: Vec3,
    turned: f32,
) {
    if new_position == puppet.position && turned == 0.0 {
        return;
    }
    let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
    let rotation = (Quat::from_rotation_y(turned) * rotation).normalize();
    let transform = Transform::new(rotation.to_array(), new_position.to_array());
    if model.set_world_transform(puppet.entity, transform).is_ok() {
        puppet.position = new_position;
        puppet.model_transform = Mat4::from_rotation_translation(rotation, new_position);
    }
}

/// An aircraft that flew at `velocity` this tick leans as its file says and is drawn so (T09-513,
/// [`crate::air_lean`]).
fn lean_puppet(
    model: &mut EntityModel<SimpleWorld>,
    puppet: &mut PuppetRuntime,
    lean: &crate::air_lean::AirLean,
    velocity: Vec3,
    gravity: f32,
    dt: f32,
) {
    if !puppet.alive {
        return;
    }
    let yaw = facing::heading_of(puppet_forward(puppet));
    lean.step(puppet.vigour.lean_mut(), velocity, yaw, gravity, dt);
    let rotation = puppet.vigour.lean_mut().rotation(yaw).normalize();
    let (_, current, _) = puppet.model_transform.to_scale_rotation_translation();
    if current.angle_between(rotation) < 1e-5 {
        return;
    }
    let transform = Transform::new(rotation.to_array(), puppet.position.to_array());
    if model.set_world_transform(puppet.entity, transform).is_ok() {
        puppet.model_transform = Mat4::from_rotation_translation(rotation, puppet.position);
    }
}

/// A puppet that does not walk this tick (a passive one, one that is knocked out) still settles on
/// the floor under it and falls when it has none (T09-125, [`crate::ground`]).
fn settle_in_place<S: SpatialQuery>(
    model: &mut EntityModel<SimpleWorld>,
    puppet: &mut PuppetRuntime,
    env: &crate::ground::GroundEnv<'_, S>,
    dt: f32,
) {
    if !puppet.walks_on_ground() || puppet.ground.is_settled_at(puppet.position) {
        return;
    }
    let limits = puppet.nav.settings.ground_limits(puppet.motion.as_ref());
    let at = puppet
        .ground
        .resolve(env, &limits, puppet.position, puppet.position, dt);
    place_puppet(model, puppet, at, 0.0);
}

/// The unit horizontal direction a puppet faces (its model's own forward, the negative Z axis).
pub(crate) fn puppet_forward(puppet: &PuppetRuntime) -> Vec3 {
    let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
    let forward = rotation * Vec3::NEG_Z;
    Vec3::new(forward.x, 0.0, forward.z)
        .try_normalize()
        .unwrap_or(Vec3::NEG_Z)
}

/// The distance from `point` to the segment from `a` to `b`.
fn distance_to_segment(point: Vec3, a: Vec3, b: Vec3) -> f32 {
    let along = b - a;
    let t = if along.length_squared() > 1e-12 {
        ((point - a).dot(along) / along.length_squared()).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + along * t - point).length()
}

/// Whom the leaping `puppet`, carried along `way`, touches: the living players, who stand on
/// `player_feet`, and the other puppets' `bodies` but those `untouched`.
fn leap_touch(
    puppet: &PuppetRuntime,
    way: Vec3,
    player_feet: &[Vec3],
    bodies: &BTreeMap<EntityId, crate::enemy_bullets::PlayerBody>,
    untouched: &BTreeSet<EntityId>,
) -> Option<crate::charge::Touch> {
    use crate::charge::Near;
    use crate::foe::Foe;
    let hull = puppet.hull;
    let players = player_feet.iter().enumerate().map(|(i, &feet)| Near {
        who: Foe::Player(i),
        feet,
        height: crate::hull::PLAYER_HEIGHT,
        reach: hull.radius + crate::hull::PLAYER_RADIUS,
    });
    // A pack's bodies stand a little inside each other (`CROWD_SPACING`): nearer is a touch.
    let puppets = bodies
        .iter()
        .filter(|(id, _)| **id != puppet.entity && !untouched.contains(id))
        .map(|(id, body)| Near {
            who: Foe::Puppet(*id),
            feet: body.feet,
            height: body.height,
            reach: (hull.radius + body.radius) * crate::hull::CROWD_SPACING,
        });
    crate::charge::touched(
        puppet.position + Vec3::Y * hull.bottom,
        hull.top - hull.bottom,
        way,
        puppet.blackboard.foe,
        players.chain(puppets),
    )
}

/// Whether nothing blocks the straight line from `from` to `to`, not even another puppet
/// (`CanSeeFoe`'s line of sight, T09-087); `own_collider` is left out of the cast.
/// The floor under a flier's foe (T09-199): the feet of the player standing under `foe`, or the
/// point itself for a foe that is not a player.
fn foe_floor(foe: Vec3, player_feet: &[Vec3]) -> Vec3 {
    player_feet
        .iter()
        .copied()
        .filter(|feet| Vec3::new(feet.x - foe.x, 0.0, feet.z - foe.z).length() < 1.0)
        .filter(|feet| feet.y <= foe.y)
        .min_by(|a, b| a.distance_squared(foe).total_cmp(&b.distance_squared(foe)))
        .unwrap_or(foe)
}

fn clear_line<S: SpatialQuery>(
    physics: &S,
    from: Vec3,
    to: Vec3,
    own_collider: ColliderId,
) -> bool {
    let delta = to - from;
    let distance = delta.length();
    if distance <= 1e-3 {
        return true;
    }
    ss2_physics::ballistics::ray_hit(
        physics,
        from,
        delta / distance,
        distance,
        &ss2_physics::ballistics::ignore_collider(Some(own_collider)),
    )
    .is_none()
}

impl GameplayWorld {
    /// Test-only: how many quiet puppets coast on this tick (T09-017b, [`crate::think_rate`]).
    #[cfg(test)]
    pub(crate) fn coasting_for_test(&self) -> usize {
        self.think_gate.coasting()
    }

    /// Test-only: `crate::macros::MacroHost::call` through the real [`macro_glue::WorldHost`]
    /// (T09-071), for a hand-built case that does not want to boot a whole macro program just to
    /// reach one call (`IsInside`/`GetLastActivator`'s own tests).
    #[cfg(test)]
    pub(crate) fn call_macro_for_test(
        &mut self,
        target: MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        macro_glue::call_for_test(self, target, name, args)
    }

    /// Test-only: `crate::macros::MacroHost::action` through the real [`macro_glue::WorldHost`]
    /// (T07-012), for a hand-built script action without booting a whole macro program.
    #[cfg(test)]
    pub(crate) fn action_for_test(
        &mut self,
        target: MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> crate::macros::ActionOutcome {
        macro_glue::action_for_test(self, target, name, args)
    }
}

#[cfg(test)]
#[path = "entities_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "entities_size_tests.rs"]
mod size_tests;

#[cfg(test)]
#[path = "entities_loose_tests.rs"]
mod loose_tests;
