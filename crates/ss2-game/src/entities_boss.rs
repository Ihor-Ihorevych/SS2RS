//! What a boss arena's scripts ask of the boss and of the fight around it (roadmap T09-020a: the
//! Kwongo arena, `docs/re/bosses.md`; the behaviour of the original's `CPuppetEntity`,
//! `CBrainEntity` and `CWorldInfoEntity` script functions read in the decompiled game code).
//!
//! * `RegisterBoss`: the world's boss. A registered boss ignores an **instant kill** (so the
//!   `DropDead` the arena sends to every evil character spares it).
//! * `macDisableAI`/`macEnableAI`: the brain neither looks nor acts. `LoseFoe`, and
//!   `macSetThreatSensitivity`: the senses' level by its name ([`Sensitivity::from_name`]);
//!   "Dead horse" is no senses at all.
//! * `PlaySchemeSound`: a sound of the model's scheme, queued with the behaviours' own.
//! * `ChangeState`, `ExecuteAIMoment` (a named moment of the placed puppet's own handler) and
//!   `macNotifyIdle` (an `Idle` event once the brain runs nothing).
//! * `macSetEmotionState` (T09-020g): a legged puppet's emotion by its name (`Frightened`,
//!   `Normal`, `Brave`, `Enrage`, `Charge`), which its moving-animation scheme reads.
//! * `macEnableMovingAbility`/`macDisableMovingAbility` (T09-020d): one bit of the puppet's moving
//!   abilities, by its name; `Flying` puts a legged puppet in the air.
//! * `macSetPlacementEntity`, `macSetPlacement`, `macGetAttachmentAbsolutePlacement` (as of the
//!   last clip event of the puppet), `macGetFoe`, `macInflictDamage`, `DropDead`,
//!   `PauseSpawning`, and `macTeleport` (a puppet is placed like `macSetPlacementEntity` and, as
//!   the player, turns to face the marker's way, T09-020f).
//! * The `CSamMacroEvent`s of a clip a script plays (`LeftFistDown`, `RightFistDown`).
//! * The balistas: `macDrawTool` and `macThrowToolAtTargetEntity` with their `ToolDrawn` and
//!   `ToolThrown`; the shot itself is a [`ToolThrow`] the play session launches.
//! * The Simbas of `1_2` (T09-213): the same two calls with a tool whose entity creator makes an
//!   item (`CBaseItemToolEntityCreator`: shells, a medium health, the double shotgun). The
//!   thrown tool becomes that item ([`ThrownTool::Item`]), launched at the target with the throw
//!   description the script names (`docs/re/puppet-attacks.md` section 8), so the player can
//!   pick it up.
//!
//! The draw and the throw of a tool whose file was read are the tool state machine's
//! (T09-215, `crate::puppet_tools`): its animations, `ToolDrawn` and `ToolThrown` at their
//! events, the throw from the hand.
//!
//! **Stand-ins**: the draw and the throw of a tool whose file could not be read take
//! [`TOOL_SECONDS`] each. The look target `macSetLookTarget` sets (T09-267, [`LookTarget`]) is what a
//! blow needs and what the upper body follows (T09-103). In
//! `GameplayWorld` a registered boss is also neither knocked back nor stopped on its path (by a
//! prop neither, T09-020f).

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_cb::MomentHandler;
use ss2_format_ep::{ParamObject, ParamValue};
use ss2_sim::record::{Record, RecordValue};
use ss2_sim::{EntityId, Transform};
use ss2_vfs::{Vfs, VfsPath};

use super::{GameplayWorld, TRIGGER_TICK_HZ, place_puppet, player_entity_id};
use crate::aim::AimGraph;
use crate::foe::Foe;
use crate::macros::{ActionOutcome, MacroValue};
use crate::projectile::{DamageHit, DamageTarget, DamageType, ProjectileClass};
use crate::senses::Sensitivity;
use crate::triggers::GameEvent;

/// How long drawing a tool takes, and how long throwing it takes.
pub const TOOL_SECONDS: f32 = 0.5;

/// What scripts have made of one puppet.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ScriptState {
    /// `macMarkAsMiniBoss` (`PNF_MINI_BOSS`): a health bar stands over it (T09-817).
    pub mini_boss: bool,
    /// `macDisableAI`.
    pub ai_disabled: bool,
    /// `macSetThreatSensitivity("Dead horse")`: senses nothing.
    pub deaf: bool,
    /// `macNotifyIdle`: an `Idle` event is owed.
    pub notify_idle: bool,
    /// `macNotifyAIEnabled` (T09-259): an `AIEnabled` event is owed once the AI is on.
    pub notify_ai_enabled: bool,
    /// `ExecuteAIMoment`: the named moment to run when the brain can.
    pub forced_moment: Option<String>,
    /// The placed puppet's own moment handler.
    pub instance: Option<Arc<MomentHandler>>,
    /// The registered boss: instant kills do nothing.
    pub boss: bool,
    /// A script set the health (`macSetHealth`).
    pub health_set: bool,
    /// `macAllowRecharging(false)`: its healing does not run.
    pub no_recharge: bool,
    /// `macSetPrimaryAmmo`/`macSetSecondaryAmmo` (T09-168): the shots left of the attacks the
    /// primary and the secondary fire keys start; `None` (the original's -1, the default) for no
    /// limit.
    pub ammo: [Option<i64>; 2],
    /// `macSetMaxAltitude` (T09-168): above this height an aircraft does not climb; `None` (the
    /// default) for no limit.
    pub max_altitude: Option<f32>,
    /// `GetLastDamage` (T09-020e): the points the last hit that hurt it took, after every
    /// multiplier and at least 1 (the original's `OnReceiveDamage`); 0 before any.
    pub last_damage: i64,
    /// `macSetLookTarget` (T09-267): the look target a script set, until the brain takes or loses
    /// a foe ([`super::PuppetRuntime::look_target`]).
    pub look: Option<ScriptLook>,
}

/// A look target a script set (`macSetLookTarget`, T09-267), with the foe the brain had then.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ScriptLook {
    /// The entity looked at; `None`: the script cleared the look target (`NULL`).
    pub target: Option<EntityId>,
    /// The brain's foe when the script set it, and when that foe was assigned.
    foe: Option<(Foe, f32)>,
}

/// What a puppet looks at (`en_henLookTarget`, T09-267): its foe, or what a script named.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LookTarget {
    /// The brain's foe: taking a foe makes it the look target (`OnFoeAssigned`).
    Foe(Foe),
    /// An entity a script named (`macSetLookTarget`): a house the Transformer smashes.
    Entity(EntityId),
}

impl super::PuppetRuntime {
    /// The brain's foe and when it was assigned.
    fn foe_key(&self) -> Option<(Foe, f32)> {
        self.blackboard
            .foe
            .map(|foe| (foe, self.blackboard.foe_assigned_at))
    }

    /// The puppet's look target (`en_henLookTarget`): the original's brain sets it to the foe
    /// when it assigns one and clears it when it loses it (`OnFoeAssigned`, `OnFoeLost`), and
    /// `macSetLookTarget` sets it to whatever the script names, until the foe changes. A melee
    /// blow lands only while there is one (`docs/re/puppet-attacks.md` section 7 step 1: the
    /// puppet's "target entity" is this member).
    #[must_use]
    pub fn look_target(&self) -> Option<LookTarget> {
        match self.script.look {
            Some(look) if look.foe == self.foe_key() => look.target.map(LookTarget::Entity),
            _ => self.blackboard.foe.map(LookTarget::Foe),
        }
    }

