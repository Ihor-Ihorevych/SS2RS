//! `Disappear` and `Appear` (roadmap T09-081): a script hides an entity and shows it again.
//!
//! Derived from `Sam2Game.dll`'s `CStaticModelEntity::Disappear`/`Appear` (`DoDisappear`/
//! `DoAppear`) and `CPuppetEntity::Disappear`/`Appear` (`DoDisappear`/`DoAppear`). Neither is
//! latent and neither raises an event.
//!
//! * **Static model.** `Disappear` sets the renderable's hidden flag (unless it is set) and
//!   tears the model's body and hulls down: it is not drawn and nothing collides with it.
//!   `Appear` clears the flag (only when it is set) and builds the model again at its original
//!   placement. Here the entity is in [`GameplayWorld::is_hidden`]; the placements a script
//!   hides are set apart by the app like a mover's children ([`macro_hidden_serials`]), so
//!   [`GameplayWorld::mover_part_matrix`] collapses a hidden one and
//!   [`GameplayWorld::colliders`] leaves its boxes out.
//! * **Puppet.** `Disappear(scheme_animation)`: with the argument **absent or 0** the puppet looks
//!   up its model's disappear animation (a fixed animation-scheme term); when the model has one it
//!   plays it once and vanishes at the animation's own disappear event (state 13), otherwise (and
//!   for any other argument) it runs `DoDisappear` at once: the children are destroyed, the puppet
//!   is set to **not alive** (`en_bAlive` 0), its hidden flag is set, its look target is cleared,
//!   its effects and sounds are stopped, and it leaves the step loop. A puppet that is already
//!   hidden only logs. (T09-093 corrected the earlier reading, which had the argument cases the
//!   other way round.) `Appear` needs the hidden flag, no mechanism and
//!   `en_bAlive` 0; it clears the flag, sets alive, puts the puppet back in the step loop and
//!   spawns its alive effects. **Here** a hidden puppet keeps its own `alive` (`false` means
//!   dead here: corpse, kill credit) and carries [`PuppetRuntime::hidden`] instead: it is not
//!   drawn ([`GameplayWorld::alive_puppets`]), not hit ([`GameplayWorld::damage_targets_mut`]),
//!   not a physics collider, not targeted and does not think. **Stand-ins:** the term of the
//!   disappear animation is assumed to be `Disappear` (the data has one disappear event in all of
//!   it). T09-347: the puppet vanishes at the clip's disappear event
//!   ([`BlastKind::PuppetDisappear`]; the clip's end when it has none, a stand-in) and does not
//!   think meanwhile (the original is in its own "disappearing" state, in which the idle-time
//!   work of `OnStep` is skipped; **stand-in:** here the whole think step is skipped). `Appear`
//!   with the argument absent or 0 shows the puppet at once and plays its appear animation when
//!   the model has one (the term is assumed to be `Appear`).
//! * **Every other class.** Only `CPuppetEntity` and `CStaticModelEntity` define these two
//!   actions; the decompiled tree has no `Disappear`/`Appear` on items, effects, pickups or any
//!   other class (T09-347 checked), so a script that calls them there asks for an action the
//!   class does not have and is counted by `unsupported_actions_by_class`, which is the right
//!   outcome. 1_1_jungle and 1_2_ApproachingVillage call them on puppets (the dropships and the
//!   secret's spawnees) and static models only.

use std::collections::{BTreeMap, BTreeSet};

use ss2_sim::wld_macro::{
    Binding, MacroBlock, MacroProgram, MacroStatement, MacroWorld, ObjExpr, ProgramRef,
    macro_program_file, macro_world,
};
use ss2_sim::{EntityId, Record, World};
use ss2_vfs::Vfs;

use super::GameplayWorld;
use super::mover_parts::serial_of;
use crate::macros::{ActionOutcome, MacroValue};
use crate::model_clips::BlastKind;

