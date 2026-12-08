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
//! * `macSetPlacementEntity`, `macSetPlacement`, `macGetAttachmentAbsolutePlacement` (as of the
//!   last clip event of the puppet), `macGetFoe`, `macInflictDamage`, `DropDead`,
//!   `PauseSpawning`, and `macTeleport` (a puppet is placed like `macSetPlacementEntity`; the
//!   player also turns to face the marker's way).
//! * The `CSamMacroEvent`s of a clip a script plays (`LeftFistDown`, `RightFistDown`).
//! * The balistas: `macDrawTool` and `macThrowToolAtTargetEntity` with their `ToolDrawn` and
//!   `ToolThrown`; the shot itself is a [`ToolThrow`] the play session launches.
//!
//! **Stand-ins**: the draw and the throw take [`TOOL_SECONDS`] each; `PauseSpawning` stops the
//! spawner (a later spawn command starts it again); `macSetLookTarget` is accepted and not
//! drawn. In
//! `GameplayWorld` a registered boss is also neither knocked back nor stopped on its path.

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_cb::MomentHandler;
use ss2_sim::record::{Record, RecordValue};
use ss2_sim::{EntityId, Transform};
use ss2_vfs::{Vfs, VfsPath};

use super::{GameplayWorld, TRIGGER_TICK_HZ, place_puppet, player_entity_id};
use crate::foe::Foe;
use crate::macros::{ActionOutcome, MacroValue};
use crate::projectile::{DamageHit, DamageTarget, DamageType, ProjectileClass};
use crate::senses::Sensitivity;
use crate::triggers::GameEvent;

/// How long drawing a tool takes, and how long throwing it takes.
pub const TOOL_SECONDS: f32 = 0.5;

/// What scripts have made of one puppet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScriptState {
    /// `macDisableAI`.
    pub ai_disabled: bool,
    /// `macSetThreatSensitivity("Dead horse")`: senses nothing.
    pub deaf: bool,
    /// `macNotifyIdle`: an `Idle` event is owed.
    pub notify_idle: bool,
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
}

/// A projectile a character was told to throw at a target, for the play session to launch.
#[derive(Clone, Copy, Debug)]
pub struct ToolThrow {
    /// The thrower.
    pub from: EntityId,
    /// What it throws at.
    pub target: EntityId,
    /// The tool's projectile.
    pub class: ProjectileClass,
}

/// A macro event of a clip: its time in seconds, its name and the places of the model's
/// attachments then.
pub(super) type ClipMoment = (f32, String, Vec<(String, Vec3)>);

/// What a script does to a fight, owed until its time.
#[derive(Clone, Debug)]
enum Due {
    Event(EntityId, String),
    /// A clip's macro event, with where the model's attachments are (world space) then.
    ClipEvent(EntityId, String, Vec<(String, Vec3)>),
    Throw(ToolThrow),
    /// A blow of a swing a script ordered (T09-198).
    Swing(ScriptBlow),
}

/// A blow of a scripted swing whose time has come (`crate::play`, T09-198).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScriptBlow {
    pub(crate) attacker: EntityId,
    pub(crate) damage: f32,
    pub(crate) blow: crate::enemy_attacks::Blow,
}

/// The world's side of the boss scripts.
#[derive(Clone, Debug, Default)]
pub(super) struct BossWorld {
    /// Blows of scripted swings for the session to land.
    blows: Vec<ScriptBlow>,
    registered: Option<(EntityId, String)>,
    /// Projectile classes of the tools the scripts name, by path.
    tools: BTreeMap<String, ProjectileClass>,
    due: Vec<(u64, Due)>,
    attachments: BTreeMap<EntityId, Vec<(String, Vec3)>>,
    throws: Vec<ToolThrow>,
    player_damage: Vec<f32>,
    /// The speed kicks have thrown the player off with, not yet applied.
    player_push: Vec3,
    /// Where a script's `macTeleport` put the player: the feet and the way to face.
    player_teleport: Option<(Vec3, Vec3)>,
    killed: usize,
}