    /// `macSetLookTarget(target)`.
    pub(crate) fn set_look_target(&mut self, target: Option<EntityId>) {
        self.script.look = Some(ScriptLook {
            target,
            foe: self.foe_key(),
        });
    }
}

/// What a tool (`.ctl`) a script throws becomes: its entity creator.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ThrownTool {
    /// A projectile (the balistas' bolts).
    Projectile(ProjectileClass),
    /// An item pickup (`CBaseItemToolEntityCreator`): the item's entity class (the creator's
    /// properties class with `Properties` turned into `Entity`, `SShellsItemEntity`) and the
    /// tool's model, which the item shows.
    Item {
        /// The item's entity class.
        class: String,
        /// The model the item shows (`ct_pmcModel`).
        model: Option<String>,
    },
}

/// A tool a character was told to throw at a target, for the play session to launch.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ToolThrow {
    /// The thrower.
    pub from: EntityId,
    /// What it throws at.
    pub target: EntityId,
    /// The tool's file (`.ctl`).
    pub tool: String,
    /// What the tool becomes.
    pub what: ThrownTool,
    /// The throw description the script named (`ThrowItem`), if any.
    pub description: Option<String>,
    /// Where it leaves the hand (T09-215: the tool's attachment at the throw clip's detach
    /// event); `None`: the session's stand-in, below the eyes.
    pub origin: Option<Vec3>,
    /// The size of what an item creator makes of it: the tool's stretch, times its owner's when
    /// the tool says so (T09-818).
    #[serde(default = "unstretched")]
    pub stretch: f32,
}

fn unstretched() -> f32 {
    1.0
}

/// A macro event of a clip: its time in seconds, its name and the places of the model's
/// attachments then.
pub(super) type ClipMoment = (f32, String, Vec<(String, Vec3)>);

/// What a script does to a fight, owed until its time.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
enum Due {
    Event(EntityId, String),
    /// A clip's macro event, with where the model's attachments are (world space) then.
    ClipEvent(EntityId, String, Vec<(String, Vec3)>),
    Throw(Box<ToolThrow>),
    /// A blow of a swing a script ordered (T09-198), as a save from before T09-871 has it.
    Swing(ScriptBlow),
    /// The same with the spine bones its arm hangs on (T09-871).
    ArmSwing(ScriptBlow, Vec<crate::spine_look::Joint>),
}

/// A blow of a scripted swing whose time has come (`crate::play`, T09-198).
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct ScriptBlow {
    pub(crate) attacker: EntityId,
    pub(crate) damage: f32,
    pub(crate) blow: crate::enemy_attacks::Blow,
}

/// The brain and the clips of a puppet that carries its own moment handler (T09-095).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Orders {
    brain: crate::brain::PuppetBrain,
    clips: Option<crate::model_clips::SharedClips>,
}

/// The world's side of the boss scripts.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct BossWorld {
    /// Blows of scripted swings for the session to land.
    blows: Vec<ScriptBlow>,
    registered: Option<(EntityId, String)>,
    /// What the tools the scripts name become when thrown, by path.
    tools: BTreeMap<String, ThrownTool>,
    /// Every tool the level's scripts name.
    tool_paths: Vec<String>,
    due: Vec<(u64, Due)>,
    attachments: BTreeMap<EntityId, Vec<(String, Vec3)>>,
    throws: Vec<ToolThrow>,
    player_damage: Vec<(u32, f32)>,
    /// The health a script's `macSetHealth` gave a player, not yet applied (T09-773).
    player_health: Vec<(u32, f32)>,
    /// The players a script made invulnerable (`BeInvulnerable`, T09-773).
    player_invulnerable: std::collections::BTreeSet<u32>,
    /// The speed kicks have thrown the player off with, not yet applied.
    player_push: Vec<(u32, Vec3)>,
    /// Where a script's `macTeleport` put the player: the feet and the way to face.
    player_teleport: Vec<(u32, Vec3, Vec3)>,
    /// A script sent the players to the current chapter (T09-534).
    chapter_teleport: bool,
    /// `macResetWorldToCurrentChapter` ran and the session has not restarted the chapter yet.
    chapter_reset: bool,
    killed: usize,
    /// The moment handlers the level stores, by object id (T09-095).
    handlers: BTreeMap<u32, Arc<MomentHandler>>,
    /// What [`GameplayWorld::resolve_enemy_attacks`] made of those the spawners' templates name.
    orders: BTreeMap<u32, Orders>,
}

/// The bit of the `MoveAbilities` flag a script names, by the name the game shows or its own.
fn moving_ability(name: &str) -> Option<u32> {
    Some(match name {
        "Walking" | "MA_WALK" => crate::motion::MA_WALK,
        "Flying" | "MA_FLY" => crate::motion::MA_FLY,
        "Diving" | "MA_SWIM" => crate::motion::MA_SWIM,
        "Can strafe horizontally" | "MA_CANSTRAFEH" => crate::motion::MA_CAN_STRAFE_H,
        "Can strafe vertically" | "MA_CANSTRAFEV" => 16,
        "Can move backwards" | "MA_CANMOVEBACKWARD" => crate::motion::MA_CAN_MOVE_BACKWARD,
        _ => return None,
    })
}

/// Put `puppet` at `at` turned as `rotation`, in its own record and in the entity model.
fn set_puppet_placement(
    model: &mut ss2_sim::EntityModel<ss2_sim::SimpleWorld>,
    puppet: &mut super::PuppetRuntime,
    at: Vec3,
    rotation: Quat,
) {
    let transform = Transform::new(rotation.to_array(), at.to_array());
    if model.set_world_transform(puppet.entity, transform).is_ok() {
        puppet.position = at;
        puppet.model_transform = ss2_core::math::Mat4::from_rotation_translation(rotation, at);
    }
}

/// `CharacterEmotion` of a `macSetEmotionState` name (`None`: the argument was left out).
pub(crate) fn emotion_of(name: Option<&str>) -> u32 {
    match name {
        Some("Frightened") => 0,
        Some("Brave") => 2,
        Some("Enrage") => 3,
        Some("Charge") => crate::action_run::EMOTION_CHARGE,
        _ => crate::action_run::EMOTION_NORMAL,
    }
}

/// The `CAIMomentHandler` a puppet's record refers to.
fn handler_ref(record: &Record) -> Option<u32> {
    record
        .members
        .iter()
        .filter(|m| m.name == "en_hmhMomentHandler" || m.name == "ep_hmhMomentHandler")
        .find_map(|m| match m.value {
            RecordValue::Ref(Some(id)) => Some(id),
            _ => None,
        })
}

/// `look` (heading and pitch) raised by `added` radians; a puppet that looks at nothing raises it straight `ahead`.
fn with_added_pitch(look: Option<(f32, f32)>, added: f32, ahead: f32) -> Option<(f32, f32)> {
    if added == 0.0 {
        return look;
    }
    let (heading, pitch) = look.unwrap_or((ahead, 0.0));
    Some((heading, pitch + added))
}

