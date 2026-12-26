//! From every chapter to the next, with what a player does on the way (roadmap T07-099): the flood of `campaign_stuck_tests`
//! taken in rounds. A round floods from the chapter's start in the level as it stands; then what the tries touched
//! happens as it would in a game: a door whose detection box a try was in opens (an unlocked one; a locked one is told as
//! waiting for its script), an area a script waits for is entered, an object a script waits to be used, picked up or
//! shot is used, picked up or shot when a cell lies near it, the enemies near the cells are dead. The game then runs a few
//! seconds (doors and lifts move, scripts go on), and the flood goes on from the cells it had, trying again those near what
//! changed. It ends when the next chapter's place is reached, or when a round changes nothing. It judges little: somebody
//! reads it. How to start it: `docs/SCENARIOS.md`. Needs the game data; what it prints is game content and stays out of
//! the repository.

use super::*;
use ss2_game::triggers::{GameEvent, TriggerArea};

/// How near a cell must be to something a player uses, picks up or walks into, metres.
const NEAR: f32 = 3.5;
/// How near a cell must be to something a player shoots (or to an enemy he kills), metres.
const SHOOTS: f32 = 30.0;
/// What is tried again after a change, metres round it.
const AGAIN: f32 = 10.0;

struct WaysAsks {
    cap: usize,
    rounds: usize,
    advance: f32,
    settle: usize,
    /// Seconds after which a pair is given up.
    seconds: f32,
}

fn number(key: &str, or: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(or)
}

/// Which events a player brings about by being near the object.
fn of_him(event: &str) -> bool {
    matches!(
        event,
        "Activated"
            | "CustomDetection"
            | "EnteredArea"
            | "Entered"
            | "Picked"
            | "OnePicked"
            | "GroupPicked"
            | "AllPicked"
            | "Used"
            | "BeenTaken"
            | "BeenThrown"
            | "Destroyed"
            | "Broken"
            | "Damaged"
    )
}

fn shot(event: &str) -> bool {
    matches!(event, "Destroyed" | "Broken" | "Damaged")
}

/// The result of the search for one pair of chapters, as one line.
struct Pair {
    met: bool,
    line: String,
}

/// The first part's collider id: the boxes of a mover's detached placements (`entities_mover_parts`).
const PART_COLLIDERS: u64 = 1 << 62;
/// The boxes a part has at most.
const PART_BOXES: u64 = 256;

/// Which of `positions` stand on a part of a mover, as `(part, the place in the part's own frame)`.
fn riders(session: &PlaySession, positions: &[Vec3]) -> Vec<(usize, Vec3)> {
    let g = session.gameplay();
    let filter = QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    };
    let mut out = Vec::new();
    for &at in positions {
        let Some(ray) = Ray::new(at + Vec3::Y * 0.4, Vec3::NEG_Y) else {
            continue;
        };
        let Some(hit) = session.physics().raycast(&ray, 1.0, &filter) else {
            continue;
        };
        let Some(id) = hit.collider else { continue };
        let Some(offset) = id.0.checked_sub(PART_COLLIDERS) else {
            continue;
        };
        let part = (offset / PART_BOXES) as usize;
        if part < g.mover_part_count() {
            let local = g.mover_part_matrix(part).inverse().transform_point3(at);
            out.push((part, local));
        }
    }
    out
}

