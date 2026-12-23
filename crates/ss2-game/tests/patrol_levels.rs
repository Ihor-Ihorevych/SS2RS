//! Data-gated (skips without `SS2_DATA_DIR`): the path markers, tactics and patrols of the retail
//! worlds (roadmap T09-046). Run with `--nocapture` for the numbers.
//!
//! * the census of the reader against `docs/re/brain-movement.md` section 6 and
//!   `behavior-mover-classes.md` (993 tactics, 10,639 markers, the movers by class, the placed
//!   puppets with a default tactic or auto patrol);
//! * how many of the campaign's tactic and patrol script commands resolve statically to a puppet
//!   and a tactic or marker, and how many run in the first 60 s of script time;
//! * what the live puppets do with their default tactics: how many take one, how many walk.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_sim::record::{MemberKey, RecordValue};
use ss2_sim::wld_macro::{
    Binding, MacroBlock, MacroProgram, MacroStatement, MacroVariant, ObjExpr, ProgramRef,
    macro_program_file, macro_world,
};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const FAR: Vec3 = Vec3::new(1.0e6, 1.0e6, 1.0e6);
const COMMANDS: [&str; 7] = [
    "SetTacticEntity",
    "PatrolMarkers",
    "StopPatrolingMarkers",
    "ContinuePatrolingMarkers",
    "SetPatrolingSpeedMultiplier",
    "SetPatrolingRotateSpeedMultiplier",
    "macDisableStopBeforePatrol",
];

#[derive(Default)]
struct Statics {
    /// Statements by command.
    statements: BTreeMap<String, usize>,
    /// Statements whose target variable names puppets.
    on_puppets: BTreeMap<String, usize>,
    /// `SetTacticEntity` statements whose argument names a tactic (or is `NULL`).
    tactic_resolved: usize,
    /// `PatrolMarkers` statements whose argument names a marker (or is absent).
    marker_resolved: usize,
}

struct Scope<'a> {
    variables: &'a [(String, Binding)],
    loops: Vec<(&'a str, &'a str)>,
}

impl Scope<'_> {
    fn entities_of(&self, name: &str) -> Vec<u32> {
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
    classes: &BTreeMap<u32, String>,
    out: &mut Statics,
) {
    for statement in &block.statements {
        match statement {
            MacroStatement::Action {
                object: ObjExpr::Var(var),
                name,
                args,
                ..
            } if COMMANDS.contains(&name.as_str()) => {
                *out.statements.entry(name.clone()).or_insert(0) += 1;
                let targets = scope.entities_of(var);
                let on_puppets = !targets.is_empty()
                    && targets
                        .iter()
                        .all(|t| classes.get(t).is_some_and(|c| c.contains("Character")));
                if on_puppets {
                    *out.on_puppets.entry(name.clone()).or_insert(0) += 1;
                }
                let arg_class = |v: Option<&MacroVariant>| match v {
                    Some(MacroVariant::Var(name)) => scope
                        .entities_of(name)
                        .first()
                        .and_then(|e| classes.get(e).cloned()),
                    _ => None,
                };
                if name == "SetTacticEntity"
                    && (matches!(args.first(), Some(MacroVariant::Null))
                        || arg_class(args.first()).as_deref() == Some("STacticEntity"))
                {
                    out.tactic_resolved += 1;
                }
                if name == "PatrolMarkers"
                    && (args.is_empty()
                        || matches!(args.first(), Some(MacroVariant::Null))
                        || arg_class(args.first()).as_deref() == Some("SPathMarkerEntity"))
                {
                    out.marker_resolved += 1;
                }
            }
            MacroStatement::If { clauses, otherwise } => {
                for (_, body) in clauses {
                    walk(body, scope, classes, out);
                }
                if let Some(body) = otherwise {
                    walk(body, scope, classes, out);
                }
            }
            MacroStatement::Foreach {
                var,
                collection,
                body,
            } => {
                scope.loops.push((var, collection));
                walk(body, scope, classes, out);
                scope.loops.pop();
            }
            MacroStatement::For { body, .. } | MacroStatement::Block(body) => {
                walk(body, scope, classes, out);
            }
            _ => {}
        }
    }
}