/// The `CAIMomentHandler` a placed puppet's record refers to.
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

impl GameplayWorld {
    /// Give the placed puppets their own moment handlers (part of [`Self::spawn_level`]).
    pub(super) fn collect_boss_data(
        &mut self,
        wld_bytes: &[u8],
        records: &[Record],
        report: &ss2_sim::SpawnReport,
    ) {
        if !records.iter().any(|r| handler_ref(r).is_some()) {
            return;
        }
        let Ok(handlers) = ss2_format_cb::world_moment_handlers(wld_bytes) else {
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
    }

    /// Load the projectile of every tool (`.ctl`) the level's scripts name, before they boot.
    pub(super) fn resolve_script_tools(&mut self, vfs: &dyn Vfs) {
        for path in self.script_resources(".ctl") {
            if let Some(class) = tool_projectile(vfs, &path) {
                self.boss.tools.insert(path, class);
            }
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

    /// What a boss health bar shows: the registered boss's name (the one the script gave, else
    /// its parameter file's) and its health from 0 to 1, while it is alive.
    #[must_use]
    pub fn boss_bar(&self) -> Option<(String, f32)> {
        let (id, title) = self.boss()?;
        let puppet = self
            .puppets
            .get(&id)
            .filter(|p| p.alive && p.max_health > 0.0)?;
        let name = if title.is_empty() {
            puppet
                .params_path
                .as_deref()
                .and_then(|p| p.rsplit(['/', '\\']).next())
                .and_then(|f| f.split('.').next())
                .unwrap_or("Boss")
        } else {
            title
        };
        Some((name.to_string(), puppet.health / puppet.max_health))
    }

    /// The throws due since the last call, for the play session to launch.
    pub fn take_tool_throws(&mut self) -> Vec<ToolThrow> {
        std::mem::take(&mut self.boss.throws)
    }

    /// The boss's own body hurt the player and threw him off (its kick).
    pub(super) fn boss_kicks_player(&mut self, amount: f32, push: Vec3) {
        self.boss.player_damage.push(amount);
        self.boss.player_push += push;
    }

    /// The speed kicks gave the player since the last call.
    pub(crate) fn take_player_push(&mut self) -> Vec3 {
        std::mem::take(&mut self.boss.player_push)
    }

    /// Damage the boss and its scripts dealt the player since the last call.
    pub(crate) fn take_script_player_damage(&mut self) -> Vec<f32> {
        std::mem::take(&mut self.boss.player_damage)
    }

    /// Where a script's `macTeleport` moved the player since the last call: the new feet
    /// position and the direction to face (level).
    pub(crate) fn take_script_teleport(&mut self) -> Option<(Vec3, Vec3)> {
        self.boss.player_teleport.take()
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
                && !matches!(d, Due::Swing(b) if b.attacker == id)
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

    /// A script's swing owes the blow `blow` of `damage` in `seconds`; what the puppet plays
    /// next ([`Self::owe_clip_events`]) takes it back.
    pub(super) fn owe_blow(&mut self, seconds: f32, blow: ScriptBlow) {
        self.owe(seconds, Due::Swing(blow));
    }

    /// The blows of scripted swings since the last call.
    pub(crate) fn take_script_blows(&mut self) -> Vec<ScriptBlow> {
        std::mem::take(&mut self.boss.blows)
    }

    /// The runtime reached `tick`: send what is owed and answer `macNotifyIdle`.
    pub(super) fn boss_advance(&mut self, tick: u64) {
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
                // A blow needs a target (`docs/re/puppet-attacks.md` section 7 step 1): a
                // character that has found no foe swings at nothing.
                Due::Swing(blow) => {
                    if self
                        .puppets
                        .get(&blow.attacker)
                        .is_some_and(|p| p.alive && p.blackboard.foe.is_some())
                    {
                        self.boss.blows.push(blow);
                    }
                }
                Due::Throw(throw) => {
                    if self.puppets.get(&throw.from).is_some_and(|p| p.alive) {
                        self.boss.throws.push(throw);
                        self.boss_send(throw.from, "ToolThrown");
                    }
                }
            }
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
            let mut any = false;
            for &t in targets {
                any |= self.pause_spawner(t);
            }
            return any.then_some(ActionOutcome::Done);
        }
        if name == "macSetPlacement" {
            let Some(&MacroValue::Position(at)) = args.first() else {
                return None;
            };
            for &t in targets {
                self.move_marker(t, Vec3::from_array(at));
            }
            return Some(ActionOutcome::Done);
        }
        const PUPPET_ACTIONS: [&str; 16] = [
            "macAllowRecharging",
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
            "macThrowToolAtTargetEntity",
        ];
        if !PUPPET_ACTIONS.contains(&name) {
            return None;
        }
        let text = args.first().and_then(MacroValue::as_str).unwrap_or("");
        let mut any = false;
        for &id in targets {
            if name == "macInflictDamage" && super::player_slot_of(id).is_some() {
                let amount = args.first().and_then(MacroValue::number).unwrap_or(0.0);
                self.boss.player_damage.push(amount as f32);
                any = true;
                continue;
            }
            // T09-195: the player is the session's to move.
            if name == "macTeleport" && super::player_slot_of(id).is_some() {
                let to = args.first().and_then(MacroValue::entity);
                if let Some(place) = to.and_then(|e| self.teleport_place(e)) {
                    self.boss.player_teleport = Some(place);
                }
                any = true;
                continue;
            }
            let place = matches!(name, "macSetPlacementEntity" | "macTeleport")
                .then(|| args.first().and_then(MacroValue::entity))
                .flatten()
                .and_then(|e| self.entity_position(e));
            let Some(puppet) = self.puppets.get_mut(&id) else {
                continue;
            };
            any = true;
            match name {
                "macDisableAI" => {
                    puppet.script.ai_disabled = true;
                    puppet.actions.interrupt();
                    puppet.blackboard.forget();
                }
                "macEnableAI" => puppet.script.ai_disabled = false,
                // A missing argument allows.
                "macAllowRecharging" => {
                    puppet.script.no_recharge = args.first().is_some_and(|a| !a.truthy());
                }
                "LoseFoe" => puppet.blackboard.forget(),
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
                            params_path: puppet.params_path.clone(),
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
                "macNotifyIdle" => puppet.script.notify_idle = true,
                "macSetPlacementEntity" | "macTeleport" => {
                    if let Some(at) = place {
                        place_puppet(&mut self.model, puppet, at, 0.0);
                    }
                }
                "macInflictDamage" | "DropDead" => {
                    let amount = if name == "DropDead" {
                        super::queries::INSTAKILL_DAMAGE
                    } else {
                        args.first().and_then(MacroValue::number).unwrap_or(0.0) as f32
                    };
                    let hit = DamageHit {
                        amount,
                        damage_type: DamageType::Unset,
                        dealer: crate::play::PLAYER_TARGET,
                        direction: Vec3::ZERO,
                        point: puppet.position,
                    };
                    self.boss.killed += usize::from(puppet.receive_damage(hit));
                    // A script's damage has no attacker to turn on.
                    puppet.damaged_by = None;
                }
                "macDrawTool" => self.owe(TOOL_SECONDS, Due::Event(id, "ToolDrawn".into())),
                "macThrowToolAtTargetEntity" => {
                    let target = args.get(2).and_then(MacroValue::entity);
                    let class = self.boss.tools.get(text).copied();
                    let (Some(target), Some(class)) = (target, class) else {
                        return Some(ActionOutcome::Unsupported);
                    };
                    let throw = ToolThrow {
                        from: id,
                        target,
                        class,
                    };
                    self.owe(TOOL_SECONDS, Due::Throw(throw));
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
                    Some(Foe::Player(i)) => u32::try_from(i).map_or(MacroValue::Null, |slot| {
                        MacroValue::Entity(player_entity_id(slot))
                    }),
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
