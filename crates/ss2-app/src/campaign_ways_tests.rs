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

/// An event name that sets a lift, a bridge or another mover going.
fn drives_a_mover(event: &str) -> bool {
    let e = event.to_lowercase();
    [
        "lift", "elevator", "move", "bridge", "platform", "rise", "spikes",
    ]
    .iter()
    .any(|k| e.contains(k))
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

/// What the scripts that unlock (or open) a door wait for first, as `object.event` or `after N s`: the nearest wait or handler
/// above each `Unlock`/`Open` on a variable bound to the door.
fn unlock_gates(texts: &[ss2_game::macros::ProgramText], door: EntityId) -> String {
    let mut out: BTreeSet<String> = BTreeSet::new();
    for (_, vars, text) in texts {
        let names: Vec<String> = vars
            .iter()
            .filter(|(_, id)| *id == door)
            .map(|(n, _)| format!("\"{n}\","))
            .collect();
        if names.is_empty() {
            continue;
        }
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for (i, line) in lines.iter().enumerate() {
            if !names.iter().any(|n| n == line) {
                continue;
            }
            let acts = lines.iter().skip(i + 1).take(3).any(|l| {
                matches!(
                    *l,
                    "name: \"Unlock\"," | "name: \"Open\"," | "name: \"AssureOpened\","
                )
            });
            if !acts {
                continue;
            }
            // The nearest condition above.
            let mut found = String::from("nothing (it runs when the script starts)");
            for j in (0..i).rev() {
                if lines[j] == "events: [" {
                    let mut quoted: Vec<String> = Vec::new();
                    for l in lines.iter().skip(j + 1) {
                        if *l == "]," {
                            break;
                        }
                        if let Some(q) = l.strip_prefix('"').and_then(|l| l.strip_suffix("\",")) {
                            quoted.push(q.to_owned());
                        }
                    }
                    found = quoted
                        .chunks(2)
                        .map(|c| c.join("."))
                        .collect::<Vec<_>>()
                        .join(" or ");
                    break;
                }
                if lines[j].starts_with("Time(") {
                    found = format!(
                        "a time ({})",
                        lines
                            .get(j + 2)
                            .copied()
                            .unwrap_or("?")
                            .trim_end_matches(',')
                    );
                    break;
                }
            }
            out.insert(found);
        }
    }
    if out.is_empty() {
        "no script".to_owned()
    } else {
        out.into_iter().collect::<Vec<_>>().join(" | ")
    }
}

/// The line for a pair whose level ended while it was searched: reached when the last thing he did on foot was the level's end.
fn ended(level: &str, current: &str, next_name: &str, notes: &[String]) -> Pair {
    let last: Vec<&String> = notes.iter().rev().take(3).collect();
    let walked = last.iter().any(|n| {
        let n = n.to_lowercase();
        (n.ends_with(" done") || n.ends_with(" entered"))
            && (n.contains("end level") || n.contains("endlevel") || n.contains("end_level"))
    });
    let tail = notes
        .iter()
        .rev()
        .take(6)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if walked {
        Pair {
            met: true,
            line: format!(
                "WAYS ok {level} {current} to {next_name}: the level's end was reached on foot ({tail})"
            ),
        }
    } else {
        Pair {
            met: false,
            line: format!(
                "WAYS LEVEL ENDED {level} {current} to {next_name}: the level ended after {} things taken as done ({tail})",
                notes.len()
            ),
        }
    }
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
    let mut assume = false;
    let mut forced = false;
    let mut last: Option<Flood> = None;
    let mut rode = 0usize;
    let mut timed_out = false;
    for round in 0..asks.rounds {
        if !d.on_level() {
            return ended(level, current, next_name, &notes);
        }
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
                "WAYS {} {level} {current} to {next_name}: {} cells, {} rounds, {rode} ride cells{}",
                if forced { "ok-IF-DOOR-OPENS" } else { "ok" },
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
        // What a script waits for on an object that is no area. When nothing else is left to try, he is taken to have
        // done what the scripts wait for wherever it is (the arrivals tool is the one that walks there): a few at a
        // time, the ones nearest the place first, so that what ends the level is left to last.
        let mut candidates: Vec<(f32, EntityId, String, Option<Vec3>, bool)> = Vec::new();
        for (object, event) in &awaited {
            let wanted =
                of_him(event) || (assume && (event.ends_with("Picked") || drives_a_mover(event)));
            if !wanted || told.contains(&(*object, event.clone())) {
                continue;
            }
            let g = d.session().gameplay();
            if g.puppet(*object).is_some()
                || (!assume && g.trigger_areas().any(|(a, _)| a == *object))
            {
                continue;
            }
            let at = g.entity_position(*object);
            let r = if shot(event) { SHOOTS } else { NEAR };
            let close = at.is_some_and(|at| near(at, r));
            if close {
                candidates.push((0.0, *object, event.clone(), at, true));
            } else if assume {
                let name = g.entity_name(*object).unwrap_or("").to_lowercase();
                let ends = name.contains("end level")
                    || name.contains("endlevel")
                    || name.contains("next level")
                    || name.contains("nextlevel")
                    || name.contains("end_level");
                let far = if ends {
                    1.0e9
                } else {
                    at.map_or(1.0e8, |at| at.distance(place))
                };
                candidates.push((far, *object, event.clone(), at, false));
            }
        }
        candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut taken_far = 0;
        for (_, object, event, at, close) in candidates {
            if !close {
                if taken_far >= 6 {
                    continue;
                }
                taken_far += 1;
            }
            let name = d
                .session()
                .gameplay()
                .entity_name(object)
                .unwrap_or("?")
                .to_owned();
            told.insert((object, event.clone()));
            d.playing_mut().session.gameplay_mut().send_event_after(
                GameEvent::Named {
                    name: event.clone(),
                    object: Some(object),
                },
                0.0,
            );
            acted = true;
            again_at.extend(at);
            notes.push(format!(
                "{event}@{name} {}",
                if close {
                    "done"
                } else {
                    "taken as done (not walked to)"
                }
            ));
        }
        // The enemies are dead.
        let enemies: Vec<(EntityId, Vec3)> = d.enemies();
        for (id, at) in enemies {
            // They come to him, and he kills them as they come (the arrivals tool follows them): all of them, wherever they are.
            super::super::arrive::kill(&mut d, id);
            killed += 1;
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
            if !d.on_level() {
                break;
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
        if !d.on_level() {
            continue;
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
        idle = if acted || f.halted || f.capped {
            0
        } else {
            idle + 1
        };
        let quiet = idle >= 1;
        if idle >= 1 && !assume {
            assume = true;
            idle = 0;
        } else if idle >= 1 && assume {
            idle = 2;
        }
        if quiet && !forced && !waiting.is_empty() {
            // The doors that wait for a script that this search cannot bring about (a fight, a switch): they are opened by
            // hand and the search goes on through them, so that what lies beyond is looked at; the answer then says "if".
            forced = true;
            idle = 0;
            let texts = d.session().gameplay().macros().program_texts();
            for (id, name) in waiting.clone() {
                let gate = unlock_gates(&texts, id);
                let at = d
                    .session()
                    .gameplay()
                    .door_placement(id)
                    .map(|p| p.position);
                let g = d.playing_mut().session.gameplay_mut();
                g.door_unlock(id);
                g.door_open(id);
                again_at.extend(at);
                notes.push(format!(
                    "door {name} #{} opened by hand (its script waits for {gate})",
                    id.index()
                ));
                opened.insert(id);
            }
            waiting.clear();
        }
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
    if !d.on_level() {
        return ended(level, current, next_name, &notes);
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
                "Mover",
                "Door",
                "Lift",
                "Elevator",
                "Teleport",
                "Ride",
                "Bridge",
                "Platform",
                "Barrier",
                "ForceField",
                "Bouncer",
                "Ladder",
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
    let waits: Vec<String> = waiting
        .iter()
        .map(|(id, name)| {
            format!(
                "{name} #{} unlocks after [{}]",
                id.index(),
                unlock_gates(&texts, *id)
            )
        })
        .collect();
    let pending: Vec<String> = g
        .macros()
        .awaited_events()
        .into_iter()
        .filter(|(o, e)| {
            !told.contains(&(*o, e.clone()))
                && !e.contains("Killed")
                && !e.contains("Spawn")
                && !e.starts_with("Start")
        })
        .map(|(o, e)| format!("{e}@{}", g.entity_name(o).unwrap_or("?")))
        .take(24)
        .collect();
    let line = format!(
        "WAYS {} {level} {current} to {next_name} at {}: {} cells, closest {closest:.0} m, {killed} enemies killed, {} things done, {rode} ride cells; locked doors touched {waits:?}; scripts wait for {pending:?}; last done {:?}{between}",
        if f.capped || timed_out {
            "NOT COVERED"
        } else {
            "NOT REACHED"
        },
        at(place),
        f.nodes.len(),
        notes.len(),
        notes.iter().rev().take(10).collect::<Vec<_>>(),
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

/// What a script waits for before it unlocks a door is read off its text: the event above the `Unlock`, or a time.
#[test]
fn the_gate_of_an_unlock_is_read_from_the_script() {
    let door = EntityId::new(7, 0);
    let other = EntityId::new(8, 0);
    let text = "MacroProgram {
        handlers: [
            MacroHandler {
                condition: Event {
                    kind: Single,
                    events: [
                        (
                            Var(
                                \"Chapter001\",
                            ),
                            \"FightEnded\",
                        ),
                    ],
                },
                body: MacroBlock {
                    statements: [
                        Action {
                            object: Var(
                                \"Door001\",
                            ),
                            name: \"Unlock\",
                        },
                        Action {
                            object: Var(
                                \"Other\",
                            ),
                            name: \"Unlock\",
                        },
                    ],
                },
            },
        ],
    }"
    .to_owned();
    let texts = vec![(
        "Main".to_owned(),
        vec![("Door001".to_owned(), door), ("Other".to_owned(), other)],
        text,
    )];
    assert_eq!(unlock_gates(&texts, door), "Chapter001.FightEnded");
    assert_eq!(unlock_gates(&texts, EntityId::new(9, 0)), "no script");
}

/// A level that ends while the way is searched is a way found only when the last thing done on foot was its end.
#[test]
fn a_level_end_is_reached_only_on_foot() {
    let walked = vec!["Activated@End Level_TF done".to_owned()];
    assert!(ended("l", "a", "b", &walked).met);
    let assumed = vec!["Activated@End Level_TF taken as done (not walked to)".to_owned()];
    assert!(!ended("l", "a", "b", &assumed).met);
    assert!(!ended("l", "a", "b", &[]).met);
}

/// The names of the events that send a lift on its way are told when the search has nothing else; others are not.
#[test]
fn events_that_drive_a_mover_are_known_by_name() {
    assert!(drives_a_mover("liftDown"));
    assert!(drives_a_mover("StartMove02"));
    assert!(drives_a_mover("ElevatorStop"));
    assert!(!drives_a_mover("FightEnded"));
    assert!(!drives_a_mover("Finished"));
}