impl GameplayWorld {
    /// The slot of the player `puppet` looks at. The brain numbers the players it was given, which leaves out the dead
    /// and the unseen; the slots are the session's.
    pub(super) fn looked_at_slot(&self, puppet: &super::PuppetRuntime) -> Option<u32> {
        match puppet.look_target()? {
            LookTarget::Foe(Foe::Player(i)) => self
                .ai_player_slots
                .get(i)
                .copied()
                .or_else(|| u32::try_from(i).ok()),
            _ => None,
        }
    }

    /// Where the living puppet `id` wants to look, as a world heading and a pitch from its eyes in radians: at its
    /// look target ([`super::PuppetRuntime::look_target`]), a player's head or a puppet's shoot target. `None`
    /// without one: it looks straight ahead ([`crate::spine_look`]).
    #[must_use]
    pub fn look_direction(&self, id: EntityId) -> Option<(f32, f32)> {
        let puppet = self.puppet(id)?;
        let at = |id: EntityId| {
            self.puppet(id)
                .map(super::PuppetRuntime::shoot_target)
                .or_else(|| {
                    let hull = self.player_hulls.get(&id)?;
                    Some(hull.feet + Vec3::Y * (hull.height * 0.9))
                })
                .or_else(|| self.entity_position(id))
        };
        // A co-op client's puppets have no brain: the host says which player each looks at.
        let slot = self
            .looked_at_slot(puppet)
            .or_else(|| self.replica_looks.get(&id).map(|slot| u32::from(*slot)));
        let point = match (slot, puppet.look_target()) {
            (Some(slot), _) => at(player_entity_id(slot)),
            (None, Some(LookTarget::Foe(Foe::Puppet(other)) | LookTarget::Entity(other))) => {
                at(other)
            }
            (None, _) => None,
        };
        let eye = puppet.eye_point(crate::ai::AiProfile::default().eye_height);
        let look = point.and_then(|point| crate::spine_look::direction_to(eye, point));
        // T09-823: a puppet about to lob raises its look by the throw's pitch.
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let ahead = crate::facing::heading_of(rotation * Vec3::NEG_Z);
        with_added_pitch(look, puppet.actions.added_pitch(), ahead)
    }

    /// Every character that looks about turns its look on to `now` (T09-868, [`crate::spine_look`]): the one place
    /// that says how its upper body is turned, which the picture, the barrels, the blows and the hit volumes read
    /// (T09-871). A rider's model sits on its seat and does not lag behind its body, but its upper body turns.
    pub(crate) fn turn_looks(&mut self, now: f32) {
        let all: Vec<_> = self
            .puppets
            .values()
            .filter(|p| p.alive && p.body.is_some_and(|b| b.look.is_some()))
            .map(|p| {
                let seated = self.ride_of(p.entity).is_some();
                // A seated puppet is a fixed mount too, so the seat is told apart from a turret.
                (
                    p.entity,
                    !p.fixed_mount || seated,
                    seated,
                    self.look_direction(p.entity),
                )
            })
            .collect();
        for (id, can_turn, seated, wanted) in all {
            let Some(puppet) = self.puppet_mut(id) else {
                continue;
            };
            let limits = puppet.body.and_then(|b| b.look);
            puppet.look = limits.filter(|_| can_turn).map(|limits| {
                let body = crate::facing::heading_of(super::puppet_forward(puppet));
                let mut look = puppet
                    .look
                    .unwrap_or_else(|| crate::spine_look::Look::ahead(body, now));
                look.step(&limits, body, wanted, now);
                if seated {
                    look.seat(body);
                }
                look
            });
        }
    }