const STATIC_MODEL_CLASS: &str = "CStaticModelEntity";
/// The animation-scheme term of a puppet's disappear animation (**assumed**: the original looks it
/// up by a fixed term whose text is not in the decompiled tree; a model without it vanishes at
/// once, which is also what the original does).
const DISAPPEAR_CLIP: &str = "Disappear";
/// The animation-scheme term of a puppet's appear animation (**assumed** like [`DISAPPEAR_CLIP`]).
const APPEAR_CLIP: &str = "Appear";

impl GameplayWorld {
    /// The class name of entity `id`.
    fn class_name_of(&self, id: EntityId) -> Option<&str> {
        let class = self.model.world().class_of(id).ok()?;
        self.model.world().registry().class_name(class)
    }

    /// The class name of entity `id`, for a tool that tells what stands somewhere (T07-098).
    #[must_use]
    pub fn entity_class_name(&self, id: EntityId) -> Option<String> {
        let class = self.class_name_of(id)?;
        if class == ss2_sim::model::PLACEHOLDER_CLASS
            && let Ok(ss2_sim::reflect::PropertyValue::Text(source)) =
                self.model.world().get(id, "source_class")
        {
            // A class the game does not know: the one the level asked for.
            return Some(format!("{source} (not implemented)"));
        }
        Some(class.to_owned())
    }

    /// `Disappear`/`Appear` on `targets` when they are all puppets or all static models (module
    /// docs); `None` for any other class, so the caller counts it as unsupported.
    pub(super) fn appear_action(
        &mut self,
        targets: &[EntityId],
        name: &str,
        args: &[MacroValue],
    ) -> Option<ActionOutcome> {
        let disappear = name == "Disappear";
        if targets.iter().all(|t| self.puppets.contains_key(t)) {
            // `Disappear(scheme_animation)`: with the argument absent or 0 the puppet first plays
            // its disappear animation when its model has one; any other argument vanishes at once.
            let with_animation = args
                .first()
                .is_none_or(|a| a.number().is_some_and(|n| n == 0.0));
            for &t in targets {
                let Some(puppet) = self.puppets.get(&t) else {
                    continue;
                };
                if disappear {
                    // `DoDisappear`: a dead or already hidden puppet is left alone.
                    if !puppet.alive || puppet.hidden || puppet.vanish_at.is_some() {
                        continue;
                    }
                    let seconds = with_animation
                        .then(|| self.puppet_clip_seconds(t, DISAPPEAR_CLIP))
                        .flatten()
                        .filter(|s| *s > 0.0);
                    if let Some(seconds) = seconds {
                        // The puppet vanishes at the clip's disappear event; a clip without one
                        // (stand-in) vanishes it when the clip is over.
                        let moment = self
                            .puppet_clip_event_seconds(
                                t,
                                DISAPPEAR_CLIP,
                                BlastKind::PuppetDisappear,
                            )
                            .map_or(seconds, |m| m.min(seconds));
                        self.start_script_clip(t, DISAPPEAR_CLIP);
                        let at = self.ai_time + moment;
                        if let Some(puppet) = self.puppets.get_mut(&t) {
                            puppet.vanish_at = Some(at);
                        }
                    } else {
                        self.hide_puppet(t);
                    }
                } else {
                    // `Appear(scheme_animation)`: with the argument absent or 0 and a model that
                    // has an appear animation, the puppet is there at once and plays it.
                    let shows = self.puppets.get_mut(&t).is_some_and(|puppet| {
                        puppet.vanish_at = None;
                        std::mem::take(&mut puppet.hidden)
                    });
                    // T08-152: the draws of the puppets are made again when the roster changes; one that appears
                    // belongs to it, or it stays without a draw until something else changes.
                    if shows {
                        self.roster_serial += 1;
                    }
                    if shows
                        && with_animation
                        && self
                            .puppet_clip_seconds(t, APPEAR_CLIP)
                            .is_some_and(|s| s > 0.0)
                    {
                        self.start_script_clip(t, APPEAR_CLIP);
                    }
                }
            }
            return Some(ActionOutcome::Done);
        }
        if targets
            .iter()
            .all(|t| self.class_name_of(*t) == Some(STATIC_MODEL_CLASS))
        {
            for &t in targets {
                if disappear {
                    self.flow.hidden.insert(t);
                } else {
                    self.flow.hidden.remove(&t);
                }
            }
            return Some(ActionOutcome::Done);
        }
        None
    }

