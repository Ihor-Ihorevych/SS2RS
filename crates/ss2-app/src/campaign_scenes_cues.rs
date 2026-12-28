//! Which scenes a level has and what has to happen for each (roadmap T09-869): read from the level's scripts. A scene is
//! a statement that starts a camera; its cues are the events its thread waits for on the way there, back through
//! whoever runs that function and whoever sends an event that a script sends itself, down to what only the game does.

use crate::level_session::GameData;
use ss2_sim::Record;
use ss2_sim::wld_macro::{
    Binding, BoolExpr, EventKind, MacroBlock, MacroEntityDesc, MacroHandler, MacroProgram,
    MacroStatement, MacroVariant, MacroWorld, ObjExpr, ProgramRef, macro_program_file, macro_world,
};
use std::collections::{BTreeMap, BTreeSet};

/// An event that has to happen, `times` times.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Cue {
    pub(super) event: String,
    pub(super) object: String,
    /// Its number in the level file.
    pub(super) record: u32,
    /// Where the level has it: several may go by one name.
    pub(super) at: Option<[f32; 3]>,
    pub(super) times: usize,
}

/// One start of a camera in a script of `level`.
#[derive(Clone, Debug)]
pub(super) struct Scene {
    pub(super) level: String,
    pub(super) camera: String,
    /// Which of the level's scenes on this camera it is, from 1.
    pub(super) nth: usize,
    /// The chapter whose start is the last one the thread waits for.
    pub(super) chapter: Option<String>,
    /// What has to happen after that, first to last.
    pub(super) cues: Vec<Cue>,
}

impl std::fmt::Display for Scene {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let chapter = self.chapter.as_deref().unwrap_or("its start");
        let (level, camera, nth) = (&self.level, &self.camera, self.nth);
        write!(f, "{level} {camera} {nth} from {chapter}")?;
        for cue in &self.cues {
            write!(f, ", {}@{}#{}", cue.event, cue.object, cue.record)?;
            if cue.times > 1 {
                write!(f, " x{}", cue.times)?;
            }
        }
        Ok(())
    }
}

/// The entity that runs a script, and its program.
struct Script<'a> {
    desc: &'a MacroEntityDesc,
    program: &'a MacroProgram,
}

/// Where a statement stands: its script and function, and what the thread has waited for by then.
#[derive(Clone)]
struct Place {
    script: usize,
    function: String,
    waited: Vec<BoolExpr>,
}

struct Level<'a> {
    scripts: Vec<Script<'a>>,
    statements: Vec<(Place, &'a MacroStatement)>,
    names: BTreeMap<u32, String>,
    places: BTreeMap<u32, [f32; 3]>,
    cameras: BTreeSet<u32>,
    chapters: BTreeSet<String>,
}

/// The scenes of `level`, in the order its scripts have them, and the cameras that no script starts.
pub(super) fn scenes(game: &GameData, level: &str) -> (Vec<Scene>, Vec<String>) {
    let info = game.find(level).expect("the level").clone();
    let bytes = game.vfs().read(&info.wld).expect("its world file");
    let world = macro_world(&bytes).expect("its scripts");
    let records = ss2_sim::wld_records::world_records(&bytes).expect("its entities");
    let mut files = BTreeMap::new();
    for desc in &world.entities {
        if let ProgramRef::File(path) = &desc.program
            && let Ok(at) = ss2_vfs::VfsPath::new(path)
            && let Ok(bytes) = game.vfs().read(&at)
            && let Ok(program) = macro_program_file(&bytes)
        {
            files.insert(path.clone(), program);
        }
    }
    let level_scripts = Level::read(&world, &files, &records);
    let scenes = level_scripts.scenes(level);
    let cameras = level_scripts
        .cameras
        .iter()
        .map(|&id| level_scripts.name(id));
    let unused = cameras
        .filter(|name| !scenes.iter().any(|s| s.camera == *name))
        .collect();
    (scenes, unused)
}