    /// Read the level's moment handlers and give the placed puppets theirs (part of
    /// [`Self::spawn_level`]).
    pub(super) fn collect_boss_data(
        &mut self,
        wld: &ss2_sim::wld_records::ParsedWld<'_>,
        records: &[Record],
        report: &ss2_sim::SpawnReport,
    ) {
        if !records.iter().any(|r| handler_ref(r).is_some()) {
            return;
        }
        let Ok(handlers) = ss2_format_cb::world_moment_handlers_in(&wld.container, &wld.decoded)
        else {
            return;
        };
        let handlers: BTreeMap<u32, Arc<MomentHandler>> = handlers
            .into_iter()
            .map(|(k, h)| (k, Arc::new(h)))
            .collect();
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(record, id)| id.map(|id| (record, id)))
            .collect();
        for record in records {
            let (Some(&id), Some(handler)) = (
                entity_of.get(&record.id),
                handler_ref(record).and_then(|h| handlers.get(&h)),
            ) else {
                continue;
            };
            if let Some(puppet) = self.puppets.get_mut(&id) {
                puppet.script.instance = Some(handler.clone());
            }
        }
        self.boss.handlers = handlers;
    }

    /// The moment handler `template` carries, when the level has it (T09-095).
    pub(super) fn own_handler(&self, template: &Record) -> Option<(u32, &Arc<MomentHandler>)> {
        let id = handler_ref(template)?;
        Some((id, self.boss.handlers.get(&id)?))
    }

    /// Keep the brain and the clips every copy of a template with the handler `id` gets.
    pub(super) fn set_orders(
        &mut self,
        id: u32,
        brain: crate::brain::PuppetBrain,
        clips: Option<crate::model_clips::SharedClips>,
    ) {
        self.boss.orders.insert(id, Orders { brain, clips });
    }

    /// Give a spawner's copy of `template` the template's own moment handler (T09-095: 264 of the
    /// 267 handlers the levels store are on templates, "fire one to three shots on the move").
    pub(super) fn give_orders(&self, puppet: &mut super::PuppetRuntime, template: &Record) {
        let Some((id, handler)) = self.own_handler(template) else {
            return;
        };
        puppet.script.instance = Some(handler.clone());
        if let Some(orders) = self.boss.orders.get(&id) {
            puppet.brain = Some(orders.brain.clone());
            puppet.actions.set_clips(orders.clips.clone());
        }
    }

    /// Read what every tool (`.ctl`) the level's scripts name becomes when it is thrown, before
    /// they boot.
    pub(super) fn resolve_script_tools(&mut self, vfs: &dyn Vfs) {
        self.boss.tool_paths = self.script_resources(".ctl");
        for path in self.boss.tool_paths.clone() {
            if let Some(what) = thrown_tool(vfs, &path) {
                self.boss.tools.insert(path.clone(), what);
            }
            // T09-215: how the hands use it.
            self.load_tool_spec(vfs, &path);
        }
    }

    /// Tell the world what the tool at `path` becomes when thrown (tests and callers that read
    /// the file themselves).
    pub fn set_script_tool(&mut self, path: &str, what: ThrownTool) {
        self.boss.tools.insert(path.to_string(), what);
    }

    /// Make the item a thrown tool becomes (`CBaseItemToolEntityCreator`, T09-213): an entity of
    /// `class` showing `model` at `at`, flying at `velocity` under the level's gravity until it
    /// lands, then lying there for the player to pick up. `None` when `class` is not an item
    /// class this world knows. Until it first lands it flies as a smaller ball than its pickup
    /// hull (**stand-in**, [`crate::items::THROWN_FLIGHT_RADIUS`]).
    pub fn throw_item(
        &mut self,
        class: &str,
        model: Option<&str>,
        at: Vec3,
        velocity: Vec3,
    ) -> Option<EntityId> {
        let mut template = Record::new(0, class)
            .member(
                "CEntityProperties",
                "4",
                RecordValue::Text(class.to_string()),
            )
            .member(
                "SBaseItemEntity",
                "en_bDynamicallyCreated",
                RecordValue::Int(1),
            );
        if let Some(model) = model {
            template = template.member(
                "SBaseItemEntity",
                "en_strBodyPath",
                RecordValue::Text(model.to_string()),
            );
        }
        let id = self.spawn_copy(&template, at, [0.0, 0.0, 0.0, 1.0])?;
        let Some(item) = self.items.get_mut(&id) else {
            let _ = self.model.destroy(id);
            return None;
        };
        item.body.launch(velocity, false);
        item.thrown = true;
        item.made_as = Some((class.to_string(), model.map(str::to_string)));
        self.items_revision += 1;
        Some(id)
    }

    /// Make the item `id` that a thrown tool became `stretch` times its model's size (T09-818).
    pub fn set_item_stretch(&mut self, id: EntityId, stretch: f32) {
        if let Some(item) = self.items.get_mut(&id)
            && stretch.is_finite()
            && stretch > 0.0
        {
            item.stretch = stretch;
            self.items_revision += 1;
        }
    }

    /// The registered boss and the name the script gave it.
    #[must_use]
    pub fn boss(&self) -> Option<(EntityId, &str)> {
        self.boss
            .registered
            .as_ref()
            .map(|(id, n)| (*id, n.as_str()))
    }

    /// The parameter file of the boss the bar shows, for its HUD picture (`rides::boss_icon`).
    #[must_use]
    pub fn boss_params_path(&self) -> Option<&str> {
        let (id, _) = self.boss()?;
        self.puppets.get(&id)?.params_path.as_deref()
    }

    /// The host's registered boss, on a co-op client (T08-095).
    pub(super) fn follow_boss(&mut self, boss: Option<(EntityId, String)>) {
        self.boss.registered = boss;
    }

    /// Whether the boss the bar shows ignores damage (`BeInvulnerable`): the HUD's bar flashes meanwhile.
    #[must_use]
    pub fn boss_invulnerable(&self) -> bool {
        self.boss()
            .and_then(|(id, _)| self.puppets.get(&id))
            .is_some_and(|p| p.invulnerable)
    }

    /// What a boss health bar shows: the name the script gave the registered boss (empty when it gave none: the HUD
    /// then reads the character's own `mpp_strBossName`, `rides::boss_name`) and its health from 0 to 1, while it is
    /// alive.
    #[must_use]
    pub fn boss_bar(&self) -> Option<(String, f32)> {
        let (id, title) = self.boss()?;
        let puppet = self
            .puppets
            .get(&id)
            .filter(|p| p.alive && p.max_health > 0.0)?;
        Some((title.to_string(), puppet.health / puppet.max_health))
    }

    /// The throws due since the last call, for the play session to launch.
    pub fn take_tool_throws(&mut self) -> Vec<ToolThrow> {
        std::mem::take(&mut self.boss.throws)
    }

    /// What the tool at `path` becomes when thrown at a target, as the level's scripts' tools
    /// were read.
    pub(super) fn thrown_tool_of(&self, path: &str) -> Option<ThrownTool> {
        self.boss
            .tools
            .iter()
            .find(|(p, _)| p.eq_ignore_ascii_case(path))
            .map(|(_, what)| what.clone())
    }

    /// Hand the play session a tool thrown at a target.
    pub(super) fn push_tool_throw(&mut self, throw: ToolThrow) {
        self.boss.throws.push(throw);
    }

    /// Every tool (`.ctl` path) the level's scripts name, so the app can load their models with
    /// the level's puppets.
    #[must_use]
    pub fn script_tool_paths(&self) -> &[String] {
        &self.boss.tool_paths
    }

    /// The boss's own body hurt the player and threw him off (its kick).
    pub(crate) fn boss_kicks_player(&mut self, slot: u32, amount: f32, push: Vec3) {
        self.boss.player_damage.push((slot, amount));
        self.boss.player_push.push((slot, push));
    }

    /// The speed kicks gave the player since the last call.
    #[cfg(test)]
    pub(crate) fn take_player_push(&mut self) -> Vec3 {
        std::mem::take(&mut self.boss.player_push)
            .into_iter()
            .map(|(_, push)| push)
            .sum()
    }

    /// T08-055: the speed kicks gave the player of `slot` since the last call.
    pub(crate) fn take_player_push_for(&mut self, slot: u32) -> Vec3 {
        let mut total = Vec3::ZERO;
        self.boss.player_push.retain(|&(s, push)| {
            if s == slot {
                total += push;
            }
            s != slot
        });
        total
    }

    /// T09-773: `macSetHealth` of the player of `slot`, for the session to apply.
    pub(super) fn script_sets_player_health(&mut self, slot: u32, health: f32) {
        // A second order for the same seat replaces the first.
        self.boss.player_health.retain(|&(s, _)| s != slot);
        self.boss.player_health.push((slot, health));
    }

    /// The health scripts gave the player of `slot` since the last call.
    pub(crate) fn take_script_player_health_for(&mut self, slot: u32) -> Option<f32> {
        let at = self
            .boss
            .player_health
            .iter()
            .position(|&(s, _)| s == slot)?;
        Some(self.boss.player_health.remove(at).1)
    }

    /// T09-773: `BeInvulnerable` of the player of `slot`.
    pub(super) fn script_sets_player_invulnerable(&mut self, slot: u32, on: bool) {
        if on {
            self.boss.player_invulnerable.insert(slot);
        } else {
            self.boss.player_invulnerable.remove(&slot);
        }
    }

    /// Whether a script's `BeInvulnerable` holds for the player of `slot`.
    #[must_use]
    pub fn player_script_invulnerable(&self, slot: u32) -> bool {
        self.boss.player_invulnerable.contains(&slot)
    }

    /// Damage the boss and its scripts dealt the player since the last call.
    #[cfg(test)]
    pub(crate) fn take_script_player_damage(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.boss.player_damage)
            .into_iter()
            .map(|(_, amount)| amount)
            .collect()
    }

    /// T08-055: what was dealt the player of `slot` since the last call (the others' stays).
    pub(crate) fn take_script_player_damage_for(&mut self, slot: u32) -> Vec<f32> {
        let mut mine = Vec::new();
        self.boss.player_damage.retain(|&(s, amount)| {
            if s == slot {
                mine.push(amount);
            }
            s != slot
        });
        mine
    }

    /// Where a script's `macTeleport` moved the player since the last call: the new feet
    /// position and the direction to face (level).
    #[cfg(test)]
    pub(crate) fn take_script_teleport(&mut self) -> Option<(Vec3, Vec3)> {
        self.take_script_teleports()
            .into_iter()
            .next_back()
            .map(|(_, feet, forward)| (feet, forward))
    }

    /// T08-055: every `macTeleport` of a player since the last call, with the seat it named.
    pub(crate) fn take_script_teleports(&mut self) -> Vec<(u32, Vec3, Vec3)> {
        std::mem::take(&mut self.boss.player_teleport)
    }

    /// `TeleportPlayersToCurentChapter` of the world-info entity (T09-534): every player's puppet
    /// goes to the placement the current chapter gives a player, which is where a chapter's
    /// `Booted` script puts them again after a restart. `None` for anything else.
    pub(super) fn chapter_teleport_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
    ) -> Option<ActionOutcome> {
        if !matches!(
            name,
            "TeleportPlayersToCurentChapter" | "macResetWorldToCurrentChapter"
        ) {
            return None;
        }
        let world_info = self.music.world_info?;
        if !targets.iter().all(|t| *t == world_info) {
            return None;
        }
        // T09-772 (co-op, `7_7_mental`): the original resets the world as the menu's "Restart
        // Chapter" does (boot type 3).
        if name == "macResetWorldToCurrentChapter" {
            self.boss.chapter_reset = true;
            return Some(ActionOutcome::Done);
        }
        // A level without a chapter chain has nowhere to send them.
        if self.current_chapter_placement().is_some() {
            self.boss.chapter_teleport = true;
        }
        Some(ActionOutcome::Done)
    }

    /// Whether `TeleportPlayersToCurentChapter` ran since the last call: the session puts the
    /// player where a chapter's start puts him ([`Self::current_chapter_placement`], on the
    /// ground under it when the chapter asks for that).
    pub(crate) fn take_chapter_teleport(&mut self) -> bool {
        std::mem::take(&mut self.boss.chapter_teleport)
    }

    /// Whether `macResetWorldToCurrentChapter` ran since the last call: the session restarts the
    /// chapter once nothing of this world is being worked on.
    pub(crate) fn take_chapter_reset(&mut self) -> bool {
        std::mem::take(&mut self.boss.chapter_reset)
    }

    /// The script's reset, without a level file's world info (tests).
    #[cfg(test)]
    pub(crate) fn ask_world_reset_for_test(&mut self) {
        let info = EntityId::new(u32::MAX - 1, 0);
        let kept = self.music.world_info.replace(info);
        let _ = self.chapter_teleport_action(&[info], "macResetWorldToCurrentChapter");
        self.music.world_info = kept;
    }

    /// The marker a teleport goes to: its place and the way it faces, flattened.
    fn teleport_place(&self, to: EntityId) -> Option<(Vec3, Vec3)> {
        let at = self.entity_position(to)?;
        let facing = self
            .model
            .world_transform(to)
            .map_or(Quat::IDENTITY, |t| Quat::from_array(t.rotation).normalize());
        let forward = facing * Vec3::NEG_Z;
        let forward = Vec3::new(forward.x, 0.0, forward.z)
            .try_normalize()
            .unwrap_or(Vec3::NEG_Z);
        Some((at, forward))
    }

    /// How many puppets scripts have killed since the last call.
    pub(crate) fn take_script_kills(&mut self) -> usize {
        std::mem::take(&mut self.boss.killed)
    }

    fn boss_send(&mut self, object: EntityId, name: &str) {
        self.triggers.send_after(
            GameEvent::Named {
                name: name.to_string(),
                object: Some(object),
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
    }

    fn owe(&mut self, seconds: f32, due: Due) {
        let ticks = (f64::from(seconds.max(0.0)) * f64::from(TRIGGER_TICK_HZ)).round() as u64;
        self.boss.due.push((self.anims.clock + ticks, due));
    }

    /// A script started (or stopped, `events` empty) a clip on puppet `id`: its macro events,
    /// `(seconds, name, attachment places in model space)`, replace the ones still owed.
    pub(super) fn owe_clip_events(&mut self, id: EntityId, events: Vec<ClipMoment>) {
        self.boss.due.retain(|(_, d)| {
            !matches!(d, Due::ClipEvent(e, ..) if *e == id)
                && !matches!(d, Due::Swing(b) | Due::ArmSwing(b, _) if b.attacker == id)
        });
        let Some(world_from_model) = self.puppets.get(&id).map(|p| p.world_from_model()) else {
            return;
        };
        for (seconds, name, places) in events {
            let places = places
                .into_iter()
                .map(|(n, p)| (n, world_from_model.transform_point3(p)))
                .collect();
            self.owe(seconds, Due::ClipEvent(id, name, places));
        }
    }

    /// Takes back the clip events still owed by puppet `id` (T09-271: a looping clip owes its
    /// rounds ahead; the end of the shooting stops them).
    pub(super) fn drop_owed_clip_events(&mut self, id: EntityId) {
        self.boss
            .due
            .retain(|(_, d)| !matches!(d, Due::ClipEvent(e, ..) if *e == id));
    }

    /// The time of `blow` has come: it is given to the session, from where the upper body has its arm (`joints`) now.
    fn land_swing(&mut self, mut blow: ScriptBlow, joints: &[crate::spine_look::Joint]) {
        if let Some(puppet) = self
            .puppets
            .get(&blow.attacker)
            .filter(|p| p.alive && p.look_target().is_some())
        {
            let aiming = puppet.aiming();
            blow.blow.origin = blow.blow.origin.map(|place| aiming.turned(&place, joints));
            self.boss.blows.push(blow);
        }
    }

    /// A script's swing owes the blow `blow` of `damage` in `seconds`; what the puppet plays
    /// next ([`Self::owe_clip_events`]) takes it back.
    pub(super) fn owe_blow(
        &mut self,
        seconds: f32,
        blow: ScriptBlow,
        joints: Vec<crate::spine_look::Joint>,
    ) {
        self.owe(seconds, Due::ArmSwing(blow, joints));
    }

    /// T09-020c: the clip a script's `ExecuteAIMoment` started as a plain animation (Prince
    /// Chan's `LeftSweep` and `RightSweep`, which his scheme maps to the clips of his two
    /// sweeps) lands its melee blasts on everything within their reach, like a scripted swing
    /// (T09-198). T09-259: as in the original, each blast is looked up in the attack the puppet
    /// ran last ([`crate::action_run::ActionRunner::last_melee`]), not in whichever attack plays
    /// the clip: after a series of shots, or for a blast that attack does not have, nothing
    /// lands.
    pub(super) fn land_moment_swing(&mut self, id: EntityId, clip: &str) {
        let Some(puppet) = self.puppets.get_mut(&id) else {
            return;
        };
        let swing = puppet.actions.last_melee().and_then(|attack| {
            let attacks = &puppet.brain.as_ref()?.attacks;
            attacks
                .swing_named(attack)
                .or_else(|| attacks.run_over_named(attack).map(|r| &r.kick))
                .cloned()
        });
        let (Some(swing), Some((picked, lerp))) = (swing, puppet.actions.clip_called(clip)) else {
            return;
        };
        let length = (picked.seconds - lerp).max(0.0);
        let table = puppet.actions.table().cloned();
        for planned in crate::attack_run::planned_blows(&picked, &swing, length, table.as_deref()) {
            self.owe_blow(
                planned.at,
                ScriptBlow {
                    attacker: id,
                    damage: planned.damage,
                    blow: planned.blow,
                },
                planned.joints,
            );
        }
    }

    /// The blows of scripted swings since the last call.
    pub(crate) fn take_script_blows(&mut self) -> Vec<ScriptBlow> {
        std::mem::take(&mut self.boss.blows)
    }

    /// The runtime reached `tick`: send what is owed and answer `macNotifyIdle`.
    pub(super) fn boss_advance(&mut self, tick: u64) {
        // T09-215: the tools in the hands.
        self.tools_advance();
        let mut ready = Vec::new();
        self.boss.due.retain(|(at, due)| {
            let wait = *at > tick;
            if !wait {
                ready.push((*at, due.clone()));
            }
            wait
        });
        ready.sort_by_key(|(at, _)| *at);
        for (_, due) in ready {
            match due {
                Due::Event(object, name) => self.boss_send(object, &name),
                Due::ClipEvent(object, name, places) => {
                    if self.puppets.get(&object).is_some_and(|p| p.alive) {
                        self.boss.attachments.insert(object, places);
                        self.boss_send(object, &name);
                    }
                }
                // A blow needs a target (`docs/re/puppet-attacks.md` section 7 step 1): the
                // look target, which is the foe or what a script named (T09-267: with his AI
                // off and no foe, the Transformer smashes the house he is told to look at); a
                // character that looks at nothing swings at nothing.
                // T09-871: the arm is where the upper body has it when the blow lands, as for the swings the brain
                // chooses.
                Due::ArmSwing(blow, joints) => self.land_swing(blow, &joints),
                Due::Swing(blow) => self.land_swing(blow, &[]),
                Due::Throw(throw) => {
                    if self.puppets.get(&throw.from).is_some_and(|p| p.alive) {
                        let from = throw.from;
                        self.boss.throws.push(*throw);
                        self.boss_send(from, "ToolThrown");
                    }
                }
            }
        }
        // T09-259: `macNotifyAIEnabled` is answered as soon as the brain's AI is on.
        let enabled: Vec<EntityId> = self
            .puppets
            .values_mut()
            .filter(|p| p.script.notify_ai_enabled && p.alive && !p.script.ai_disabled)
            .map(|p| {
                p.script.notify_ai_enabled = false;
                p.entity
            })
            .collect();
        for id in enabled {
            self.boss_send(id, "AIEnabled");
        }
        let idle: Vec<EntityId> = self
            .puppets
            .values()
            .filter(|p| {
                p.script.notify_idle
                    && p.alive
                    && p.script.forced_moment.is_none()
                    && !p.actions.is_busy()
            })
            .map(|p| p.entity)
            .collect();
        for id in idle {
            if let Some(p) = self.puppets.get_mut(&id) {
                p.script.notify_idle = false;
            }
            self.boss_send(id, "Idle");
        }
    }

    /// The fight's actions (module docs); `None` for any other, so the caller tries its routes.
    pub(super) fn boss_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        if name == "RegisterBoss" {
            let boss = args.first().and_then(MacroValue::entity)?;
            if let Some(p) = self.puppets.get_mut(&boss) {
                p.script.boss = true;
            }
            let title = args.get(1).and_then(MacroValue::as_str).unwrap_or("");
            self.boss.registered = Some((boss, title.to_string()));
            return Some(ActionOutcome::Done);
        }
        if name == "PauseSpawning" {
            // T09-085: the original's `PauseSpawning` is an empty function (`spawner-state-machine.md`
            // section 5): the spawner goes on as if the command had never run. The Sirius traffic
            // macro pauses its spawner at every chapter start and its cars must keep coming.
            let any = targets.iter().any(|&t| self.is_spawner(t));
            return any.then_some(ActionOutcome::Done);
        }
        if name == "macSetPlacement" {
            let (at, rotation) = match args.first() {
                Some(&MacroValue::Position(at)) => (at, None),
                Some(&MacroValue::Placement { rotation, position }) => (position, Some(rotation)),
                _ => return None,
            };
            for &t in targets {
                // T09-020g: a puppet (the player's fighter of `7_7_mental`) is put there, turned
                // as the placement says.
                if let Some(puppet) = self.puppets.get_mut(&t) {
                    let rotation = rotation.map_or_else(
                        || puppet.model_transform.to_scale_rotation_translation().1,
                        |r| Quat::from_array(r).normalize(),
                    );
                    set_puppet_placement(&mut self.model, puppet, Vec3::from_array(at), rotation);
                    continue;
                }
                self.move_marker(t, Vec3::from_array(at));
            }
            return Some(ActionOutcome::Done);
        }
        const PUPPET_ACTIONS: [&str; 22] = [
            "macMarkAsMiniBoss",
            "macAllowRecharging",
            // T09-020g: the Pyramid's face (its doors) with the phase of the fight.
            "macSetEmotionState",
            // T09-020d: Kleerofski flies to his diamond and to the hands he closes.
            "macEnableMovingAbility",
            "macDisableMovingAbility",
            // T09-259: an `AIEnabled` event once the AI is on.
            "macNotifyAIEnabled",
            "macDisableAI",
            "macEnableAI",
            "LoseFoe",
            "macSetThreatSensitivity",
            "PlaySchemeSound",
            "ChangeState",
            "ExecuteAIMoment",
            "macNotifyIdle",
            "macSetPlacementEntity",
            "macTeleport",
            "macInflictDamage",
            "DropDead",
            "macSetLookTarget",
            "macDrawTool",
            "macStoreTool",
            "macThrowToolAtTargetEntity",
        ];
        if !PUPPET_ACTIONS.contains(&name) {
            return None;
        }
        let text = args.first().and_then(MacroValue::as_str).unwrap_or("");
        let mut any = false;
        // T08-165: the script ends the ride of the level's own craft: the copies go with it.
        let mut all = targets.to_vec();
        if name == "DropDead" {
            all.extend(targets.iter().flat_map(|id| self.copies_of(*id)));
        }
        for id in all {
            // T09-543: `DropDead` of a player (the killing fields of `1_4_approachingcity` and
            // `4_3_bone_yard`) is a blow nothing survives; the session applies it to the player.
            if matches!(name, "macInflictDamage" | "DropDead")
                && let Some(slot) = super::player_slot_of(id)
            {
                let amount = if name == "DropDead" {
                    super::queries::INSTAKILL_DAMAGE
                } else {
                    args.first().and_then(MacroValue::number).unwrap_or(0.0) as f32
                };
                self.boss.player_damage.push((slot, amount));
                any = true;
                continue;
            }
            // T09-195: the player is the session's to move.
            if name == "macTeleport"
                && let Some(slot) = super::player_slot_of(id)
            {
                let to = args.first().and_then(MacroValue::entity);
                if let Some((feet, forward)) = to.and_then(|e| self.teleport_place(e)) {
                    // A second order for the same seat replaces the first.
                    self.boss.player_teleport.retain(|&(s, _, _)| s != slot);
                    self.boss.player_teleport.push((slot, feet, forward));
                }
                any = true;
                continue;
            }
            let place = matches!(name, "macSetPlacementEntity" | "macTeleport")
                .then(|| args.first().and_then(MacroValue::entity))
                .flatten()
                .and_then(|e| self.entity_position(e));
            // T09-020f: `macTeleport` gives the puppet the marker's whole placement, so it also
            // faces the marker's way (the Transformer of `6_5_bossarena` is put on the marker of
            // the chapter a restart boots, looking down his path).
            let heading = (name == "macTeleport")
                .then(|| args.first().and_then(MacroValue::entity))
                .flatten()
                .and_then(|e| self.teleport_place(e))
                .map(|(_, forward)| (-forward.x).atan2(-forward.z));
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            any = true;
            match name {
                // T09-855: an AI already off is left alone, so what a script started since (a swing,
                // a look) goes on.
                "macDisableAI" if !puppet.script.ai_disabled => {
                    puppet.script.ai_disabled = true;
                    puppet.actions.interrupt();
                    puppet.blackboard.forget();
                }
                "macEnableAI" => puppet.script.ai_disabled = false,
                "macMarkAsMiniBoss" => puppet.script.mini_boss = true,
                // A missing argument allows.
                "macAllowRecharging" => {
                    puppet.script.no_recharge = args.first().is_some_and(|a| !a.truthy());
                }
                "LoseFoe" => puppet.blackboard.forget(),
                // T09-267: what a blow lands on needs (the Transformer's houses).
                "macSetLookTarget" => {
                    puppet.set_look_target(args.first().and_then(MacroValue::entity));
                }
                // T09-173: an unknown name changes nothing.
                "macSetThreatSensitivity" => {
                    if let Some(sensitivity) = Sensitivity::from_name(text) {
                        puppet.senses.sensitivity = sensitivity;
                        puppet.script.deaf = sensitivity == Sensitivity::DeadHorse;
                    }
                }
                // T09-161: a sound of the model's own scheme, said where it stands.
                "PlaySchemeSound" => {
                    if puppet.alive && !text.is_empty() {
                        puppet.actions.say(crate::action_run::SoundRequest {
                            entity: id,
                            position: puppet.position,
                            scheme_id: text.to_owned(),
                            params_path: puppet.model_params().map(str::to_owned),
                        });
                    }
                }
                "ChangeState" => {
                    let state = puppet
                        .brain
                        .as_ref()
                        .and_then(|b| b.def.state_index(text))
                        .and_then(|i| u16::try_from(i).ok());
                    if let Some(state) = state {
                        puppet.moments.request_state(state);
                        puppet.ai.attack_cooldown = 0.0;
                    }
                }
                "ExecuteAIMoment" => puppet.script.forced_moment = Some(text.to_string()),
                // `CLeggedPuppetEntity::macSetEmotionState`: the emotion member by its name; a
                // missing or unknown name is `Normal`. Only a legged puppet has the member.
                "macSetEmotionState" => {
                    if puppet.legged {
                        puppet.actions.status.emotion = emotion_of(args.first().map(|_| text));
                    }
                }
                "macNotifyIdle" => puppet.script.notify_idle = true,
                "macNotifyAIEnabled" => puppet.script.notify_ai_enabled = true,
                // `CPuppetEntity::macEnableMovingAbility`/`macDisableMovingAbility`: one bit of the
                // abilities by its name; an unknown name changes nothing.
                "macEnableMovingAbility" | "macDisableMovingAbility" => {
                    if let Some(bit) = moving_ability(text) {
                        let status = &mut puppet.actions.status;
                        status.abilities = if name == "macEnableMovingAbility" {
                            status.abilities.changed(bit, 0)
                        } else {
                            status.abilities.changed(0, bit)
                        };
                    }
                }
                "macSetPlacementEntity" | "macTeleport" => {
                    if let Some(at) = place {
                        let turned = heading.map_or(0.0, |h| {
                            let (_, rotation, _) =
                                puppet.model_transform.to_scale_rotation_translation();
                            h - crate::turret::yaw_of(rotation)
                        });
                        place_puppet(&mut self.model, puppet, at, turned);
                    }
                }
                "macInflictDamage" | "DropDead" => {
                    let amount = if name == "DropDead" {
                        super::queries::INSTAKILL_DAMAGE
                    } else {
                        args.first().and_then(MacroValue::number).unwrap_or(0.0) as f32
                    };
                    let hit = DamageHit {
                        impulse: None,
                        amount,
                        damage_type: DamageType::Unset,
                        dealer: crate::projectile::NO_DEALER,
                        direction: Vec3::ZERO,
                        point: puppet.position,
                    };
                    self.boss.killed += usize::from(puppet.receive_damage(hit));
                    // A script's damage has no attacker to turn on.
                    puppet.damaged_by = None;
                }
                "macDrawTool" => {
                    // T09-215: a tool whose file was read is drawn with its animation, and the
                    // tool state machine sends `ToolDrawn`; else the old stand-in timing.
                    if self.draw_tool(id, text) == super::tools_glue::Drawn::Unknown {
                        self.owe(TOOL_SECONDS, Due::Event(id, "ToolDrawn".into()));
                    }
                }
                // T09-020e: the crossbow turret of `5_7_bossarena` puts its arrow away when it
                // has shot it.
                "macStoreTool" => self.store_tool(id, text),
                "macThrowToolAtTargetEntity" => {
                    let target = args.get(2).and_then(MacroValue::entity);
                    let description = args
                        .get(1)
                        .and_then(MacroValue::as_str)
                        .filter(|d| !d.is_empty())
                        .map(str::to_string);
                    // T09-215: a tool in the hand leaves it with its throw animation.
                    if let Some(target) = target
                        && self.throw_held_tool(id, text, Some(target), description.clone())
                    {
                        continue;
                    }
                    let what = self.boss.tools.get(text).cloned();
                    let (Some(target), Some(what)) = (target, what) else {
                        return Some(ActionOutcome::Unsupported);
                    };
                    let throw = ToolThrow {
                        from: id,
                        target,
                        tool: text.to_string(),
                        what,
                        description,
                        origin: None,
                        stretch: 1.0,
                    };
                    self.owe(TOOL_SECONDS, Due::Throw(Box::new(throw)));
                }
                _ => {}
            }
        }
        any.then_some(ActionOutcome::Done)
    }

    /// Put marker `id` at `at`, in the markers and in the entity model.
    fn move_marker(&mut self, id: EntityId, at: Vec3) {
        self.markers.set_position(id, at);
        if let Ok(old) = self.model.world_transform(id) {
            let moved = Transform::new(old.rotation, at.to_array());
            let _ = self.model.set_world_transform(id, moved);
        }
    }

    /// `macGetFoe` and `macGetAttachmentAbsolutePlacement`.
    pub(super) fn boss_call(
        &self,
        target: &MacroValue,
        name: &str,
        args: &[MacroValue],
    ) -> Option<MacroValue> {
        match name {
            "macGetFoe" => {
                let puppet = self.puppets.get(&target.entity()?)?;
                Some(match puppet.blackboard.foe {
                    Some(Foe::Player(i)) => MacroValue::Entity(player_entity_id(
                        super::foes_glue::seat_of(&self.ai_player_slots, i),
                    )),
                    Some(Foe::Puppet(id)) => MacroValue::Entity(id),
                    None => MacroValue::Null,
                })
            }
            "macGetAttachmentAbsolutePlacement" => {
                let id = target.entity()?;
                let wanted = args.first().and_then(MacroValue::as_str)?;
                let at = self
                    .boss
                    .attachments
                    .get(&id)
                    .and_then(|list| list.iter().find(|(n, _)| n.eq_ignore_ascii_case(wanted)))
                    .map(|(_, p)| *p)
                    .or_else(|| self.entity_position(id))?;
                Some(MacroValue::Position(at.to_array()))
            }
            _ => None,
        }
    }
}

