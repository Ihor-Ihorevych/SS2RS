//! T09-600, data-gated: a level played from its start to its exit by a bot that needs no
//! hand-written route. The scripts say what they wait for (`awaited_events`): the bot walks
//! (navigation mesh, real collision) to the detector areas to be entered, the items to be picked
//! up and the switches to be used, shooting what it meets, and takes the exit when the scripts
//! give it. The player cannot die and carries the minigun, as in the other drives.
//!
//! **Runner limits** (reported, not engine bugs): a goal the walker cannot reach in
//! [`GOAL_SECONDS`] is reached by a teleport, counted and printed; rides and puzzles are not
//! understood, only what the scripts wait for is visited.

use super::city::{City, navigation};
use super::*;
use std::collections::BTreeMap;

/// Game seconds a single goal is walked to before the bot teleports.
const GOAL_SECONDS: f32 = 40.0;
/// Game seconds nothing at all happens (no new event, no kill) before a stall is reported.
const QUIET_SECONDS: f32 = 90.0;

/// What the bot goes to for an awaited event, if anything.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Goal {
    /// Walk into the area.
    Enter,
    /// Walk to the item.
    Pick,
    /// Face it and press the use key.
    Use,
}

fn goal_of(event: &str) -> Option<Goal> {
    match event {
        "Activated" | "CustomDetection" | "EnteredArea" | "Entered" => Some(Goal::Enter),
        "Picked" | "OnePicked" | "AllPicked" | "ItemPicked" => Some(Goal::Pick),
        "Used" => Some(Goal::Use),
        _ => None,
    }
}

#[derive(Default)]
struct Report {
    teleports: Vec<(f32, String)>,
    stalls: Vec<(f32, String)>,
    unkillable: BTreeMap<String, usize>,
    nan: Vec<(f32, String)>,
    visits: usize,
}