impl<'a> Level<'a> {
    fn read(
        world: &'a MacroWorld,
        files: &'a BTreeMap<String, MacroProgram>,
        records: &[Record],
    ) -> Self {
        let scripts: Vec<Script<'a>> = world
            .entities
            .iter()
            .filter_map(|desc| {
                let program = match &desc.program {
                    ProgramRef::Embedded(id) => world.programs.get(id)?.as_ref().ok()?,
                    ProgramRef::File(path) => files.get(path)?,
                    ProgramRef::Missing => return None,
                };
                Some(Script { desc, program })
            })
            .collect();
        let named = records.iter().filter(|r| !r.name.is_empty());
        let mut names: BTreeMap<u32, String> = named.map(|r| (r.id, r.name.clone())).collect();
        for script in &scripts {
            // What has no name of its own goes by the first variable that stands for it, as in
            // `GameplayWorld::load_macros`.
            let variables: BTreeMap<_, _> = script.desc.variables.iter().cloned().collect();
            for (name, binding) in variables {
                if let Binding::Entity(Some(id)) = binding {
                    names.entry(id).or_insert(name);
                }
            }
        }
        let of_class = |part: &'static str| records.iter().filter(move |r| r.class.contains(part));
        let mut statements = Vec::new();
        for (script, s) in scripts.iter().enumerate() {
            for f in &s.program.functions {
                let at = Place {
                    script,
                    function: f.name.clone(),
                    waited: Vec::new(),
                };
                walk(&at, &f.body, &f.handlers, &mut statements);
            }
        }
        Self {
            cameras: of_class("CameraEntity").map(|r| r.id).collect(),
            chapters: of_class("Chapter")
                .filter_map(|r| names.get(&r.id).cloned())
                .collect(),
            places: records
                .iter()
                .filter(|r| r.parent.is_none())
                .filter_map(|r| Some((r.id, r.placement?.translation)))
                .collect(),
            scripts,
            statements,
            names,
        }
    }

    /// What the game calls entity `id`; `?` when it has no name.
    fn name(&self, id: u32) -> String {
        self.names.get(&id).cloned().unwrap_or_else(|| "?".into())
    }