/// What a character tool (`.ctl`) becomes when thrown: the item of its item creator, else the
/// projectile it names.
fn thrown_tool(vfs: &dyn Vfs, path: &str) -> Option<ThrownTool> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    if let Ok(tool) = ss2_format_rsc::CharacterTool::from_bytes(&bytes)
        && let Some(class) = tool.entity_creator.as_ref().and_then(item_class)
    {
        return Some(ThrownTool::Item {
            class,
            model: tool.model,
        });
    }
    tool_projectile(vfs, path).map(ThrownTool::Projectile)
}

/// The entity class of the item an item creator makes: its properties record's class with
/// `Properties` turned into `Entity` (`SShellsItemProperties` makes an `SShellsItemEntity`).
pub(crate) fn item_class(creator: &ss2_format_rsc::ToolEntityCreator) -> Option<String> {
    if creator.kind != ss2_format_rsc::ToolEntityCreatorKind::BaseItem {
        return None;
    }
    let properties = creator
        .object
        .find("bitec_pepBaseItemProperties")?
        .as_object()?;
    let stem = properties.class.strip_suffix("Properties")?;
    Some(format!("{stem}Entity"))
}

/// The projectile a character tool (`.ctl`) throws.
fn tool_projectile(vfs: &dyn Vfs, path: &str) -> Option<ProjectileClass> {
    let bytes = vfs.read(&VfsPath::new(path).ok()?).ok()?;
    let tree = ss2_format_ep::ParamTree::from_bytes(&bytes, ".ctl tool").ok()?;
    let projectile = tree
        .referenced_files()
        .into_iter()
        .find(|f| f.to_ascii_lowercase().ends_with(".ep"))?
        .to_string();
    crate::projectile_data::load_projectile_class(vfs, &VfsPath::new(&projectile).ok()?).ok()
}