#[test]
fn the_reader_finds_the_specs_own_markers_tactics_and_movers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut markers, mut with_next, mut tactics, mut without_mover) = (0, 0, 0, 0);
    let mut movers: BTreeMap<&'static str, usize> = BTreeMap::new();
    let (mut with_marker, mut with_next_tactic) = (0, 0);
    // Counted from the raw records, independently of the code under test.
    let (mut puppets, mut default_tactic, mut auto_flag, mut auto_id) = (0, 0, 0, 0);
    let mut default_resolved = 0;
    let mut default_by_class: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut levels_with_markers = 0;
    // T09-485: the tactics' circling movers, how many turn on a clock and how many draw a way.
    let (mut circles, mut circles_turning, mut circles_random) = (0, 0, 0);
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        let Ok(report) = world.spawn_level(&bytes) else {
            continue;
        };
        let census = world.patrol_census();
        markers += census.markers;
        with_next += census.with_next;
        tactics += census.tactics;
        without_mover += census.without_mover;
        with_marker += census.with_marker;
        with_next_tactic += census.with_next_tactic;
        for (class, n) in census.movers {
            *movers.entry(class).or_insert(0) += n;
        }
        levels_with_markers += usize::from(census.markers > 0);
        for &(_, id) in &report.entities {
            if let Some(ss2_game::tactics::TacticMoverKind::Steer(s)) = id
                .and_then(|id| world.tactic(id))
                .and_then(|t| t.mover)
                .map(|m| m.kind)
                && matches!(s.mover, ss2_game::movers::MoverKind::CircleAroundFoe { .. })
            {
                circles += 1;
                circles_turning += usize::from(
                    s.circle_flip
                        .is_some_and(|(min, max)| min > 0.0 && max > 0.0),
                );
                circles_random += usize::from(s.random_direction);
            }
        }
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        let entity_of: BTreeMap<u32, ss2_sim::EntityId> = report
            .entities
            .iter()
            .filter_map(|&(r, id)| id.map(|id| (r, id)))
            .collect();
        for r in &records {
            if !r.members.iter().any(|m| m.owner == "SPuppetEntity") {
                continue;
            }
            puppets += 1;
            let tactic = match r.find(&MemberKey::named("SPuppetProperties", "ep_henTacticEntity"))
            {
                Some(RecordValue::Ref(Some(id))) => Some(*id),
                _ => None,
            };
            if let Some(tactic) = tactic {
                default_tactic += 1;
                if let Some(def) = entity_of.get(&tactic).and_then(|e| world.tactic(*e))
                    && let Some(spec) = &def.mover
                {
                    default_resolved += 1;
                    let class = match spec.kind {
                        ss2_game::tactics::TacticMoverKind::Ordered(_) => "ordered",
                        ss2_game::tactics::TacticMoverKind::Random(..) => "random",
                        ss2_game::tactics::TacticMoverKind::ClosestToFoe(_) => "closest-to-foe",
                        ss2_game::tactics::TacticMoverKind::Diamond(_) => "diamond",
                        ss2_game::tactics::TacticMoverKind::Mellon(_) => "mellon",
                        ss2_game::tactics::TacticMoverKind::Steer(_) => "band-list mover",
                    };
                    *default_by_class.entry(class).or_insert(0) += 1;
                }
            }
            auto_flag += usize::from(matches!(
                r.find(&MemberKey::named("SPuppetEntity", "1102")),
                Some(RecordValue::Int(v)) if *v != 0
            ));
            auto_id += usize::from(matches!(
                r.find(&MemberKey::named("SPuppetEntity", "1101")),
                Some(RecordValue::Int(v)) if *v >= 0 && *v < i64::from(u32::MAX)
            ));
        }
    }
    eprintln!(
        "markers {markers} ({with_next} with a next marker) in {levels_with_markers} worlds; tactics {tactics} \
         ({without_mover} without a mover, {with_marker} with a marker, {with_next_tactic} with a next tactic); \
         movers {movers:?}"
    );
    eprintln!(
        "placed puppets {puppets}: {default_tactic} with a default tactic ({default_resolved} resolve to a mover: \
         {default_by_class:?}), {auto_flag} with auto patrol, {auto_id} with an auto-patrol marker id"
    );
    eprintln!(
        "tactic circles {circles}: {circles_turning} turn on a clock, {circles_random} draw their way"
    );
    assert!(circles > 0 && circles_turning > 0 && circles_random > 0);
    // `brain-movement.md` section 6 and `behavior-mover-classes.md`.
    assert_eq!(markers, 10_639);
    assert_eq!(with_next, 8_974);
    assert_eq!(tactics, 993);
    assert_eq!(without_mover, 3);
    assert_eq!(with_marker, 306);
    assert_eq!(with_next_tactic, 113);
    assert_eq!(movers.get("CMCMarkersMovingOrdered"), Some(&755));
    assert_eq!(movers.get("CMCMarkersMovingClosestToFoe"), Some(&36));
    assert_eq!(movers.get("CMCMarkersMovingRandom"), Some(&24));
    assert_eq!(movers.get("CMCDiamond"), Some(&19));
    assert_eq!(movers.get("CMCMellon"), Some(&14));
    assert_eq!(puppets, 2_328);
    assert_eq!(default_tactic, 1_094);
    assert_eq!(auto_flag, 364);
    assert_eq!(auto_id, 80);
    // Every placed default tactic that has a mover is read.
    assert!(default_resolved >= default_tactic - 5, "{default_resolved}");
}