    /// `DoDisappear` of puppet `id`: hidden, with nothing to look at.
    fn hide_puppet(&mut self, id: EntityId) {
        if let Some(puppet) = self.puppets.get_mut(&id) {
            puppet.vanish_at = None;
            let was_shown = !puppet.hidden;
            puppet.hidden = true;
            puppet.blackboard.forget();
            // T08-152: it leaves the roster of the draws.
            if was_shown {
                self.roster_serial += 1;
            }
        }
    }

    /// The puppets whose disappear animation has ended by AI time `now` vanish (`think_ai`).
    pub(super) fn vanish_due(&mut self, now: f32) {
        let due: Vec<EntityId> = self
            .puppets
            .iter()
            .filter(|(_, p)| p.vanish_at.is_some_and(|at| at <= now))
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.hide_puppet(id);
        }
    }

    /// Whether static model or puppet `id` is not there: a script has made it disappear (and not
    /// appear again), or nothing is left of the broken model.
    #[must_use]
    pub fn is_hidden(&self, id: EntityId) -> bool {
        self.flow.hidden.contains(&id)
            || self.puppets.get(&id).is_some_and(|p| p.hidden)
            || self.static_breakable(id).is_some_and(|s| s.gone())
    }
}

/// Which names a statement walk resolves to entities: the macro entity's variables and the
/// `foreach` loop variables of the blocks it is inside.
struct Scope<'a> {
    variables: &'a [(String, Binding)],
    loops: Vec<(&'a str, &'a str)>,
}

impl Scope<'_> {
    fn entities_of(&self, name: &str) -> Vec<u32> {
        // A loop variable stands for the members of its collection.
        let name = self
            .loops
            .iter()
            .rev()
            .find(|(var, _)| *var == name)
            .map_or(name, |(_, collection)| *collection);
        match self.variables.iter().find(|(n, _)| n == name) {
            Some((_, Binding::Entity(Some(id)))) => vec![*id],
            Some((_, Binding::Entities(ids))) => ids.clone(),
            _ => Vec::new(),
        }
    }
}

fn walk<'a>(
    block: &'a MacroBlock,
    scope: &mut Scope<'a>,
    hidden: &mut BTreeSet<u32>,
    serials: &BTreeMap<u32, u32>,
    actions: &[&str],
) {
    for statement in &block.statements {
        match statement {
            MacroStatement::Action {
                object: ObjExpr::Var(name),
                name: action,
                ..
            } if actions.contains(&action.as_str()) => {
                for id in scope.entities_of(name) {
                    if let Some(&serial) = serials.get(&id) {
                        hidden.insert(serial);
                    }
                }
            }
            MacroStatement::If { clauses, otherwise } => {
                for (_, body) in clauses {
                    walk(body, scope, hidden, serials, actions);
                }
                if let Some(body) = otherwise {
                    walk(body, scope, hidden, serials, actions);
                }
            }
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                scope.loops.push((var, collection));
                walk(body, scope, hidden, serials, actions);
                scope.loops.pop();
            }
            MacroStatement::For { body, .. } | MacroStatement::Block(body) => {
                walk(body, scope, hidden, serials, actions);
            }
            MacroStatement::HandledBlock { body, handlers } => {
                walk(body, scope, hidden, serials, actions);
                for handler in handlers {
                    walk(&handler.body, scope, hidden, serials, actions);
                }
            }
            _ => {}
        }
    }
}