fn search(level: &str, current: &str, next_name: &str, place: Vec3, asks: &WaysAsks) -> Pair {
    let mut d = Driver::start_at(level, Some(current)).expect("game data");
    d.solid_doors();
    d.refill_to_the_most();
    for _ in 0..asks.settle {
        d.frame();
    }
    let began = Instant::now();
    let start = d.session().feet();
    let goal = |feet: Vec3| flat(feet, place) < GOAL_ACROSS && (feet.y - place.y).abs() < GOAL_UP;
    let level_filter = QueryFilter {
        mask: Layers::PLATFORM,
        ..QueryFilter::default()
    };
    let hows = [How::Walk, How::Crouch, How::Jump, How::RunJump];
    let mut resume: Option<Flood> = None;
    let mut again_at: Vec<Vec3> = Vec::new();
    // Places the rides of the last round carried him to.
    let mut extra: Vec<Vec3> = Vec::new();
    let mut opened: BTreeSet<EntityId> = BTreeSet::new();
    let mut told: BTreeSet<(EntityId, String)> = BTreeSet::new();
    let mut killed = 0usize;
    let mut notes: Vec<String> = Vec::new();
    let mut waiting: BTreeMap<EntityId, String> = BTreeMap::new();
    let mut idle = 0;
    let mut last: Option<Flood> = None;
    let mut rode = 0usize;
    let mut timed_out = false;
    for round in 0..asks.rounds {
        let (f, touched, awaited, names) = {
            let session = d.session();
            let g = session.gameplay();
            let awaited = g.macros().awaited_events();
            let mut watch: Vec<(EntityId, TriggerArea)> = Vec::new();
            for (id, area) in g.trigger_areas() {
                let door = area.door && !opened.contains(&id) && !waiting.contains_key(&id);
                let event = !area.door
                    && awaited
                        .iter()
                        .any(|(o, e)| *o == id && of_him(e) && !told.contains(&(*o, e.clone())));
                if door || event {
                    watch.push((id, area.clone()));
                }
            }
            let fields = g.barrier_set();
            let world = fields.around(session.physics(), BarrierMover::Player);
            let arena =
                Arena::new(&world, g, session.scene().gravity, level_filter).watching(watch);
            let params = Params {
                cell: 2.0,
                dirs: 16,
                cap: asks.cap * (round + 1),
                hows: &hows,
                region: None,
                goal: Some(&goal),
                goal_in_air: false,
                toward: Some(place),
            };
            let mut seeds = vec![start];
            seeds.append(&mut extra);
            let points = std::mem::take(&mut again_at);
            let again = move |p: Vec3| points.iter().any(|a| p.distance(*a) < AGAIN);
            let f = flood_from(
                &arena,
                &seeds,
                &params,
                resume.take().map(|f| (f, &again as &dyn Fn(Vec3) -> bool)),
            );
            let touched = arena.take_touched();
            let names: BTreeMap<EntityId, String> = touched
                .iter()
                .map(|id| (*id, g.entity_name(*id).unwrap_or("?").to_owned()))
                .collect();
            (f, touched, awaited, names)
        };
        eprintln!(
            "WAYS round {} {level} {current}: {} cells, touched {:?}, halted {}, capped {}, {:.0} s",
            round + 1,
            f.nodes.len(),
            names.values().collect::<Vec<_>>(),
            f.halted,
            f.capped,
            began.elapsed().as_secs_f32()
        );
        if f.met {
            let line = format!(
                "WAYS ok {level} {current} to {next_name}: {} cells, {} rounds, {rode} ride cells{}",
                f.nodes.len(),
                round + 1,
                if notes.is_empty() {
                    String::new()
                } else {
                    format!("; {}", notes.join("; "))
                }
            );
            return Pair { met: true, line };
        }
        let positions: Vec<Vec3> = f.nodes.iter().map(|n| n.at).collect();
        let near = |at: Vec3, r: f32| positions.iter().any(|p| p.distance(at) < r);
        let mut acted = false;
        let barriers_before = d.session().gameplay().barrier_set().outline();
        let doors_before: BTreeMap<EntityId, ss2_game::mechanisms::DoorState> = d
            .session()
            .gameplay()
            .doors()
            .map(|(id, door)| (id, door.state))
            .collect();
        // What the tries touched.
        for id in &touched {
            let g = d.session().gameplay();
            let name = names.get(id).cloned().unwrap_or_default();
            if let Some(door) = g.door(*id) {
                let at = g.door_placement(*id).map(|p| p.position);
                if door.locked {
                    waiting.insert(*id, name);
                } else {
                    d.playing_mut().session.gameplay_mut().door_open(*id);
                    opened.insert(*id);
                    waiting.remove(id);
                    acted = true;
                    again_at.extend(at);
                    notes.push(format!("door {name} opened by touch"));
                }
            } else {
                let at = g
                    .trigger_areas()
                    .find(|(a, _)| a == id)
                    .map(|(_, a)| a.position);
                for (object, event) in &awaited {
                    if object == id && of_him(event) && told.insert((*object, event.clone())) {
                        d.playing_mut().session.gameplay_mut().send_event_after(
                            GameEvent::Named {
                                name: event.clone(),
                                object: Some(*object),
                            },
                            0.0,
                        );
                        acted = true;
                        again_at.extend(at);
                        notes.push(format!("{event}@{name} entered"));
                    }
                }
            }
        }
        // What a script waits for on an object that is no area.
        for (object, event) in &awaited {
            if !of_him(event) || told.contains(&(*object, event.clone())) {
                continue;
            }
            let g = d.session().gameplay();
            if g.trigger_areas().any(|(a, _)| a == *object) || g.puppet(*object).is_some() {
                continue;
            }
            let Some(at) = g.entity_position(*object) else {
                continue;
            };
            let r = if shot(event) { SHOOTS } else { NEAR };
            if near(at, r) {
                let name = g.entity_name(*object).unwrap_or("?").to_owned();
                told.insert((*object, event.clone()));
                d.playing_mut().session.gameplay_mut().send_event_after(
                    GameEvent::Named {
                        name: event.clone(),
                        object: Some(*object),
                    },
                    0.0,
                );
                acted = true;
                again_at.push(at);
                notes.push(format!("{event}@{name} done"));
            }
        }
        // The enemies are dead.
        let enemies: Vec<(EntityId, Vec3)> = d.enemies();
        for (id, at) in enemies {
            // They come to him, and he kills them as they come (the arrivals tool follows them): all of them, wherever they are.
            super::super::arrive::kill(&mut d, id);
            killed += 1;
            acted = true;
            if near(at, SHOOTS) {
                again_at.push(at);
            }
        }
        // Time passes, a second at a time: what stands on a mover goes with it, and tries to step off at every second.
        let on_parts = riders(d.session(), &positions);
        let moved_at_start: Vec<Mat4> = (0..d.session().gameplay().mover_part_count())
            .map(|i| d.session().gameplay().mover_part_matrix(i))
            .collect();
        let mut met_by_ride = false;
        for _second in 0..asks.advance as usize {
            for _ in 0..60 {
                d.frame();
            }
            let carried: Vec<Vec3> = {
                let g = d.session().gameplay();
                let mut v: Vec<Vec3> = on_parts
                    .iter()
                    .filter(|(part, _)| g.mover_part_matrix(*part) != moved_at_start[*part])
                    .map(|(part, local)| g.mover_part_matrix(*part).transform_point3(*local))
                    .collect();
                v.sort_by(|a, b| {
                    (a.x, a.y, a.z)
                        .partial_cmp(&(b.x, b.y, b.z))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                v.dedup_by(|a, b| a.distance(*b) < 1.5);
                v.truncate(40);
                v
            };
            if carried.is_empty() {
                continue;
            }
            let session = d.session();
            let g = session.gameplay();
            let fields = g.barrier_set();
            let world = fields.around(session.physics(), BarrierMover::Player);
            let arena = Arena::new(&world, g, session.scene().gravity, level_filter);
            let params = Params {
                cell: 2.0,
                dirs: 16,
                cap: 80,
                hows: &hows,
                region: None,
                goal: Some(&goal),
                goal_in_air: false,
                toward: Some(place),
            };
            let ride = flood_from(&arena, &carried, &params, None);
            if ride.met {
                met_by_ride = true;
            }
            extra.extend(ride.nodes.iter().map(|n| n.at));
        }
        if met_by_ride {
            notes.push("by a ride".to_owned());
            let line = format!(
                "WAYS ok {level} {current} to {next_name}: {} cells, {} rounds, {rode} ride cells; {}",
                f.nodes.len(),
                round + 1,
                notes.join("; ")
            );
            return Pair { met: true, line };
        }
        // Only what the flood does not know already is news.
        extra.retain(|p| !f.knows(*p, 2.0));
        if extra.len() > 400 {
            extra.truncate(400);
        }
        let g = d.session().gameplay();
        for (id, door) in g.doors() {
            if doors_before.get(&id) != Some(&door.state) {
                let at = g.door_placement(id).map(|p| p.position);
                again_at.extend(at);
                waiting.remove(&id);
                if !opened.contains(&id) {
                    notes.push(format!(
                        "door {} {:?} (a script)",
                        g.entity_name(id).unwrap_or("?"),
                        door.state
                    ));
                }
                acted = true;
            }
        }
        let barriers_after = g.barrier_set().outline();
        if barriers_before != barriers_after {
            for (_, _, lo, hi) in barriers_before.iter().chain(barriers_after.iter()) {
                again_at.push((*lo + *hi) * 0.5);
            }
            notes.push("a barrier field changed (a script)".to_owned());
            acted = true;
        }
        if !extra.is_empty() {
            rode += extra.len();
            acted = true;
        }
        idle = if acted || f.halted || f.capped { 0 } else { idle + 1 };
        if idle >= 2 || began.elapsed().as_secs_f32() > asks.seconds {
            if idle < 2 {
                timed_out = true;
            }
            last = Some(f);
            break;
        }
        resume = Some(f);
        if round + 1 == asks.rounds {
            last = resume.take();
        }
    }
    // Not reached.
    let f = last.expect("a flood");
    let nearest = f
        .nodes
        .iter()
        .map(|n| n.at)
        .min_by(|a, b| a.distance(place).total_cmp(&b.distance(place)));
    let closest = nearest.map_or(f32::NAN, |n| n.distance(place));
    let g = d.session().gameplay();
    let texts = g.macros().program_texts();
    let mut between = String::new();
    if let Some(c) = nearest {
        let mid = (c + place) * 0.5;
        let reach = c.distance(place) * 0.5 + 4.0;
        let mut told_n = 0;
        for (id, name) in g.named_entities() {
            let Some(pos) = g.entity_position(id) else {
                continue;
            };
            let class = g.entity_class_name(id).unwrap_or_default();
            let moves = [
                "Mover", "Door", "Lift", "Elevator", "Teleport", "Ride", "Bridge", "Platform",
                "Barrier", "ForceField", "Bouncer", "Ladder",
            ]
            .iter()
            .any(|k| class.contains(k) || name.contains(k));
            if moves && pos.distance(mid) < reach && told_n < 6 {
                told_n += 1;
                let state = g
                    .door(id)
                    .map(|door| {
                        format!(
                            " {:?}{}",
                            door.state,
                            if door.locked { " locked" } else { "" }
                        )
                    })
                    .unwrap_or_default();
                between += &format!(
                    " {name} ({class}{state}) at {} [script: {}];",
                    at(pos),
                    scripted_with(&texts, name)
                );
            }
        }
        between = format!(
            "; nearest cell {}, between: {}",
            at(c),
            if between.is_empty() {
                " nothing named"
            } else {
                &between
            }
        );
    }
    let waits: Vec<String> = waiting.values().cloned().collect();
    let pending: Vec<String> = g
        .macros()
        .awaited_events()
        .into_iter()
        .filter(|(o, e)| !told.contains(&(*o, e.clone())))
        .map(|(o, e)| format!("{e}@{}", g.entity_name(o).unwrap_or("?")))
        .take(14)
        .collect();
    let line = format!(
        "WAYS {} {level} {current} to {next_name} at {}: {} cells, closest {closest:.0} m, {killed} enemies killed, {} things done, {rode} ride cells; locked doors touched {waits:?}; scripts wait for {pending:?}{between}",
        if f.capped || timed_out { "NOT COVERED" } else { "NOT REACHED" },
        at(place),
        f.nodes.len(),
        notes.len(),
    );
    Pair { met: false, line }
}

/// `SS2_WAYS_LEVEL` names levels (commas) or `all`; `SS2_WAYS_PART=i/n` takes every n-th; `SS2_WAYS_CHAPTER` only the pair
/// that starts at this chapter; `SS2_WAYS_CAP` (cells a round adds), `SS2_WAYS_ROUNDS`, `SS2_WAYS_ADVANCE` (seconds of play
/// after each round), `SS2_WAYS_SETTLE` (frames before the first round).
#[test]
fn every_chapter_goes_on() {
    let (Ok(dir), Ok(levels)) = (
        ss2_testkit::game_data_dir(),
        std::env::var("SS2_WAYS_LEVEL"),
    ) else {
        eprintln!("skipped: no game data, or no level asked for");
        return;
    };
    ss2_core::logging::init_for_tests();
    let asks = WaysAsks {
        cap: number("SS2_WAYS_CAP", 2500),
        rounds: number("SS2_WAYS_ROUNDS", 12),
        advance: number("SS2_WAYS_ADVANCE", 4) as f32,
        settle: number("SS2_WAYS_SETTLE", 300),
        seconds: number("SS2_WAYS_SECONDS", 900) as f32,
    };
    let only = std::env::var("SS2_WAYS_CHAPTER").ok();
    for level in super::super::sweep::asked_levels(&dir, &levels, "SS2_WAYS_PART") {
        let began = Instant::now();
        let chain: Vec<(String, Vec3)> = {
            let d = Driver::start_at(&level, None).expect("game data");
            let g = d.session().gameplay();
            g.chapter_chain()
                .into_iter()
                .filter_map(|id| Some((g.entity_name(id)?.to_owned(), g.chapter_position(id)?)))
                .collect()
        };
        let (mut ok, mut not) = (0, 0);
        for pair in chain.windows(2) {
            let (current, _) = &pair[0];
            let (next_name, place) = &pair[1];
            if only.as_ref().is_some_and(|o| o != current) {
                continue;
            }
            let found = search(&level, current, next_name, *place, &asks);
            if found.met {
                ok += 1;
            } else {
                not += 1;
            }
            eprintln!("{}", found.line);
        }
        eprintln!(
            "WAYS DONE {level}: {} chapters, {ok} reach the next, {not} do not, in {:.0} s",
            chain.len(),
            began.elapsed().as_secs_f32()
        );
    }
}
