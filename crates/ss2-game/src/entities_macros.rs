//! `GameplayWorld`'s macro glue (roadmap T09-070, `crate::macros` module docs): load a level's
//! `CMacroEntity` placements and programs (`ss2_sim::wld_macro`), boot them once, tick them with
//! the trigger router, and route named events both ways.
//!
//! The host side of the interpreter is deliberately small: the detector commands
//! `trigger-area-rules.md` specifies (`Recharge`, `Deactivate`, `RegisterCustomDetection`,
//! `UnregisterCustomDetection`, the `GetLastActivator` query) act on this world's
//! [`TriggerRouter`]; `Send event` goes out through the same router as a delayed-by-zero
//! [`GameEvent::Named`], so a script's event reaches other scripts' handlers through exactly the
//! path a detector's own `Activated` does. Everything else is counted as unsupported by the
//! runtime ([`crate::macros::MacroRuntime::unsupported`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use ss2_sim::wld_macro::{Binding, MacroProgram, ProgramRef, macro_program_file, macro_world};
use ss2_sim::{EntityId, SpawnReport};
use ss2_vfs::{Vfs, VfsPath};

use super::{GameplayWorld, TRIGGER_TICK_HZ};
use crate::macros::{ActionOutcome, MacroHost, MacroLoadReport, MacroRuntime, MacroValue};
use crate::triggers::{GameEvent, TriggerRouter};

/// Most rounds of "deliver the router's events to the scripts, run what they woke, deliver the
/// events those sent" in one tick, so a chain of `Send event`s settles within the frame without
/// an endless ping-pong between two scripts hanging it.
pub const MAX_EVENT_ROUNDS: usize = 16;

/// Where a pending macro entity's program is.
#[derive(Clone, Debug)]
pub(super) enum PendingProgram {
    Ready(Arc<MacroProgram>),
    File(String),
    Broken,
}

/// A macro entity read at spawn, added to the runtime at boot.
#[derive(Clone, Debug)]
pub(super) struct PendingMacro {
    entity: EntityId,
    program: PendingProgram,
    function: String,
    vars: BTreeMap<String, MacroValue>,
}

/// The interpreter's view of this world (module docs).
struct WorldHost<'a> {
    triggers: &'a mut TriggerRouter,
}

impl MacroHost for WorldHost<'_> {
    fn action(&mut self, target: &MacroValue, name: &str, args: &[MacroValue]) -> ActionOutcome {
        let targets = target.entities();
        let detectors =
            !targets.is_empty() && targets.iter().all(|&t| self.triggers.area(t).is_some());
        if !detectors {
            return ActionOutcome::Unsupported;
        }
        let arg_entities: Vec<EntityId> = args.iter().flat_map(MacroValue::entities).collect();
        for t in targets {
            match name {
                "Recharge" => {
                    self.triggers.recharge(t);
                }
                "Deactivate" => {
                    self.triggers.deactivate(t);
                }
                "RegisterCustomDetection" => {
                    for &e in &arg_entities {
                        self.triggers.register_custom(t, e);
                    }
                }
                "UnregisterCustomDetection" => {
                    for &e in &arg_entities {
                        self.triggers.unregister_custom(t, e);
                    }
                }
                _ => return ActionOutcome::Unsupported,
            }
        }
        ActionOutcome::Done
    }

    fn send_event(&mut self, object: Option<EntityId>, name: &str) {
        self.triggers.send_after(
            GameEvent::Named {
                name: name.to_string(),
                object,
            },
            0.0,
            TRIGGER_TICK_HZ,
        );
    }

    fn call(
        &mut self,
        target: &MacroValue,
        name: &str,
        _args: &[MacroValue],
    ) -> Option<MacroValue> {
        match name {
            "GetLastActivator" => {
                let area = self.triggers.area(target.entity()?)?;
                Some(
                    area.last_activator
                        .map_or(MacroValue::Null, MacroValue::Entity),
                )
            }
            _ => None,
        }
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
    /// [`Self::spawn_level`]; a world whose macro graph cannot be read only loses its scripts.
    pub fn load_macros(&mut self, wld_bytes: &[u8], report: &SpawnReport) {
        let entity_of: BTreeMap<u32, EntityId> = report
            .entities
            .iter()
            .filter_map(|&(oid, e)| Some((oid, e?)))
            .collect();
        let world = match macro_world(wld_bytes) {
            Ok(w) => w,
            Err(e) => {
                tracing::warn!(error = %e, "T09-070: the level's macro scripts could not be read");
                self.macro_load.error = Some(e.to_string());
                return;
            }
        };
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
            let vars = desc
                .variables
                .iter()
                .filter(|(name, _)| !name.is_empty())
                .filter_map(|(name, b)| Some((name.clone(), value(b, &entity_of)?)))
                .collect();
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
    /// in entity order, and run each once. Later calls do nothing.
    pub fn boot_macros(&mut self) {
        if self.macros.booted() {
            return;
        }
        for p in std::mem::take(&mut self.macro_pending) {
            if let PendingProgram::Ready(program) = p.program {
                self.macros
                    .add_instance(p.entity, program, &p.function, p.vars);
            }
        }
        let mut host = WorldHost {
            triggers: &mut self.triggers,
        };
        self.macros.boot(&mut host);
        self.pump_macro_events();
    }

    /// Advance the scripts by `dt` (their think queue and condition polls), then settle the events
    /// they sent ([`MAX_EVENT_ROUNDS`]).
    pub(super) fn think_macros(&mut self, dt: f32) {
        let mut host = WorldHost {
            triggers: &mut self.triggers,
        };
        self.macros.think(dt, &mut host);
        self.pump_macro_events();
    }

    /// One named event to the scripts (from `classify_delivered`).
    pub(super) fn deliver_macro_event(&mut self, name: &str, object: Option<EntityId>) {
        if !self.macros.booted() {
            return;
        }
        let mut host = WorldHost {
            triggers: &mut self.triggers,
        };
        self.macros.deliver_event(name, object, &mut host);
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
}