fn drive(level: &str, seconds: f32) -> (City, Report) {
    let chapter = std::env::var("SS2_AUTO_CHAPTER").ok();
    let d = Driver::start_at(level, chapter.as_deref()).expect("game data");
    let mut c = City {
        d,
        nav: navigation(level),
        side: false,
    };
    let mut report = Report::default();
    c.d.wait(3.0);
    // (entity, event) -> when it was last visited.
    let mut visited: BTreeMap<(EntityId, String), f32> = BTreeMap::new();
    let mut last_progress = (c.d.time(), c.d.events.len(), 0usize);
    let mut last_stall = 0.0f32;
    let mut ignore: BTreeMap<EntityId, f32> = BTreeMap::new();
    let mut shown = 0;
    let exit_after: f32 = std::env::var("SS2_AUTO_EXIT_AFTER")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(450.0);
    let mut last_exit_try = 0.0f32;
    let started = std::time::Instant::now();
    while c.d.on_level() && c.d.time() < seconds {
        let now = c.d.time();
        let feet = c.d.session().feet();
        if !(feet.x.is_finite() && feet.y.is_finite() && feet.z.is_finite()) {
            report.nan.push((now, format!("player {feet:?}")));
            break;
        }
        for p in c.d.session().gameplay().alive_puppets() {
            if !(p.position.x.is_finite() && p.position.y.is_finite() && p.position.z.is_finite())
                && report.nan.len() < 20
            {
                report
                    .nan
                    .push((now, format!("{:?} {:?}", p.entity, p.position)));
            }
        }
        for (t, e) in c.d.events.iter().skip(shown) {
            if e.contains("Chapter") || e.contains("Next") {
                eprintln!("[{level}] EVENT t={t:.0} {e}");
            }
        }
        shown = c.d.events.len();
        // Progress: any new script event.
        let events =
            c.d.events
                .iter()
                .filter(|(_, e)| e.contains("Chapter"))
                .count();
        if events != last_progress.1 {
            last_progress = (now, events, 0);
        }
        if now - last_progress.0 > QUIET_SECONDS && now - last_stall > QUIET_SECONDS {
            last_stall = now;
            stall(&c, &mut report, now);
        }
        if c.d.session().riding().is_none() {
            c.d.arm();
        }
        // Fight what is near (not what shots did not hurt a short while ago).
        let mut enemies = c.near_enemies(70.0);
        enemies.retain(|(id, _)| ignore.get(id).is_none_or(|until| now > *until));
        if let Some(&(id, at)) = enemies.first() {
            eprintln!(
                "[{level}] t={:.0} wall={:.0} fight {} enemies, nearest {} {at} from {feet}",
                c.d.time(),
                started.elapsed().as_secs_f32(),
                enemies.len(),
                c.d.session().gameplay().entity_name(id).unwrap_or("?")
            );
            if !c.shoot(id) {
                // Not hit from here: walk up to it.
                if c.travel(at, 4.0, 20.0) && c.shoot(id) {
                    continue;
                }
                if c.d.playing().is_none() {
                    break;
                }
                let name = format!(
                    "{} at {at}",
                    c.d.session().gameplay().entity_name(id).unwrap_or("?")
                );
                *report.unkillable.entry(name).or_insert(0) += 1;
                ignore.insert(id, c.d.time() + 90.0);
            }
            continue;
        }
        // The nearest goal the scripts wait for.
        let g = c.d.session().gameplay();
        let mut goals: Vec<(f32, EntityId, String, Goal, Vec3)> = g
            .macros()
            .awaited_events()
            .into_iter()
            .filter_map(|(e, name)| {
                let kind = goal_of(&name)?;
                let at = g.entity_position(e)?;
                if visited
                    .get(&(e, name.clone()))
                    .is_some_and(|t| now - t < 300.0)
                {
                    return None;
                }
                // Detectors first (they move the chapters), then switches, then pickups.
                let rank = match kind {
                    Goal::Enter => 0.0,
                    Goal::Use => 1000.0,
                    Goal::Pick => 2000.0,
                };
                Some((rank + feet.distance(at), e, name, kind, at))
            })
            .collect();
        // Late in the level the way out is wanted first: the entity the scripts start the next
        // level from.
        if now > exit_after
            && now - last_exit_try > 120.0
            && let Some((e, _)) = g.named_entities().find(|(_, n)| *n == "Next Level Link")
            && let Some(at) = g.entity_position(e)
        {
            last_exit_try = now;
            goals.insert(0, (0.0, e, "Exit".to_string(), Goal::Enter, at));
        }
        goals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, entity, name, kind, at)) = goals.into_iter().next() else {
            // Nothing to go to: let the scripts run.
            c.d.wait(2.0);
            continue;
        };
        report.visits += 1;
        eprintln!(
            "[{level}] t={:.0} wall={:.0} goal {name}@{} {at} from {feet}",
            c.d.time(),
            started.elapsed().as_secs_f32(),
            c.d.session().gameplay().entity_name(entity).unwrap_or("?")
        );
        let label = format!(
            "{name}@{}",
            c.d.session().gameplay().entity_name(entity).unwrap_or("?")
        );
        let reach = if kind == Goal::Use { 1.8 } else { 2.0 };
        let arrived = c.travel(at, reach, GOAL_SECONDS);
        if !arrived && c.d.on_level() {
            report.teleports.push((
                c.d.time(),
                format!("{label} {at} from {}", c.d.session().feet()),
            ));
            // Something to be used is a thing in the way (a toilet cabin): a teleport into it
            // would shut the player in, so it is not visited.
            if kind != Goal::Use {
                c.d.teleport(at + Vec3::Y * 0.3);
                c.d.wait(0.5);
            }
        }
        if kind == Goal::Use && arrived && c.d.on_level() {
            c.d.playing_mut().session.look_at(at);
            let key = c.d.use_key();
            c.press(key);
        }
        c.d.wait(1.0);
        visited.insert((entity, name), c.d.time());
        if report.visits % 10 == 0 {
            eprintln!(
                "[{level}] t={:.0}s wall={:.0}s visits={} teleports={} events={} last={:?}",
                c.d.time(),
                started.elapsed().as_secs_f32(),
                report.visits,
                report.teleports.len(),
                c.d.events.len(),
                c.d.recent(1)
            );
        }
    }
    (c, report)
}

