//! `GameplayWorld`'s macro glue (roadmap T09-070, `crate::macros` module docs): load a level's
//! `CMacroEntity` placements and programs (`ss2_sim::wld_macro`), boot them once, tick them with
//! the trigger router, and route named events both ways.
//!
//! The host side of the interpreter is deliberately small: the detector commands
//! `trigger-area-rules.md` specifies (`Recharge`, `Deactivate`, `RegisterCustomDetection`,
//! `UnregisterCustomDetection`, the `GetLastActivator` query) act on this world's
//! [`TriggerRouter`]; `Send event` goes out through the same router as a delayed-by-zero
//! [`GameEvent::Named`], so a script's event reaches other scripts' handlers through exactly the
//! path a detector's own `Activated` does. **T09-072** adds the spawner commands
//! (`SpawnSimple`/`SpawnGroup`/`SpawnMaintainGroup`/`RespawnByGroup`/`SpawnOne` as actions,
//! `GetLastSpawned`/`SpawnOne` as calls, `docs/re/level-logic-api.md`'s own "action"/"action
//! (async)"/"call" tables) the same way, on [`GameplayWorld`]'s own spawner methods (T09-018,
//! T09-074). Everything else is counted as unsupported by the runtime
//! ([`crate::macros::MacroRuntime::unsupported`]).
//!
//! ## Which actions a script waits for (T09-863)
//!
//! A plain `Action` holds its script only when the action is one of these (the whole list of the
//! original, read in its code); every other goes on at once, and so does every `ActionAsync`:
//!
//! | Of | Action | The wait ends |
//! |---|---|---|
//! | a macro entity | `StartFunction` (and the `Run` statement) | with the function it started, however that ends |
//! | a mover, a static model, a camera, a character | `PlayAnimWait` | by its own clock, also when the target is destroyed (stand-in: the original waits on) |
//! | a static model | `PlayAnimNLoops` | the same |
//! | a static sound | `PlayOnceWait` | the same |
//! | a character | `AttackMelee` | the same |
//! | a character | `PatrolMarkers`, `ContinuePatrolingMarkers` | at the last marker, when it is stopped, sees a foe or dies, and when it disappears (stand-in) |
//!
//! The target holds **one** wait: the next of these actions on it ends the one before, and only its
//! own end ends it. As in the original, a mover or a sound that is played again by a plain command
//! while a script waits for it does not wake that script.
//!
//! **Not waited for here, though the original does:** a character's `AttackShoot` and a camera's
//! `StartWait`; no level of the campaign calls the first without `Async`, or the second at all.
//!
//! ## No auto-start of spawners
//!
//! T09-018 started every recognised spawner's Simple procedure right away, and T09-072 kept that
//! as a fallback for the spawners no script's program names. Both put enemies on the map that the
//! original never creates: a spawner starts idle and only a script command (or a poke) moves it
//! (`docs/re/spawner-state-machine.md` section 2). The walk in
//! [`GameplayWorld::spawners_referenced`] therefore only **counts** the spawners no script names
//! ([`GameplayWorld::spawners_unreferenced`]); of the retail data's 3,783 spawners, 582 are bound
//! by no script variable at all and stay idle exactly as in the original.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_sim::wld_macro::{
    Binding, BoolExpr, MacroBlock, MacroProgram, MacroStatement, MacroVariant, ObjExpr, ProgramRef,
    macro_program_file, macro_world_in,
};
use ss2_sim::wld_records::ParsedWld;
use ss2_sim::{EntityId, SpawnReport};
use ss2_vfs::{Vfs, VfsPath};

use super::{Alignment, GameplayWorld, TRIGGER_TICK_HZ};
use crate::macros::{ActionOutcome, MacroHost, MacroLoadReport, MacroRuntime, MacroValue};
use crate::triggers::GameEvent;

/// Most rounds of "deliver the router's events to the scripts, run what they woke, deliver the
/// events those sent" in one tick, so a chain of `Send event`s settles within the frame without
/// an endless ping-pong between two scripts hanging it.
pub const MAX_EVENT_ROUNDS: usize = 16;

/// Events one script step may raise before the rest are dropped (a handler that spawns what it
/// handles would never end).
const MAX_HELD_EVENTS: usize = 256;

/// The five script commands that can start a spawner's own procedure (`docs/re/
/// spawner-state-machine.md` section 4) — `GetLastSpawned` is deliberately not here: it only
/// reads a spawner, so a script that calls nothing else on one does not keep this module from
/// starting it itself ([`GameplayWorld::spawners_referenced`]).
const SPAWNER_START_COMMANDS: [&str; 6] = [
    "SpawnSimple",
    "SpawnGroup",
    "SpawnMaintainGroup",
    "RespawnByGroup",
    "SpawnOne",
    crate::macros::SPAWN_GROUP_ONCE,
];

/// The script commands that start an animation of a static model, a character or a camera
/// (T09-080, [`GameplayWorld::animation_targets`]).
pub(super) const ANIMATION_COMMANDS: [&str; 5] = [
    "PlayAnim",
    "PlayAnimWait",
    "PlayAnimLoop",
    "PlayAnimStay",
    "PlayAnimNLoops",
];

/// `CDoorEntity`'s own script-callable commands (T07-012, `docs/re/door-mover-rules.md` section
/// 4; `docs/re/level-logic-api.md`).
const DOOR_COMMANDS: [&str; 6] = [
    "Open",
    "Lock",
    "Unlock",
    "AssureOpened",
    "AssureLocked",
    "AutoClose",
];

/// `CAnimatedMoverEntity`'s own script-callable commands (T07-012, section 8).
const MOVER_COMMANDS: [&str; 5] = ["PlayAnim", "PlayAnimLoop", "PlayAnimWait", "Start", "Stop"];

/// Where a pending macro entity's program is.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) enum PendingProgram {
    Ready(Arc<MacroProgram>),
    File(String),
    Broken,
}

/// A macro entity read at spawn, added to the runtime at boot.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) struct PendingMacro {
    entity: EntityId,
    program: PendingProgram,
    function: String,
    vars: BTreeMap<String, MacroValue>,
}

/// The interpreter's view of this world: the whole [`GameplayWorld`], not only its
/// [`crate::triggers::TriggerRouter`] (T09-072 needs the spawner methods too) — safe to hold
/// alongside a `self.macros.something(&mut host)` call only because every caller below first
/// moves `self.macros` out into a local with [`std::mem::replace`], so `host`'s borrow of `self`
/// no longer overlaps it.
struct WorldHost<'a> {
    world: &'a mut GameplayWorld,
}