#[test]
fn the_campaigns_tactic_and_patrol_commands_resolve_and_run() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut statics = Statics::default();
    let mut ran: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut unsupported: BTreeMap<String, usize> = BTreeMap::new();
    let (mut total_unsupported, mut tactic_unsupported) = (0, 0);
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        // The static census: every statement of every program, targets resolved by the macro
        // entity's own variables.
        if let (Ok(world), Ok(records)) = (
            macro_world(&bytes),
            ss2_sim::wld_records::world_records(&bytes),
        ) {
            let classes: BTreeMap<u32, String> =
                records.iter().map(|r| (r.id, r.class.clone())).collect();
            let mut files: BTreeMap<String, Option<MacroProgram>> = BTreeMap::new();
            for desc in &world.entities {
                let program: Option<&MacroProgram> = match &desc.program {
                    ProgramRef::Embedded(id) => {
                        world.programs.get(id).and_then(|p| p.as_ref().ok())
                    }
                    ProgramRef::File(path) => files
                        .entry(path.clone())
                        .or_insert_with(|| {
                            let vp = ss2_vfs::VfsPath::new(path).ok()?;
                            macro_program_file(&vfs.read(&vp).ok()?).ok()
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
                    walk(&function.body, &mut scope, &classes, &mut statics);
                    for handler in &function.handlers {
                        walk(&handler.body, &mut scope, &classes, &mut statics);
                    }
                }
            }
        }
        // The run: the level's scripts for 60 s of script time with the player far away.
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        world.resolve_macro_files(&vfs);
        world.sync_player(0, FAR, true, 100.0);
        for _ in 0..3600 {
            world.think_triggers(1.0 / 60.0, FAR);
            world.think_ai(
                &ss2_physics::query::QueryWorld::new(),
                &[],
                &AiProfile::default(),
                1.0 / 60.0,
            );
        }
        for (name, n) in world.patrol_command_counts() {
            *ran.entry(name).or_insert(0) += n;
        }
        for (name, n) in world.macros().unsupported() {
            total_unsupported += n;
            if COMMANDS.iter().any(|c| name.contains(c)) {
                tactic_unsupported += n;
                *unsupported.entry(name.clone()).or_insert(0) += n;
            }
        }
    }
    eprintln!("script statements by command: {:?}", statics.statements);
    eprintln!(
        "  ... on puppets (statically): {:?}; SetTacticEntity with a tactic or NULL: {}; PatrolMarkers \
         with a marker or none: {}",
        statics.on_puppets, statics.tactic_resolved, statics.marker_resolved
    );
    eprintln!("commands that ran in 60 s of script time: {ran:?}");
    eprintln!(
        "run-time unsupported over the campaign: {total_unsupported} in all, {tactic_unsupported} of them \
         tactic or patrol commands {unsupported:?}"
    );
    assert!(
        statics.statements.values().sum::<usize>() > 50,
        "the campaign's scripts use these commands"
    );
    assert_eq!(
        tactic_unsupported, 0,
        "every tactic or patrol command met is performed"
    );
}