/// What the scripts still wait for and what the enemies are doing, when a chapter has not come
/// for a long time.
fn stall(c: &City, report: &mut Report, now: f32) {
    let g = c.d.session().gameplay();
    let awaited: Vec<String> = g
        .macros()
        .awaited_events()
        .iter()
        .filter(|(_, n)| !n.starts_with("Started") && !n.starts_with("Finished"))
        .map(|(e, n)| format!("{n}@{}", g.entity_name(*e).unwrap_or("?")))
        .collect();
    let feet = c.d.session().feet();
    eprintln!("  STALL t={now:.0} at {feet}: awaiting {awaited:?}");
    for p in g
        .alive_puppets()
        .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil)
    {
        eprintln!(
            "  STALL enemy {:?} at {:?} health {} ai {:?} foe {:?}",
            p.params_path, p.position, p.health, p.ai, p.blackboard.foe
        );
    }
    report.stalls.push((
        now,
        format!("no chapter event for {QUIET_SECONDS} s at {feet}"),
    ));
}

fn print_report(level: &str, c: &City, r: &Report) {
    eprintln!(
        "==== {level}: game time {:.1} s, left level: {}",
        c.d.time(),
        !c.d.on_level()
    );
    eprintln!("visits {}; teleports {}", r.visits, r.teleports.len());
    for t in &r.teleports {
        eprintln!("  teleport {t:?}");
    }
    for s in &r.stalls {
        eprintln!("  stall {s:?}");
    }
    eprintln!("unkillable (shots never hurt): {:?}", r.unkillable);
    eprintln!("NaN: {:?}", r.nan);
    eprintln!(
        "respawns/continues: {:?}",
        (c.d.playing().map(|p| p.session.respawns()), c.d.continues)
    );
    if let Some(p) = c.d.playing() {
        eprintln!("statistics: {:?}", p.session.level_statistics(0));
        eprintln!("unsupported: {}", c.d.unsupported());
    }
    let chapters: Vec<_> =
        c.d.events
            .iter()
            .filter(|(_, e)| e.starts_with("Started@Chapter") || e.starts_with("Finished@Chapter"))
            .collect();
    eprintln!("chapter events: {chapters:?}");
}

fn run(level: &str, seconds: f32) {
    let _ = ss2_testkit::require_game_data!();
    let (mut c, r) = drive(level, seconds);
    print_report(level, &c, &r);
    // One frame past the exit loads the next level.
    let left = !c.d.on_level();
    if left {
        c.d.until_loaded();
        let n = c.d.playing().map(|p| p.name.clone());
        eprintln!("next level: {n:?}");
    }
    assert!(r.nan.is_empty(), "NaN positions: {:?}", r.nan);
    assert!(left, "the level was not left in {seconds} s");
}

#[test]
#[ignore = "T09-600: long, run by hand"]
fn auto_1_4() {
    run("1_4_approachingcity", 1500.0);
}

#[test]
#[ignore = "T09-600: long, run by hand"]
fn auto_1_5() {
    run(
        "1_5_city_suburbs",
        std::env::var("SS2_AUTO_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500.0),
    );
}

#[test]
#[ignore = "T09-600: long, run by hand"]
fn auto_2_1() {
    run("2_1_swamp", 1500.0);
}

/// T09-633: Prince Chan's arena from its start, on foot, with what the scripts wait for.
#[test]
#[ignore = "T09-633: long, run by hand"]
fn auto_3_5() {
    run(
        "3_5_bossarena",
        std::env::var("SS2_AUTO_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(900.0),
    );
}