impl WorldHost<'_> {
    /// `name` on every one of `targets` by itself. Each latent one begins its own slot; the
    /// caller waits for the **last** that did (the original's thread keeps only its newest
    /// latent id), and the holders of the others are ended.
    fn each_member(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> ActionOutcome {
        let mut slots = Vec::new();
        let mut unsupported = 0;
        for &t in targets {
            match self.action(&MacroValue::Entity(t), name, args) {
                ActionOutcome::Latent(slot) => slots.push(slot),
                ActionOutcome::Unsupported => unsupported += 1,
                ActionOutcome::Done | ActionOutcome::Yield => {}
            }
        }
        match slots.pop() {
            Some(last) => {
                slots.retain(|&s| s != last);
                self.world.flow.superseded = slots;
                ActionOutcome::Latent(last)
            }
            None if unsupported == targets.len() => ActionOutcome::Unsupported,
            None => ActionOutcome::Done,
        }
    }

    /// `Recharge`/`Deactivate`/`(Un)RegisterCustomDetection` on every one of `targets` (all
    /// already checked to be detector areas by [`Self::action`]).
    fn detector_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> ActionOutcome {
        let arg_entities: Vec<EntityId> = args.iter().flat_map(MacroValue::entities).collect();
        for &t in targets {
            match name {
                "Recharge" => {
                    let _ = self.world.triggers.recharge(t);
                }
                "Deactivate" => {
                    let _ = self.world.triggers.deactivate(t);
                }
                "RegisterCustomDetection" => {
                    for &e in &arg_entities {
                        self.world.triggers.register_custom(t, e);
                    }
                }
                "UnregisterCustomDetection" => {
                    for &e in &arg_entities {
                        self.world.triggers.unregister_custom(t, e);
                    }
                }
                _ => return ActionOutcome::Unsupported,
            }
        }
        ActionOutcome::Done
    }

    /// `Open`/`Lock`/`Unlock`/`AssureOpened`/`AssureLocked`/`AutoClose` (T07-012, `docs/re/
    /// door-mover-rules.md` section 4) on every one of `targets` (all already checked to be
    /// spawned doors by [`Self::action`]). `AssureOpened`/`AssureLocked` are literally `Open`/
    /// `Lock` (the spec's own section 4: "the same two functions"); `AutoClose` is exposed to a
    /// script too, even though nothing in the retail data calls it directly (it is normally the
    /// timer's own function) — closing an already-closed or opening door simply does nothing
    /// ([`crate::mechanisms::DoorRuntime::do_closing`]'s own guard).
    fn door_action(&mut self, targets: &[EntityId], name: &str) -> ActionOutcome {
        if !DOOR_COMMANDS.contains(&name) {
            return ActionOutcome::Unsupported;
        }
        for &t in targets {
            match name {
                "Open" | "AssureOpened" => self.world.door_open(t),
                "Lock" | "AssureLocked" => self.world.door_lock(t),
                "Unlock" => self.world.door_unlock(t),
                "AutoClose" => self.world.door_touch(t),
                _ => unreachable!("checked by DOOR_COMMANDS above"),
            }
        }
        ActionOutcome::Done
    }

    /// `PlayAnim`/`PlayAnimLoop`/`PlayAnimWait`/`Start`/`Stop` (T07-012, section 8) on every one
    /// of `targets` (all already checked to be spawned movers), the clip named by the first
    /// argument (T07-060, `GameplayWorld::mover_play_named`). The level-flow route
    /// (`GameplayWorld::level_flow_action`, tried first) takes these commands with their latent
    /// wait; this one only plays.
    fn mover_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> ActionOutcome {
        if !MOVER_COMMANDS.contains(&name) {
            return ActionOutcome::Unsupported;
        }
        let clip = args.first().and_then(MacroValue::as_str);
        for &t in targets {
            match name {
                "PlayAnim" | "PlayAnimWait" => self.world.mover_play_named(t, clip, false),
                "PlayAnimLoop" | "Start" => self.world.mover_play_named(t, clip, true),
                "Stop" => self.world.mover_stop(t),
                _ => unreachable!("checked by MOVER_COMMANDS above"),
            }
        }
        ActionOutcome::Done
    }

    /// `SpawnSimple`/`SpawnGroup`/`SpawnMaintainGroup`/`RespawnByGroup`/`SpawnOne` as a fire-and-
    /// forget action (`docs/re/level-logic-api.md`'s own "action"/"action (async)" tables — a
    /// script that does not keep `SpawnOne`'s own return value calls it this way) on every one of
    /// `targets` (all already checked to be recognised spawners by [`Self::action`]). Whether
    /// the script used a plain or an `Async` action makes no difference here: none of these ever
    /// has to suspend a thread (module docs on [`crate::macros::ActionOutcome::Yield`]), so this
    /// always returns [`ActionOutcome::Done`] once the name itself is recognised.
    fn spawner_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> ActionOutcome {
        // T09-159: the dropship (or aircraft) the spawnees are to come out of.
        if name == "SetSpawnSource" {
            let source = args.first().and_then(MacroValue::entity);
            for &t in targets {
                self.world.set_spawn_source(t, source);
            }
            return ActionOutcome::Done;
        }
        if !SPAWNER_START_COMMANDS.contains(&name) {
            return ActionOutcome::Unsupported;
        }
        let effective = self.world.spawn_effective;
        for &t in targets {
            match name {
                "SpawnSimple" => {
                    let _ = self.world.trigger_spawner_simple(t, &effective);
                }
                "SpawnGroup" => {
                    let _ = self.world.trigger_spawner_group(t, &effective);
                }
                crate::macros::SPAWN_GROUP_ONCE => {
                    let _ = self.world.start_spawner_group_once(t, &effective);
                }
                "SpawnMaintainGroup" => {
                    let _ = self.world.trigger_spawner_maintain_group(t, &effective);
                }
                "RespawnByGroup" => {
                    let _ = self.world.trigger_spawner_respawn_by_group(t, &effective);
                }
                "SpawnOne" => {
                    let _ = self.world.trigger_spawner_spawn_one(t);
                }
                _ => unreachable!("checked by SPAWNER_START_COMMANDS above"),
            }
        }
        ActionOutcome::Done
    }
}