/// The serials (`CEntity.1`) of the static model entities that the level's macro scripts name as
/// the target of `Disappear`, `Appear` or `macDestroyOnePhase`: the placements the app sets apart from the baked
/// batches and the static collision (like [`crate::entities::mover_child_serials`]) so that a
/// script can hide them. Read straight from the programs (the world's embedded ones and the
/// `.mac` files through `vfs`), resolving the target through the macro entity's own variables
/// and `foreach` loops; a target a script assigns at run time is not found (the placement then
/// stays baked and only the state changes). `records` are the world's records.
#[must_use]
pub fn macro_hidden_serials(
    wld_bytes: &[u8],
    records: &[Record],
    vfs: Option<&dyn Vfs>,
) -> BTreeSet<u32> {
    macro_world(wld_bytes)
        .map(|world| macro_hidden_serials_in(&world, records, vfs))
        .unwrap_or_default()
}

/// [`macro_hidden_serials`] of the world's macro graph already read
/// ([`ss2_sim::wld_macro::macro_world_in`]).
#[must_use]
pub fn macro_hidden_serials_in(
    world: &MacroWorld,
    records: &[Record],
    vfs: Option<&dyn Vfs>,
) -> BTreeSet<u32> {
    let actions = [
        "Disappear",
        "Appear",
        "macDestroyOnePhase",
        "DestroyOnePhase",
    ];
    macro_target_serials(world, records, vfs, &actions)
}

/// The serials of the static model entities the level's scripts play clips on (`PlayAnim` and its
/// variants): the candidates for [`crate::entities::animated_hull_serials`] (T09-277), found as
/// [`macro_hidden_serials`] finds its targets.
#[must_use]
pub fn macro_animated_serials(
    wld_bytes: &[u8],
    records: &[Record],
    vfs: Option<&dyn Vfs>,
) -> BTreeSet<u32> {
    macro_world(wld_bytes)
        .map(|world| macro_animated_serials_in(&world, records, vfs))
        .unwrap_or_default()
}

/// [`macro_animated_serials`] of the world's macro graph already read.
#[must_use]
pub fn macro_animated_serials_in(
    world: &MacroWorld,
    records: &[Record],
    vfs: Option<&dyn Vfs>,
) -> BTreeSet<u32> {
    let actions = [
        "PlayAnim",
        "PlayAnimStay",
        "PlayAnimLoop",
        "PlayAnimNLoops",
        "PlayAnimWait",
    ];
    macro_target_serials(world, records, vfs, &actions)
}

fn macro_target_serials(
    world: &MacroWorld,
    records: &[Record],
    vfs: Option<&dyn Vfs>,
    actions: &[&str],
) -> BTreeSet<u32> {
    let mut hidden = BTreeSet::new();
    // Object id of a static model record -> its serial.
    let serials: BTreeMap<u32, u32> = records
        .iter()
        .filter(|r| r.class == STATIC_MODEL_CLASS)
        .filter_map(|r| Some((r.id, serial_of(r)?)))
        .collect();
    if serials.is_empty() {
        return hidden;
    }
    let mut files: BTreeMap<String, Option<MacroProgram>> = BTreeMap::new();
    for desc in &world.entities {
        let program: Option<&MacroProgram> = match &desc.program {
            ProgramRef::Embedded(id) => world.programs.get(id).and_then(|p| p.as_ref().ok()),
            ProgramRef::File(path) => files
                .entry(path.clone())
                .or_insert_with(|| {
                    let vp = ss2_vfs::VfsPath::new(path).ok()?;
                    let bytes = vfs?.read(&vp).ok()?;
                    macro_program_file(&bytes).ok()
                })
                .as_ref(),
            ProgramRef::Missing => None,
        };
        let Some(program) = program else { continue };
        let mut scope = Scope {
            variables: &desc.variables,
            loops: Vec::new(),
        };
        for function in &program.functions {
            walk(&function.body, &mut scope, &mut hidden, &serials, actions);
            for handler in &function.handlers {
                walk(&handler.body, &mut scope, &mut hidden, &serials, actions);
            }
        }
    }
    hidden
}

#[cfg(test)]
#[path = "entities_appear_tests.rs"]
mod tests;