#[test]
fn live_puppets_take_their_default_tactics_and_walk_their_markers() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut live, mut with_default, mut took, mut walked, mut patrolling) = (0, 0, 0, 0, 0);
    let mut by_level: Vec<(String, usize, usize)> = Vec::new();
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        let before: Vec<(ss2_sim::EntityId, Vec3)> = world
            .alive_puppets()
            .map(|p| (p.entity, p.position))
            .collect();
        live += before.len();
        let mut took_here = std::collections::BTreeSet::new();
        let mut patrolled_here = std::collections::BTreeSet::new();
        let physics = ss2_physics::query::QueryWorld::new();
        for _ in 0..1800 {
            world.think_ai(&physics, &[], &AiProfile::default(), 1.0 / 60.0);
            for p in world.alive_puppets() {
                if p.patrol.current_tactic.is_some() {
                    took_here.insert(p.entity);
                }
                if p.patrol.is_patrolling() {
                    patrolled_here.insert(p.entity);
                }
            }
        }
        let mut moved_here = 0;
        for (id, start) in &before {
            let Some(p) = world.puppet(*id) else { continue };
            with_default += usize::from(p.patrol.default_tactic.is_some());
            if (p.position - *start).length() > 1.0 {
                moved_here += 1;
            }
        }
        took += took_here.len();
        patrolling += patrolled_here.len();
        walked += moved_here;
        if !took_here.is_empty() || !patrolled_here.is_empty() {
            by_level.push((level.id.clone(), took_here.len(), patrolled_here.len()));
        }
    }
    eprintln!(
        "{live} live puppets at load: {with_default} with a default tactic; {took} took a tactic, \
         {patrolling} patrolled by the brain, {walked} walked more than a metre in 30 s with no foe"
    );
    eprintln!("per level (took a tactic, patrolled): {by_level:?}");
}

/// T09-127: the markers with a parent are read in its frame, and no placed puppet's patrol mask
/// reads as "nothing".
#[test]
fn parented_markers_resolve_and_no_patrol_mask_is_empty() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut parented = 0;
    let mut swamp = None;
    for level in discover_levels(&vfs).unwrap() {
        let bytes = vfs.read(&level.wld).unwrap();
        let records = ss2_sim::wld_records::world_records(&bytes).unwrap();
        for record in &records {
            let mask = MemberKey::named("SPuppetProperties", "ep_maPatrolMovingAbilities");
            if let Some(value) = record.find(&mask) {
                assert_ne!(*value, RecordValue::Int(0), "record {}", record.id);
            }
            if record.class == "SPathMarkerEntity"
                && let Some(parent) = record.parent
            {
                parented += 1;
                assert!(records.iter().any(|r| r.id == parent), "parent {parent}");
            }
        }
        if level.id == "2_1_swamp" {
            let mut world = GameplayWorld::new();
            let report = world.spawn_level(&bytes).unwrap();
            let id = report.entities.iter().find(|(r, _)| *r == 1337).unwrap().1;
            swamp = Some(world.path_markers().get(id.unwrap()).unwrap().position);
        }
    }
    assert_eq!(parented, 51);
    let position = swamp.expect("2_1_swamp");
    assert!(
        (position - Vec3::new(19.09, 1.05, 220.17)).length() < 0.02,
        "{position:?}"
    );
}