impl MacroHost for WorldHost<'_> {
    fn superseded(&mut self) -> Vec<EntityId> {
        std::mem::take(&mut self.world.flow.superseded)
    }

    fn action(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> ActionOutcome {
        let mut targets = target.entities();
        // T09-793: the original calls an action on every member of a group by itself, and a member
        // that is gone is called for nothing: the others still get theirs. Nobody left (or an
        // empty group) is an action done.
        targets.retain(|&t| !self.world.is_gone(t));
        if targets.is_empty() {
            return ActionOutcome::Done;
        }
        // T07-058: an animation command on a group is each member's own, whatever their classes.
        if targets.len() > 1
            && (ANIMATION_COMMANDS.contains(&name)
                || matches!(name, "PlayOnceWait" | "AttackMelee"))
        {
            return self.each_member(&targets, name, args);
        }
        // T09-020d: the diamond hands' `Disable` and `SetHealthRatio`.
        if let Some(outcome) = self.world.diamond_action(&targets, name, args) {
            return outcome;
        }
        // T06-005: `SetMusic`/`ForceMusic`/`SetMusicVolume` of the world-info entity.
        if let Some(outcome) = self.world.music_action(&targets, name, args) {
            return outcome;
        }
        // T09-027b: `ActivateTimer`/`StopTimer` of the world-info entity.
        if let Some(outcome) = self.world.timer_action(&targets, name, args) {
            return outcome;
        }
        // T09-020g: `macTheEndSequence` of the world-info entity.
        if let Some(outcome) = self.world.end_sequence_action(&targets, name, args) {
            return outcome;
        }
        // T09-172: `macAddScore` of the world-info entity.
        if let Some(outcome) = self.world.score_action(&targets, name, args) {
            return outcome;
        }
        // T09-534: `TeleportPlayersToCurentChapter` of the world-info entity.
        if let Some(outcome) = self.world.chapter_teleport_action(&targets, name) {
            return outcome;
        }
        // T09-535: `Link` and `Unlink` of a joint entity.
        if let Some(outcome) = self.world.external_joint_action(&targets, name, args) {
            return outcome;
        }
        // T09-175: `macPickTool` and `macThrowPickedToolAtTargetEntity` of a character.
        if let Some(outcome) = self.world.pick_action(&targets, name, args) {
            return outcome;
        }
        // T09-073: the level-flow commands (latent mover animations, objectives, beacons, …).
        if let Some(outcome) = self.world.level_flow_action(&targets, name, args) {
            return outcome;
        }
        // T09-171: who the puppets may fight (`foes_glue` module).
        if let Some(outcome) = self.world.foe_action(&targets, name, args) {
            return outcome;
        }
        // T09-020a: what a boss arena asks of the fight (`boss` module).
        if let Some(outcome) = self.world.boss_action(&targets, name, args) {
            return outcome;
        }
        // T09-080: `PlayAnim*` on static models, characters and cameras.
        if let Some(outcome) = self.world.macro_anim_action(&targets, name, args) {
            return outcome;
        }
        // T09-076: `ReportDamage`/`BeInvulnerable` (`entities_queries` module docs).
        if let Some(outcome) = self.world.state_action(&targets, name, args) {
            return outcome;
        }
        // T09-084: `DestroyOnePhase` on props.
        if let Some(outcome) = self.world.prop_action(&targets, name, args) {
            return outcome;
        }
        // T09-163: what kind of damage a static model takes.
        if let Some(outcome) = self.world.scenery_action(&targets, name, args) {
            return outcome;
        }
        // T09-158: the generic motors that hold the weight plates.
        if let Some(outcome) = self.world.motor_action(&targets, name, args) {
            return outcome;
        }
        // T09-166: `Activate` and `Deactivate` of a bouncer.
        if let Some(outcome) = self.world.bouncer_action(&targets, name) {
            return outcome;
        }
        // T09-255: `StartShaking` and `StopShaking` of a camera shaker.
        if let Some(outcome) = self.world.shaker_action(&targets, name) {
            return outcome;
        }
        // T09-162: the commands of rides.
        if let Some(outcome) = self.world.ride_action(&targets, name, args) {
            return outcome;
        }
        // T09-046: tactics and patrols of puppets.
        if let Some(outcome) = self.world.patrol_action(&targets, name, args) {
            return outcome;
        }
        // T07-012: a door also owns a trigger area (its own detection hull, `spawn_records`
        // module docs), so it must be checked *before* the plain-detector branch below, or its
        // own `Open`/`Lock`/… commands would be misrouted into `detector_action` and refused.
        if targets.iter().all(|&t| self.world.doors.contains_key(&t)) {
            return self.door_action(&targets, name);
        }
        if targets.iter().all(|&t| self.world.movers.contains_key(&t)) {
            return self.mover_action(&targets, name, args);
        }
        if targets
            .iter()
            .all(|&t| self.world.triggers.area(t).is_some())
        {
            return self.detector_action(&targets, name, args);
        }
        if targets
            .iter()
            .all(|&t| self.world.spawner_setups.contains_key(&t))
        {
            return self.spawner_action(&targets, name, args);
        }
        // `Chapter.Start` (`chapter-restore.md` section 5): in the retail game the same
        // activation as the chapter's own `OnTrigger`.
        if name == "Start" && targets.iter().all(|&t| self.world.chapters.contains(t)) {
            for &t in &targets {
                self.world.activate_chapter(t);
            }
            return ActionOutcome::Done;
        }
        self.world.note_unsupported_action(&targets, name);
        ActionOutcome::Unsupported
    }

    fn advance(&mut self, tick: u64) -> Vec<EntityId> {
        let mut ended = self.world.flow_advance(tick);
        self.world.boss_advance(tick);
        // T09-046: the patrols a script started that have ended.
        ended.extend(self.world.take_patrol_latent_ends());
        ended
    }

    // T09-181. A detector a script deactivated without anyone in it has not reported.
    fn never_raises_again(&mut self, object: EntityId, event: &str) -> bool {
        event == "Activated"
            && self
                .world
                .triggers
                .area(object)
                .is_some_and(|area| !area.custom && area.activated && area.last_activator.is_some())
    }

    fn is_gone(&self, entity: EntityId) -> bool {
        self.world.is_gone(entity)
    }

    fn name_of(&self, entity: EntityId) -> String {
        let name = self.world.entity_name(entity).unwrap_or("?");
        format!("{name}#{}", entity.index())
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.world.triggers.send_after(
            GameEvent::Named {
                name: name.to_string(),
                object,
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
    }

    fn call(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> Option<MacroValue> {
        match name {
            // T09-161: a fraction in [0, 1) (the dino's patrol pauses, the neanderthals' delays).
            "macRnd" => Some(MacroValue::Float(f64::from(
                self.world.script_rng.next_fraction(),
            ))),
            // T09-102: `CWorldInfoEntity::macIsSinglePlayer`, the game info's mode.
            "macIsSinglePlayer" => Some(MacroValue::Bool(self.world.single_player)),
            // T09-540: a text effect entity's configuration, which `SetText` asks for; the
            // entity stands for it. Anything else (a variable bound to nothing too) has none.
            "GetTextConfig" => Some(self.world.flow_text_config(target)),
            // T09-080: the character's `PlayAnimNet` also answers the clip's length.
            "PlayAnimNet" => {
                let target = target.entity()?;
                self.world.macro_anim_call(target, name, args)
            }
            // T09-027b: a player or a puppet that is still alive (the levels' safety timers ask
            // it of every player before they move the level on).
            "macIsAlive" => Some(MacroValue::Bool(target.entity().is_some_and(|t| {
                self.world.players.get(&t).is_some_and(|p| p.alive)
                    || self.world.puppets.get(&t).is_some_and(|p| p.alive)
            }))),
            // T09-162: a rider's ride and a ride's rider.
            "GetRide" | "GetRiderOnSeat" => self.world.ride_call(target, name, args),
            // T09-046: the last marker a puppet's patrol reached.
            "GetLastReachedMarker" => self.world.patrol_call(target.entity()?, name),
            "GetLastActivator" => {
                let area = self.world.triggers.area(target.entity()?)?;
                Some(
                    area.last_activator
                        .map_or(MacroValue::Null, MacroValue::Entity),
                )
            }
            // `docs/re/level-logic-api.md`'s own "call" table: a script that keeps `SpawnOne`'s
            // own return value calls it this way instead of (or as well as, in different places)
            // the fire-and-forget form above.
            // T09-020g: the player whose birth the world info's `PlayerBorn` tells.
            "macGetBornPlayer" => Some(
                self.world
                    .born_player()
                    .map_or(MacroValue::Null, MacroValue::Entity),
            ),
            // T09-559: `GetPlayer` of the world info, meant for debugging only in the original
            // (it warns): the player the game info holds, here the first player in the game.
            "GetPlayer" => Some(
                self.world
                    .first_player()
                    .map_or(MacroValue::Null, MacroValue::Entity),
            ),
            "GetLastSpawned" => Some(
                self.world
                    .last_spawned(target.entity()?)
                    .map_or(MacroValue::Null, MacroValue::Entity),
            ),
            "SpawnOne" => Some(
                self.world
                    .trigger_spawner_spawn_one(target.entity()?)
                    .map_or(MacroValue::Null, MacroValue::Entity),
            ),
            // T09-071 (`docs/re/level-logic-api.md`'s own top of the unsupported-call table,
            // `crate::entities::GameplayWorld::closest_player`/`players_in_range`/`characters`
            // module docs: the real signature and defaults, read from `Sam2Game.dll` as a
            // reference per `BRIEF_COMMON.md`, not copied). The call's own target is ignored —
            // every reading of these on `CWorldInfoEntity` takes the position to search from as
            // an *argument*, not from the target itself.
            "GetClosestPlayer" => {
                let from = self.position_arg(args, 0);
                let max_distance = self.float_arg(args, 1);
                Some(
                    self.world
                        .closest_player(from, max_distance)
                        .map_or(MacroValue::Null, MacroValue::Entity),
                )
            }
            // T09-552: every entity of a class or of one derived from it (the boss arenas ask
            // for all `CStaticModelEntity` to break the ones that break). An unknown class
            // names none.
            "macGetAllEntitiesOfClass" => {
                let class_name = args.first().and_then(MacroValue::as_str).unwrap_or("");
                Some(MacroValue::Entities(
                    self.world.entities_of_class(class_name),
                ))
            }
            "GetAllPlayersInRange" => {
                let from = self.position_arg(args, 0);
                let max_distance = self.float_arg(args, 1);
                Some(MacroValue::Entities(
                    self.world.players_in_range(from, max_distance),
                ))
            }
            "GetCharacters" => {
                let class_name = args.first().and_then(MacroValue::as_str).unwrap_or("");
                let alignment = args
                    .get(1)
                    .and_then(MacroValue::as_str)
                    .and_then(alignment_of);
                let from = args.get(2).and_then(MacroValue::entity).map(|e| {
                    (
                        self.world.entity_position(e).unwrap_or(Vec3::ZERO),
                        self.float_arg(args, 3),
                    )
                });
                Some(MacroValue::Entities(
                    self.world.characters(class_name, alignment, from),
                ))
            }
            // `CLocatorEntity::IsInside` (`crate::entities::LocatorVolume::contains` docs on what
            // is simplified); a target that is not a spawned locator falls back to the roadmap
            // line's own framing of this call, "a player inside a detector or area", testing
            // against a *trigger area*'s own sphere instead (a pure spatial read either way: no
            // touch/activation side effect, so it never changes `last_activator`).
            //
            // T09-076: the probed entity is whatever the script's variable holds, and the retail
            // scripts probe with `GetClosestPlayer(locator, range)`'s result, which is **null
            // whenever no player is in range** (nearly always). The original answers *false* for
            // a handle that does not resolve; this host used to give "no answer", which is the
            // 250 runtime-unsupported uses of the call (every one of them
            // `Player = GetClosestPlayer(DoorLocator, 10); DoorLocator.IsInside(Player)`).
            "IsInside" => {
                let target_id = target.entity()?;
                let area = self.world.triggers.area(target_id);
                if !self.world.locators.contains_key(&target_id) && area.is_none() {
                    return None;
                }
                let Some(pos) = args
                    .first()
                    .and_then(MacroValue::entity)
                    .and_then(|probe| self.world.entity_position(probe))
                else {
                    return Some(MacroValue::Bool(false));
                };
                // A player is probed with its hull (the original tests the probed entity's
                // bounding box), anything else with its placement.
                let probe = args.first().and_then(MacroValue::entity)?;
                if let Some(hull) = self.world.player_hull(probe) {
                    if let Some(inside) = self.world.locator_has_player(target_id, &hull) {
                        return Some(MacroValue::Bool(inside));
                    }
                    let toucher = crate::triggers::Toucher::player(probe, &hull);
                    return Some(MacroValue::Bool(area?.touches(&toucher)));
                }
                // T09-142: a puppet too is probed with its bounding box, here its hull's.
                if let Some(puppet) = self.world.puppet(probe) {
                    let toucher =
                        crate::triggers::Toucher::puppet(probe, &puppet.hull, puppet.position);
                    if let Some(inside) = self.world.locator_has_puppet(target_id, probe) {
                        return Some(MacroValue::Bool(inside));
                    }
                    return Some(MacroValue::Bool(area?.touches(&toucher)));
                }
                if let Some(inside) = self.world.locator_is_inside(target_id, pos) {
                    return Some(MacroValue::Bool(inside));
                }
                Some(MacroValue::Bool(area?.contains(pos)))
            }
            // T09-076: health getters, distance, group helpers (`entities_queries` module docs).
            // T09-020d: the diamond hands, and the nearest entity of a class.
            "GetHealthRatio" | "GetRandomBeamPassingDiamond" | "GetClosestEntity" => {
                self.world.diamond_call(target, name, args)
            }
            _ => self
                .world
                .boss_call(target, name, args)
                .or_else(|| self.world.query_call(target, name, args)),
        }
    }
}

/// `"Good"`/`"Evil"`/`"Neutral"` to [`Alignment`] (`GetCharacters`'s own second argument,
/// `crate::entities::GameplayWorld::characters` module docs); any other string (including empty)
/// is "no alignment filter", matching the original's own fall-through.
fn alignment_of(s: &str) -> Option<Alignment> {
    match s {
        "Good" => Some(Alignment::Good),
        "Evil" => Some(Alignment::Evil),
        "Neutral" => Some(Alignment::Neutral),
        _ => None,
    }
}

impl WorldHost<'_> {
    /// `args[index]`, resolved to a world position the same way the real calls do: an entity
    /// argument's own [`GameplayWorld::entity_position`], or the world origin when the argument
    /// is missing, `NULL`, or an entity this slice cannot place (`Sam2Game.dll`'s own default
    /// vector for an unresolved handle, read as a reference, not copied).
    fn position_arg(&self, args: &[MacroValue], index: usize) -> Vec3 {
        args.get(index)
            .and_then(MacroValue::entity)
            .and_then(|e| self.world.entity_position(e))
            .unwrap_or(Vec3::ZERO)
    }

    /// `args[index]` as a distance/range, defaulting to "unlimited" when missing or not a number
    /// — the original's own default when the script omits a trailing `float` argument
    /// (`macIsArgDefault`, read as a reference per `BRIEF_COMMON.md`).
    fn float_arg(&self, args: &[MacroValue], index: usize) -> f32 {
        args.get(index)
            .and_then(MacroValue::number)
            .map_or(f32::MAX, |v| v as f32)
    }
}

fn value(binding: &Binding, entity_of: &BTreeMap<u32, EntityId>) -> Option<MacroValue> {
    let entity = |oid: &u32| entity_of.get(oid).copied();
    Some(match binding {
        Binding::Entity(Some(oid)) => entity(oid).map_or(MacroValue::Null, MacroValue::Entity),
        Binding::Entity(None) => MacroValue::Null,
        Binding::Entities(oids) => MacroValue::Entities(oids.iter().filter_map(entity).collect()),
        Binding::Resource(Some(path)) => MacroValue::Str(path.clone()),
        Binding::Resource(None) => MacroValue::Null,
        Binding::Int(i) => MacroValue::Int(*i),
        Binding::Float(f) => MacroValue::Float(*f),
        Binding::Str(s) => MacroValue::Str(s.clone()),
        Binding::Void => return None,
    })
}

impl GameplayWorld {
    /// Read the level's `CMacroEntity` placements and programs (`ss2_sim::wld_macro`) and queue
    /// them for the chapter boot (module docs). `report` is the spawn of the same bytes: it maps
    /// each record (object id) to its entity, for `This` and the variable bindings. Called by
    /// [`Self::spawn_level`]; a program that does not parse only loses that script.
    pub fn load_macros(&mut self, wld: &ParsedWld<'_>, report: &SpawnReport) {
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(oid, e)| Some((oid, e?)))
            .collect();
        let world = macro_world_in(wld);
        let mut programs: BTreeMap<u32, Option<Arc<MacroProgram>>> = BTreeMap::new();
        for (&pid, parsed) in &world.programs {
            match parsed {
                Ok(p) => {
                    self.macro_load.programs_parsed += 1;
                    programs.insert(pid, Some(Arc::new(p.clone())));
                }
                Err(e) => {
                    self.macro_load.programs_failed += 1;
                    tracing::warn!(error = %e, program = pid, "T09-070: a macro program does not parse");
                    programs.insert(pid, None);
                }
            }
        }
        for desc in &world.entities {
            self.macro_load.entities += 1;
            let Some(&entity) = entity_of.get(&desc.entity) else {
                continue;
            };
            let program = match &desc.program {
                ProgramRef::Embedded(pid) => match programs.get(pid) {
                    Some(Some(p)) => PendingProgram::Ready(Arc::clone(p)),
                    _ => PendingProgram::Broken,
                },
                ProgramRef::File(path) => {
                    self.macro_load.files_pending += 1;
                    PendingProgram::File(path.clone())
                }
                ProgramRef::Missing => PendingProgram::Broken,
            };
            let vars: BTreeMap<String, MacroValue> = desc
                .variables
                .iter()
                .filter(|(name, _)| !name.is_empty())
                .filter_map(|(name, b)| Some((name.clone(), value(b, &entity_of)?)))
                .collect();
            // Diagnostics: an entity with no editor name (a spawner) is known by the first
            // script variable bound to it.
            for (name, v) in &vars {
                if let MacroValue::Entity(e) = v {
                    self.names.entry(*e).or_insert_with(|| name.clone());
                }
            }
            self.macro_pending.push(PendingMacro {
                entity,
                program,
                function: desc.function.clone(),
                vars,
            });
        }
    }

    /// The external `.mac` files the level's macro entities still need (distinct, sorted).
    #[must_use]
    pub fn macro_files_wanted(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .macro_pending
            .iter()
            .filter_map(|p| match &p.program {
                PendingProgram::File(path) => Some(path.clone()),
                _ => None,
            })
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Provide the bytes of the `.mac` file `path` (`None`: it could not be read); every pending
    /// macro entity naming it gets the parsed program (or stays inert if it does not parse).
    pub fn provide_macro_file(&mut self, path: &str, bytes: Option<&[u8]>) {
        let parsed = bytes.map(macro_program_file);
        let program = match parsed {
            Some(Ok(p)) => {
                self.macro_load.files_loaded += 1;
                PendingProgram::Ready(Arc::new(p))
            }
            Some(Err(e)) => {
                tracing::warn!(error = %e, path, "T09-070: a .mac file does not parse");
                self.macro_load.files_failed += 1;
                PendingProgram::Broken
            }
            None => {
                self.macro_load.files_failed += 1;
                PendingProgram::Broken
            }
        };
        for p in &mut self.macro_pending {
            if matches!(&p.program, PendingProgram::File(f) if f == path) {
                p.program = program.clone();
                self.macro_load.files_pending = self.macro_load.files_pending.saturating_sub(1);
            }
        }
    }

    /// [`Self::provide_macro_file`] for every [`Self::macro_files_wanted`], read from `vfs`.
    pub fn resolve_macro_files(&mut self, vfs: &dyn Vfs) {
        for path in self.macro_files_wanted() {
            let bytes = VfsPath::new(&path).ok().and_then(|p| vfs.read(&p).ok());
            self.provide_macro_file(&path, bytes.as_deref());
        }
        // T09-080: with every program in, the static models they play animations on get their
        // models' clip lengths.
        self.resolve_animation_lengths(vfs);
        // T09-277: and the doors among the detached placements get the hulls their clips move.
        self.resolve_part_hulls(vfs);
        // T09-075: the external spawn effect configurations the spawners name.
        self.resolve_spawn_effects(vfs);
    }

    /// What [`Self::load_macros`] (and the `.mac` files provided since) found.
    #[must_use]
    pub const fn macro_load_report(&self) -> &MacroLoadReport {
        &self.macro_load
    }

    /// The level's macro interpreter: instances, threads, unsupported-command counts.
    #[must_use]
    pub const fn macros(&self) -> &MacroRuntime {
        &self.macros
    }

    /// Add one macro instance directly (tests, tools): `This` is `entity`.
    pub fn add_macro_instance(
        &mut self,
        entity: EntityId,
        program: Arc<MacroProgram>,
        function: &str,
        vars: BTreeMap<String, MacroValue>,
    ) {
        self.macro_pending.push(PendingMacro {
            entity,
            program: PendingProgram::Ready(program),
            function: function.to_string(),
            vars,
        });
    }

    /// The chapter boot (`crate::macros` module docs): add every pending instance with a program,
    /// in entity order, and run each once. Later calls do nothing. Spawners are started **only**
    /// by what the scripts command (`docs/re/spawner-state-machine.md` section 2: state 0 "waits
    /// for a script command or a poke"); the ones no script names are merely counted
    /// ([`Self::spawners_unreferenced`]) and stay idle.
    pub fn boot_macros(&mut self) {
        if self.macros.booted() {
            return;
        }
        self.boot_static_animations();
        // Computed from `self.macro_pending` before the loop below consumes it.
        let referenced = self.spawners_referenced();
        for p in std::mem::take(&mut self.macro_pending) {
            if let PendingProgram::Ready(program) = p.program {
                let auto_start = !self.macro_idle.contains(&p.entity);
                self.macros.add_instance_with_auto_start(
                    p.entity,
                    program,
                    &p.function,
                    p.vars,
                    auto_start,
                );
            }
        }
        // `chapter-restore.md` section 3, step 15: the music starts over before the scripts run
        // (step 18), so what the first line of one forces is what the level plays (T06-069; the
        // other way round the last level and the arenas had none).
        self.boot_music();
        // `self.macros` is moved out so `host` can borrow the rest of `self` (module docs on
        // `WorldHost`); every spawner/trigger field it touches is disjoint from this one.
        self.with_macros(|macros, host| macros.boot(host));
        // `chapter-restore.md` section 3, steps 18 to 21: the chapter's `Started` (and `Booted`)
        // follow the macro boot, so the scripts' first `Wait`s are already in place to see them.
        self.start_first_chapter();
        self.pump_macro_events();
        self.spawners_unreferenced = self
            .spawner_ids()
            .filter(|id| !referenced.contains(id))
            .count();
    }

    /// Advance the scripts by `dt` (their think queue and condition polls), then settle the events
    /// they sent ([`MAX_EVENT_ROUNDS`]).
    pub(super) fn think_macros(&mut self, dt: f32) {
        self.with_macros(|macros, host| macros.think(dt, host));
        self.pump_macro_events();
    }

    /// One named event to the scripts (from `classify_delivered`, or a spawner's own
    /// `Self::raise_spawner_event`).
    pub(super) fn deliver_macro_event(&mut self, name: &str, object: Option<EntityId>) {
        if let Some(held) = &mut self.held_script_events {
            held.push_back((name.to_string(), object));
            return;
        }
        if !self.macros.booted() {
            return;
        }
        self.with_macros(|macros, host| macros.deliver_event(name, object, host));
    }

    /// Run the scripts with the runtime moved out of `self`, so the host can borrow the rest
    /// (module docs on `WorldHost`). What the scripts raise meanwhile (the `SpawneeAvailable`
    /// of their own `SpawnOne`) waits, in order, until the running step is over.
    fn with_macros(&mut self, run: impl FnOnce(&mut MacroRuntime, &mut WorldHost<'_>)) {
        let mut macros = std::mem::replace(&mut self.macros, MacroRuntime::new(TRIGGER_TICK_HZ));
        self.held_script_events = Some(Default::default());
        run(&mut macros, &mut WorldHost { world: self });
        for _ in 0..MAX_HELD_EVENTS {
            let held = self.held_script_events.as_mut();
            let Some((name, object)) = held.and_then(|h| h.pop_front()) else {
                break;
            };
            macros.deliver_event(&name, object, &mut WorldHost { world: self });
        }
        self.held_script_events = None;
        self.macros = macros;
    }

    fn pump_macro_events(&mut self) {
        for _ in 0..MAX_EVENT_ROUNDS {
            let report = self.triggers.drain();
            if report.delivered.is_empty() {
                return;
            }
            self.classify_delivered(&report.delivered);
        }
    }

    /// The resource files ending in `extension` that the pending scripts' variables name.
    pub(super) fn script_resources(&self, extension: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .macro_pending
            .iter()
            .flat_map(|p| p.vars.values())
            .filter_map(MacroValue::as_str)
            .filter(|s| s.to_ascii_lowercase().ends_with(extension))
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Every entity that some pending macro instance's own program names, statically (the same
    /// best-effort walk as [`Self::spawners_referenced`]), as the target of an animation command
    /// ([`ANIMATION_COMMANDS`]): the entities whose model's animation lengths the app resolves at
    /// level load ([`Self::resolve_animation_lengths`]).
    pub(super) fn animation_targets(&self) -> BTreeSet<EntityId> {
        let mut out = BTreeSet::new();
        for p in &self.macro_pending {
            let PendingProgram::Ready(program) = &p.program else {
                continue;
            };
            for f in &program.functions {
                walk_block(&f.body, p.entity, &p.vars, &ANIMATION_COMMANDS, &mut out);
                for h in &f.handlers {
                    walk_block(&h.body, p.entity, &p.vars, &ANIMATION_COMMANDS, &mut out);
                }
            }
        }
        out
    }

    /// Every animation command ([`ANIMATION_COMMANDS`] and the stops) some pending macro
    /// instance's own program issues on a target it names statically, with the clip name when the
    /// first argument is a literal or a variable bound to a string: `(target, command, clip)`.
    pub(super) fn animation_uses(&self) -> Vec<(EntityId, String, Option<String>)> {
        const NAMES: [&str; 8] = [
            "PlayAnim",
            "PlayAnimWait",
            "PlayAnimLoop",
            "PlayAnimStay",
            "PlayAnimNLoops",
            "StopAnim",
            "StopAllAnims",
            "PlayAnimNet",
        ];
        let mut out = Vec::new();
        for p in &self.macro_pending {
            let PendingProgram::Ready(program) = &p.program else {
                continue;
            };
            for f in &program.functions {
                walk_uses(&f.body, p.entity, &p.vars, &NAMES, &mut out);
                for h in &f.handlers {
                    walk_uses(&h.body, p.entity, &p.vars, &NAMES, &mut out);
                }
            }
        }
        out
    }

    /// Every spawner this world recognises that some pending macro instance's own program names,
    /// anywhere in any of its functions or `On` handlers, as the target of one of the five spawn
    /// commands ([`SPAWNER_START_COMMANDS`]) — a static best-effort walk (a diagnostic, module
    /// docs on [`WorldHost`]): only an `ObjExpr::This` or an `ObjExpr::Var` bound in that same
    /// instance's own variables (a group variable or `foreach` variable names all its members)
    /// resolves to entities; a target built some other way (a call's result, an argument, a second
    /// instance reached through `Run`) is not resolved and such a spawner counts as unreferenced.
    fn spawners_referenced(&self) -> BTreeSet<EntityId> {
        let mut out = BTreeSet::new();
        for p in &self.macro_pending {
            let PendingProgram::Ready(program) = &p.program else {
                continue;
            };
            for f in &program.functions {
                walk_block(
                    &f.body,
                    p.entity,
                    &p.vars,
                    &SPAWNER_START_COMMANDS,
                    &mut out,
                );
                for h in &f.handlers {
                    walk_block(
                        &h.body,
                        p.entity,
                        &p.vars,
                        &SPAWNER_START_COMMANDS,
                        &mut out,
                    );
                }
            }
        }
        out.retain(|e| self.spawner_setups.contains_key(e));
        out
    }
}

/// `object`'s entities, resolved only for the two forms [`GameplayWorld::spawners_referenced`]
/// can know statically: `This` (`this`) and a bound variable (`vars`) — a variable bound to a
/// whole **group** names every member (a `SpawnSimple` on a group variable starts each spawner in
/// it, and so does a `foreach` loop variable, bound by [`walk_block`] to its collection's
/// members). Anything else (a call's result, an argument, arithmetic, …) is simply not resolved.
fn resolve_static_targets(
    object: &ObjExpr,
    this: EntityId,
    vars: &BTreeMap<String, MacroValue>,
) -> Vec<EntityId> {
    match object {
        ObjExpr::This => vec![this],
        ObjExpr::Var(name) => vars.get(name).map(MacroValue::entities).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Walk every [`ObjExpr`] nested inside `expr` (a call's own object, an assignment's value,
/// arithmetic's operands, negation) for a [`SPAWNER_START_COMMANDS`] call, recording its
/// statically resolved target in `out`.
fn walk_obj_expr(
    expr: &ObjExpr,
    this: EntityId,
    vars: &BTreeMap<String, MacroValue>,
    names: &[&str],
    out: &mut BTreeSet<EntityId>,
) {
    match expr {
        ObjExpr::Call { object, name, .. } => {
            if names.contains(&name.as_str())
                && let Some(o) = object.as_deref()
            {
                out.extend(resolve_static_targets(o, this, vars));
            }
            if let Some(o) = object {
                walk_obj_expr(o, this, vars, names, out);
            }
        }
        ObjExpr::Assign { value, .. } => walk_obj_expr(value, this, vars, names, out),
        ObjExpr::Arith { left, right, .. } => {
            walk_obj_expr(left, this, vars, names, out);
            walk_obj_expr(right, this, vars, names, out);
        }
        ObjExpr::Neg(a) => walk_obj_expr(a, this, vars, names, out),
        ObjExpr::Var(_)
        | ObjExpr::This
        | ObjExpr::Null
        | ObjExpr::Float(_)
        | ObjExpr::Int(_)
        | ObjExpr::Str(_) => {}
    }
}

/// Walk every [`ObjExpr`] nested inside a [`BoolExpr`] (a comparison's sides, an object
/// condition, an event's own object expressions, …) the same way as [`walk_obj_expr`].
fn walk_bool_expr(
    expr: &BoolExpr,
    this: EntityId,
    vars: &BTreeMap<String, MacroValue>,
    names: &[&str],
    out: &mut BTreeSet<EntityId>,
) {
    match expr {
        BoolExpr::Object(o) => walk_obj_expr(o, this, vars, names, out),
        BoolExpr::Compare { left, right, .. } => {
            walk_obj_expr(left, this, vars, names, out);
            walk_obj_expr(right, this, vars, names, out);
        }
        BoolExpr::Not(a) | BoolExpr::Every(a) => walk_bool_expr(a, this, vars, names, out),
        BoolExpr::Counter { inner, .. } => walk_bool_expr(inner, this, vars, names, out),
        BoolExpr::Or(a, b) | BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
            walk_bool_expr(a, this, vars, names, out);
            walk_bool_expr(b, this, vars, names, out);
        }
        BoolExpr::Event { events, .. } => {
            for (o, _) in events {
                walk_obj_expr(o, this, vars, names, out);
            }
        }
        BoolExpr::Time(e) => walk_obj_expr(e, this, vars, names, out),
        BoolExpr::True | BoolExpr::False => {}
    }
}

/// Walk every statement of `block` (recursing into every nested block: `If`/`else If`/`else`,
/// `foreach`, `for`, a bare `{ … }`) collecting the own statically resolved target of an action
/// named in `names` (the spawn commands, [`SPAWNER_START_COMMANDS`], or the animation commands,
/// [`ANIMATION_COMMANDS`]) into `out`, and every nested expression the same way.
fn walk_block(
    block: &MacroBlock,
    this: EntityId,
    vars: &BTreeMap<String, MacroValue>,
    names: &[&str],
    out: &mut BTreeSet<EntityId>,
) {
    for stmt in &block.statements {
        match stmt {
            MacroStatement::Action { object, name, .. } => {
                if names.contains(&name.as_str()) {
                    out.extend(resolve_static_targets(object, this, vars));
                }
                walk_obj_expr(object, this, vars, names, out);
            }
            MacroStatement::Wait(c) => walk_bool_expr(c, this, vars, names, out),
            MacroStatement::Assign { value, .. } => walk_obj_expr(value, this, vars, names, out),
            MacroStatement::SendEvent { object, .. } => {
                walk_obj_expr(object, this, vars, names, out)
            }
            MacroStatement::If { clauses, otherwise } => {
                for (c, b) in clauses {
                    walk_bool_expr(c, this, vars, names, out);
                    walk_block(b, this, vars, names, out);
                }
                if let Some(b) = otherwise {
                    walk_block(b, this, vars, names, out);
                }
            }
            MacroStatement::Run { object, .. } => walk_obj_expr(object, this, vars, names, out),
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                // The loop variable stands for every member of the collection in turn: bind it to
                // the whole group for the walk of the body (shadowing any outer binding).
                let mut inner = vars.clone();
                let members = vars.get(collection).cloned().unwrap_or_default();
                inner.insert(var.clone(), members);
                walk_block(body, this, &inner, names, out);
            }
            MacroStatement::For {
                init,
                condition,
                step,
                body,
            } => {
                walk_obj_expr(init, this, vars, names, out);
                walk_bool_expr(condition, this, vars, names, out);
                walk_obj_expr(step, this, vars, names, out);
                walk_block(body, this, vars, names, out);
            }
            MacroStatement::Print { value, .. } => {
                if let Some(v) = value {
                    walk_obj_expr(v, this, vars, names, out);
                }
            }
            MacroStatement::Block(b) => walk_block(b, this, vars, names, out),
            MacroStatement::HandledBlock { body, handlers } => {
                walk_block(body, this, vars, names, out);
                for h in handlers {
                    walk_block(&h.body, this, vars, names, out);
                }
            }
            MacroStatement::VarHint { .. }
            | MacroStatement::Break
            | MacroStatement::ExitThread
            | MacroStatement::ExitAllThreads
            | MacroStatement::Error => {}
        }
    }
}

/// Walk the statements of `block` (the same nesting as [`walk_block`]) collecting the actions
/// named in `names` as `(target, name, first argument as a string)`.
fn walk_uses(
    block: &MacroBlock,
    this: EntityId,
    vars: &BTreeMap<String, MacroValue>,
    names: &[&str],
    out: &mut Vec<(EntityId, String, Option<String>)>,
) {
    for stmt in &block.statements {
        match stmt {
            MacroStatement::Action {
                object, name, args, ..
            } if names.contains(&name.as_str()) => {
                let clip = args.first().and_then(|a| match a {
                    MacroVariant::Str(s) => Some(s.clone()),
                    MacroVariant::Var(v) => {
                        vars.get(v).and_then(|v| v.as_str().map(str::to_string))
                    }
                    _ => None,
                });
                for target in resolve_static_targets(object, this, vars) {
                    out.push((target, name.clone(), clip.clone()));
                }
            }
            MacroStatement::If { clauses, otherwise } => {
                for (_, b) in clauses {
                    walk_uses(b, this, vars, names, out);
                }
                if let Some(b) = otherwise {
                    walk_uses(b, this, vars, names, out);
                }
            }
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                let mut inner = vars.clone();
                let members = vars.get(collection).cloned().unwrap_or_default();
                inner.insert(var.clone(), members);
                walk_uses(body, this, &inner, names, out);
            }
            MacroStatement::For { body, .. } | MacroStatement::Block(body) => {
                walk_uses(body, this, vars, names, out);
            }
            MacroStatement::HandledBlock { body, handlers } => {
                walk_uses(body, this, vars, names, out);
                for h in handlers {
                    walk_uses(&h.body, this, vars, names, out);
                }
            }
            _ => {}
        }
    }
}

/// Test-only entry point into [`WorldHost::call`] (`pub(super)`: `GameplayWorld::
/// call_macro_for_test`, visible to `entities::tests` the same way every other `pub(super)` item
/// of this module already is) — a hand-built case that wants one call's own answer without
/// booting a whole macro program.
#[cfg(test)]
pub(super) fn call_for_test(
    world: &mut GameplayWorld,
    target: MacroValue,
    name: &str,
    args: &[MacroValue],
) -> Option<MacroValue> {
    let mut host = WorldHost { world };
    host.call(&target, name, args)
}

/// Test-only entry point into [`WorldHost::action`] (module docs on [`call_for_test`]): a hand-
/// built script action (T07-012's own door/mover commands among them) without booting a whole
/// macro program.
#[cfg(test)]
pub(super) fn action_for_test(
    world: &mut GameplayWorld,
    target: MacroValue,
    name: &str,
    args: &[MacroValue],
) -> ActionOutcome {
    let mut host = WorldHost { world };
    host.action(&target, name, args)
}