    /// What `object` is in `script`; nothing for what only a running script knows.
    fn objects(&self, script: usize, object: &ObjExpr) -> Vec<u32> {
        let desc = self.scripts[script].desc;
        match object {
            ObjExpr::This => vec![desc.entity],
            ObjExpr::Var(name) => {
                let mut vars = desc.variables.iter();
                match vars.find(|(n, _)| n.eq_ignore_ascii_case(name)) {
                    Some((_, Binding::Entity(Some(id)))) => vec![*id],
                    Some((_, Binding::Entities(ids))) => ids.clone(),
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    fn scenes(&self, level: &str) -> Vec<Scene> {
        let mut out: Vec<Scene> = Vec::new();
        for (place, statement) in &self.statements {
            let MacroStatement::Action {
                object, name, args, ..
            } = statement
            else {
                continue;
            };
            let cameras = match name.as_str() {
                "PlayAnimWait" => self.objects(place.script, object),
                // A function that is given the camera to play.
                "StartFunction" => match args.get(1) {
                    Some(MacroVariant::Var(v)) => {
                        self.objects(place.script, &ObjExpr::Var(v.clone()))
                    }
                    _ => Vec::new(),
                },
                _ => Vec::new(),
            };
            for id in cameras.iter().filter(|id| self.cameras.contains(id)) {
                let mut cues = Vec::new();
                self.before(place, &mut Vec::new(), &mut cues);
                let started = cues
                    .iter()
                    .rposition(|c: &Cue| c.event == "Started" && self.chapters.contains(&c.object));
                let chapter = started.map(|i| {
                    let after = cues.split_off(i + 1);
                    std::mem::replace(&mut cues, after)
                        .pop()
                        .expect("it")
                        .object
                });
                let camera = self.name(*id);
                out.push(Scene {
                    level: level.to_owned(),
                    nth: out.iter().filter(|s| s.camera == camera).count() + 1,
                    camera,
                    chapter,
                    cues,
                });
            }
        }
        out
    }

    /// What has to happen for the thread to come to `place`. `on` holds the functions already being followed.
    fn before(&self, place: &Place, on: &mut Vec<(usize, String)>, out: &mut Vec<Cue>) {
        let here = (place.script, place.function.clone());
        if !on.contains(&here) {
            on.push(here);
            let me = self.scripts[place.script].desc.entity;
            let runs = self.statements.iter().find(|(at, s)| match s {
                MacroStatement::Run { function, .. } => {
                    at.script == place.script && *function == place.function
                }
                MacroStatement::Action {
                    object, name, args, ..
                } => {
                    name == "StartFunction"
                        && matches!(args.first(), Some(MacroVariant::Str(f)) if *f == place.function)
                        && self.objects(at.script, object).contains(&me)
                }
                _ => false,
            });
            if let Some((at, _)) = runs {
                self.before(at, on, out);
            }
        }
        for condition in &place.waited {
            self.happens(place.script, condition, 1, on, out);
        }
    }

    fn happens(
        &self,
        script: usize,
        condition: &BoolExpr,
        times: usize,
        on: &mut Vec<(usize, String)>,
        out: &mut Vec<Cue>,
    ) {
        match condition {
            BoolExpr::Event { kind, events } => {
                let events: Vec<(u32, &String)> = events
                    .iter()
                    .flat_map(|(o, name)| {
                        let ids = self.objects(script, o);
                        ids.into_iter().map(move |id| (id, name))
                    })
                    .collect();
                let some = if *kind == EventKind::All {
                    events.len()
                } else {
                    1
                };
                for (id, name) in events.into_iter().take(some) {
                    self.event(id, name, times, on, out);
                }
            }
            BoolExpr::Every(c) => self.happens(script, c, times, on, out),
            BoolExpr::Counter { count, inner } => {
                let n = usize::try_from(*count).unwrap_or(1).max(1);
                self.happens(script, inner, times * n, on, out);
            }
            BoolExpr::And(a, b) | BoolExpr::AndThen(a, b) => {
                self.happens(script, a, times, on, out);
                self.happens(script, b, times, on, out);
            }
            BoolExpr::Or(a, b) => {
                let had = out.len();
                self.happens(script, a, times, on, out);
                if out.len() == had {
                    self.happens(script, b, times, on, out);
                }
            }
            _ => {}
        }
    }

    /// `name` on entity `id`: what has to happen for the scripts that send it, or it itself.
    fn event(
        &self,
        id: u32,
        name: &str,
        times: usize,
        on: &mut Vec<(usize, String)>,
        out: &mut Vec<Cue>,
    ) {
        let senders: Vec<&Place> = self
            .statements
            .iter()
            .filter(|(at, s)| {
                matches!(s, MacroStatement::SendEvent { object, event }
                    if event == name && self.objects(at.script, object).contains(&id))
            })
            .map(|(at, _)| at)
            .take(times)
            .collect();
        let had = out.len();
        for (k, at) in senders.iter().enumerate() {
            let sender = (at.script, format!("{name}@{id} {k}"));
            if !on.contains(&sender) {
                on.push(sender);
                self.before(at, on, out);
            }
        }
        // Sent by a script that comes to it by itself, or by none.
        if out.len() > had && !senders.is_empty() {
            return;
        }
        // What a spawner makes: first a script has to tell the spawner to.
        let made = ["Killed", "Picked", "Spawned", "SpawneeAvailable"];
        if senders.is_empty() && made.iter().any(|m| name.ends_with(m)) {
            let told = self.statements.iter().find(|(at, s)| {
                matches!(s, MacroStatement::Action { object, name, .. }
                    if name.starts_with("Spawn") && self.objects(at.script, object).contains(&id))
            });
            if let Some((at, _)) = told
                && !on.contains(&(at.script, format!("spawns {id}")))
            {
                on.push((at.script, format!("spawns {id}")));
                self.before(at, on, out);
            }
        }
        let cue = Cue {
            event: name.to_owned(),
            object: self.name(id),
            record: id,
            at: self.places.get(&id).copied(),
            times,
        };
        if !out.contains(&cue) {
            out.push(cue);
        }
    }
}

/// Every statement of a block and of its handlers, with its place.
fn walk<'a>(
    at: &Place,
    block: &'a MacroBlock,
    handlers: &'a [MacroHandler],
    out: &mut Vec<(Place, &'a MacroStatement)>,
) {
    let mut here = at.clone();
    for s in &block.statements {
        out.push((here.clone(), s));
        match s {
            MacroStatement::Wait(c) => here.waited.push(c.clone()),
            MacroStatement::If { clauses, otherwise } => {
                for b in clauses.iter().map(|(_, b)| b).chain(otherwise) {
                    walk(&here, b, &[], out);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::For { body, .. }
            | MacroStatement::Block(body) => walk(&here, body, &[], out),
            MacroStatement::HandledBlock { body, handlers } => walk(&here, body, handlers, out),
            _ => {}
        }
    }
    for h in handlers {
        let mut there = at.clone();
        there.waited.push(h.condition.clone());
        walk(&there, &h.body, &[], out);
    }
}