/// A throw description (`CThrowDescription`, `docs/re/puppet-attacks.md` section 8): the pitch
/// above the line to the target, how far short of it to aim and how much of its motion to lead,
/// each a graph over the distance, and the speed window.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ThrowDescription {
    /// Degrees added to the elevation of the target (`td_pgrPitchOverDist`).
    pitch: AimGraph,
    /// Metres short of the target (`td_pgrUnderhitOverDist`).
    underhit: AimGraph,
    /// The share of the target's horizontal velocity that is led (`td_pgrPredictionOverDist`).
    prediction: AimGraph,
    min_speed: f32,
    max_speed: f32,
}

impl ThrowDescription {
    /// What the thrower does without a description of that name ("Using default throwing
    /// parameters").
    pub(crate) const DEFAULT: Self = Self {
        pitch: AimGraph::constant(45.0),
        underhit: AimGraph::constant(0.0),
        prediction: AimGraph::constant(1.0),
        min_speed: 0.0,
        max_speed: 3e38,
    };

    /// The description `name` of a thrower whose parameter file was not read. **Stand-in**: the
    /// values of the table of `docs/re/puppet-attacks.md` section 8 for the names all NPCs share
    /// (`ThrowItem`, `ThrowFar`, in the form most of their files have); any other name gets the
    /// default. A thrower whose file was read uses its own ([`Self::from_object`], T09-215).
    pub(crate) fn named(name: Option<&str>) -> Self {
        match name.map(str::to_ascii_lowercase).as_deref() {
            Some("throwitem") => Self {
                pitch: AimGraph::constant(45.0),
                underhit: AimGraph::linear(&[(0.0, -1.0), (10.0, 3.0)]),
                prediction: AimGraph::constant(0.0),
                min_speed: 10.0,
                max_speed: 30.0,
            },
            Some("throwfar") => Self {
                pitch: AimGraph::constant(45.0),
                underhit: AimGraph::constant(3.0),
                prediction: AimGraph::constant(0.0),
                min_speed: 10.0,
                max_speed: 80.0,
            },
            _ => Self::DEFAULT,
        }
    }

    /// A `CThrowDescription` object of a puppet parameter file (`pp_atdThrowDescs`) and its name;
    /// `None` when a member is missing or of a graph class not known.
    pub(crate) fn from_object(o: &ParamObject) -> Option<(String, Self)> {
        let ParamValue::Ident(name) = o.find("td_idName")? else {
            return None;
        };
        let graph = |member: &str| AimGraph::from_object(o.find(member)?.as_object()?);
        let speed = |member: &str| {
            o.find(member)
                .and_then(ParamValue::as_f64)
                .map(|v| v as f32)
        };
        Some((
            name.clone(),
            Self {
                pitch: graph("td_pgrPitchOverDist")?,
                underhit: graph("td_pgrUnderhitOverDist")?,
                prediction: graph("td_pgrPredictionOverDist")?,
                min_speed: speed("td_fMinThrowingVelocity")?,
                max_speed: speed("td_fMaxThrowingVelocity")?,
            },
        ))
    }

    /// The launch velocity of a throw from `origin` to `target` moving at `target_velocity`
    /// under gravity `g` (`LaunchTool` with a target, `puppet-attacks.md` section 8 steps 3 to
    /// 7): the aim point pulled back by the under-hit, the pitch added to the elevation (at most
    /// 81 degrees), the free fall solved at that pitch and its speed held in the window.
    pub(crate) fn launch_velocity(
        &self,
        origin: Vec3,
        target: Vec3,
        target_velocity: Vec3,
        g: f32,
    ) -> Vec3 {
        let d = target - origin;
        let distance = d.length();
        let underhit = self.underhit.value(distance);
        let aim = if distance > 1.2e-7 {
            target - d / distance * underhit
        } else {
            target
        };
        let elevation = if distance > 1.2e-7 {
            (d.y / distance).clamp(-1.0, 1.0).asin()
        } else {
            0.0
        };
        let pitch = (elevation + self.pitch.value(distance).to_radians()).min(81f32.to_radians());
        let prediction = self.prediction.value(distance);
        let lead = Vec3::new(target_velocity.x, 0.0, target_velocity.z) * prediction;
        let velocity =
            crate::aim::solve_free_fall(origin, pitch, aim, lead, g).unwrap_or_else(|| {
                // Out of reach at that pitch: throw at the pitch along the line to the target.
                let flat = Vec3::new(d.x, 0.0, d.z)
                    .try_normalize()
                    .unwrap_or(Vec3::NEG_Z);
                (flat * pitch.cos() + Vec3::Y * pitch.sin()) * self.max_speed.min(30.0)
            });
        let speed = velocity.length();
        if speed <= 0.0 {
            return velocity;
        }
        // A window the wrong way round (a mod's file) holds nothing; `f32::clamp` would panic on it.
        if self.min_speed <= self.max_speed {
            velocity * (speed.clamp(self.min_speed, self.max_speed) / speed)
        } else {
            velocity
        }
    }
}

#[cfg(test)]
#[path = "entities_boss_tests.rs"]
mod tests;

#[cfg(test)]
mod look_tests {
    use super::with_added_pitch;

    /// T09-823: a puppet about to lob looks up by the throw's pitch, at its mark or straight ahead.
    #[test]
    fn a_throw_raises_the_look() {
        assert_eq!(with_added_pitch(None, 0.0, 1.0), None);
        assert_eq!(
            with_added_pitch(Some((0.5, 0.25)), 0.5, 1.0),
            Some((0.5, 0.75))
        );
        assert_eq!(with_added_pitch(None, 0.5, 1.0), Some((1.0, 0.5)));
    }
}
