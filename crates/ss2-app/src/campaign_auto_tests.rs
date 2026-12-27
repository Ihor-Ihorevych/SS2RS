//! T09-600, data-gated: a level played from its start to its exit by a bot that needs no
//! hand-written route. The scripts say what they wait for (`awaited_events`): the bot walks
//! (navigation mesh, real collision) to the detector areas to be entered, the items to be picked
//! up and the switches to be used, shooting what it meets, and takes the exit when the scripts
//! give it. The player cannot die and carries the minigun, as in the other drives.
//!
//! **Runner limits** (reported, not engine bugs): a goal the walker cannot reach in
//! [`GOAL_SECONDS`] is reached by a teleport, counted and printed; rides and puzzles are not
//! understood, only what the scripts wait for is visited.

use super::city::{City, flat, navigation};
use super::*;
use std::collections::BTreeMap;

/// Game seconds a single goal is walked to before the bot teleports.
const GOAL_SECONDS: f32 = 90.0;
/// Game seconds nothing at all happens (no new event, no kill) before a stall is reported.
const QUIET_SECONDS: f32 = 90.0;
/// Game seconds without a chapter event after which the bot also goes after the enemies that are
/// left, wherever they stand.
const HUNT_AFTER: f32 = 60.0;
/// Game seconds without a chapter event after which every goal is taken by distance alone.
const FREE_ORDER_AFTER: f32 = 240.0;
/// Game seconds of one leg of a walk, after which the enemies near are looked at again.
const LEG_SECONDS: f32 = 6.0;
/// Game seconds without a chapter event within which a goal that cannot be walked to is not
/// teleported to while enemies are after the player.
const CHASED_QUIET_SECONDS: f32 = 400.0;
/// Metres within which the nearest enemy that is left is hunted on every round of a stall.
const HUNT_NEAR: f32 = 120.0;
/// Metres beyond which the nearest enemy that is left is hunted only when no goal of the scripts is
/// within the same distance (T09-680: `5_6_skyislands` chapter 4, where the last enemy of the
/// level stood on the first island 330 m away while the area that starts the chapter's timer was
/// 17 m from the bot: the hunt teleported it off the chapter's island for good).
const HUNT_FAR: f32 = 150.0;
/// Metres within which an enemy is fought before the walk goes on.
const ESCORT_RANGE: f32 = 25.0;
/// Metres under the bot's feet from which a goal with no floor under it is a pit, not a place to go.
const PIT_DEPTH: f32 = 15.0;

/// Metres under a flying enemy within which the bot looks for a floor to stand on.
const AIR_DEPTH: f32 = 40.0;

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
    probe(level, &c);
    // (entity, event) -> when it was last visited.
    let mut visited: BTreeMap<(EntityId, String), f32> = BTreeMap::new();
    let mut last_progress = (c.d.time(), c.d.events.len(), 0usize);
    let mut last_stall = 0.0f32;
    let mut hunt_turn = false;
    let mut chase_skip: BTreeMap<EntityId, f32> = BTreeMap::new();
    let mut last_dump = -100.0f32;
    // The player's last places (T09-694: where he was before the chapter began again).
    let mut trail: std::collections::VecDeque<(f32, Vec3)> = std::collections::VecDeque::new();
    let mut last_y: BTreeMap<EntityId, Vec3> = BTreeMap::new();
    let mut door_seen: BTreeMap<EntityId, (String, bool)> = BTreeMap::new();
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
        if std::env::var_os("SS2_AUTO_PROBE").is_some() {
            let g = c.d.session().gameplay();
            for (id, door) in g.doors() {
                let now_state = (format!("{:?}", door.state), door.locked);
                if door_seen.get(&id) != Some(&now_state) {
                    eprintln!(
                        "[{level}] DOOR t={now:.0} {} at {:?}: {:?} locked {}",
                        g.entity_name(id).unwrap_or("?"),
                        g.door_placement(id).map(|p| p.position),
                        door.state,
                        door.locked
                    );
                    door_seen.insert(id, now_state);
                }
            }
        }
        // A puppet that drops more than a metre between two looks is reported: where it was,
        // where it is, what it was doing (T09-662).
        if std::env::var_os("SS2_AUTO_PROBE").is_some() {
            for p in c.d.session().gameplay().alive_puppets() {
                let at = p.position;
                if let Some(before) = last_y.insert(p.entity, at)
                    && before.y - at.y > 1.0
                    && before.y - at.y < 400.0
                {
                    eprintln!(
                        "[{level}] FALL t={now:.2} {:?} {before:?} -> {at:?} health {} ai {:?} ground {:?} foe {:?}",
                        p.params_path
                            .as_deref()
                            .map(|s| s.rsplit('/').next().unwrap_or(s)),
                        p.health,
                        p.ai.phase,
                        p.ground.footing(),
                        p.blackboard.foe
                    );
                }
            }
        }
        if std::env::var_os("SS2_AUTO_PROBE").is_some() && now - last_dump >= 15.0 {
            last_dump = now;
            for p in
                c.d.session()
                    .gameplay()
                    .alive_puppets()
                    .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil)
            {
                eprintln!(
                    "[{level}] PUPPET t={now:.0} {:?} at {:?} health {} ai {:?} script {:?}",
                    p.params_path
                        .as_deref()
                        .map(|s| s.rsplit('/').next().unwrap_or(s)),
                    p.position,
                    p.health,
                    p.ai.phase,
                    p.script
                );
            }
        }
        if std::env::var_os("SS2_AUTO_PROBE").is_some() {
            if trail.back().is_none_or(|(t, _)| now - t >= 0.5) {
                trail.push_back((now, feet));
                if trail.len() > 24 {
                    trail.pop_front();
                }
            }
            if c.d
                .events
                .iter()
                .skip(shown)
                .any(|(_, e)| e.starts_with("PlayerBorn"))
                && now > 5.0
            {
                eprintln!("[{level}] PLAYER BORN again at t={now:.1}; last places {trail:?}");
                let s = c.d.session();
                if let Some(&(_, last)) = trail.back() {
                    let g = s.gameplay();
                    for (id, killer, placement) in g.killers() {
                        let centre = placement.w_axis.truncate();
                        if centre.distance(last) < 40.0 {
                            eprintln!(
                                "[{level}]   killer {} at {centre:?} kind {} sizes {:?} instant {} period {} amount {} abyss {}",
                                g.entity_name(id).unwrap_or("?"),
                                killer.kind,
                                killer.sizes,
                                killer.instant,
                                killer.period,
                                killer.amount,
                                killer.abyss
                            );
                        }
                    }
                }
                eprintln!(
                    "[{level}]   respawns {} deaths {} health {}",
                    s.respawns(),
                    s.deaths(),
                    s.health()
                );
            }
        }
        // `SS2_AUTO_EVENTS`: more events to print (comma-separated parts of their names).
        let extra = std::env::var("SS2_AUTO_EVENTS").unwrap_or_default();
        for (t, e) in c.d.events.iter().skip(shown) {
            if e.contains("Chapter")
                || e.contains("Next")
                || extra
                    .split(',')
                    .any(|part| !part.is_empty() && e.contains(part))
            {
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
        // A chapter that waits for kills (`AllKilled` of a group) while the rest stands far off and
        // idle: on every other round of a stall the bot walks up to the nearest one that is left
        // (a player would, to finish the fight), and goes to the places in between.
        if now - last_progress.0 > HUNT_AFTER {
            hunt_turn = !hunt_turn;
            // Enemies that have a foe are after the player: they are the fight that is on, and
            // they are hunted before anything else and for a short ignore only (found by T09-650:
            // `1_5`'s last fight; the bot shot at them from far off, missed, ignored them for 90 s
            // and left for goals of earlier chapters, through the door the fight had locked).
            let mut all = c.d.enemies();
            let chasers: Vec<EntityId> = c
                .d
                .session()
                .gameplay()
                .alive_puppets()
                .filter(|p| {
                    p.alignment == ss2_game::entities::Alignment::Evil && p.blackboard.foe.is_some()
                })
                .map(|p| p.entity)
                .collect();
            let chased = all.iter().any(|(id, _)| {
                chasers.contains(id) && chase_skip.get(id).is_none_or(|until| now > *until)
            });
            if chased {
                all.retain(|(id, _)| {
                    chasers.contains(id) && chase_skip.get(id).is_none_or(|until| now > *until)
                });
            } else {
                all.retain(|(id, _)| ignore.get(id).is_none_or(|until| now > *until));
            }
            all.sort_by(|a, b| a.1.distance(feet).total_cmp(&b.1.distance(feet)));
            // An enemy that is near is hunted on every round, not every other: a fight that is
            // being won must not be left for a goal on the far side of the level (found by T09-650:
            // `1_5`'s last fight, the goals left over from earlier chapters pulled the bot away
            // for minutes at a time).
            let near = all
                .first()
                .is_some_and(|(_, at)| at.distance(feet) < HUNT_NEAR);
            // A goal of the scripts close by comes before an enemy that is far away.
            let far_and_goal_near = all
                .first()
                .is_some_and(|(_, at)| at.distance(feet) > HUNT_FAR)
                && c.d
                    .session()
                    .gameplay()
                    .macros()
                    .awaited_events()
                    .into_iter()
                    .any(|(e, name)| {
                        let g = c.d.session().gameplay();
                        goal_of(&name).is_some()
                            && g.entity_position(e)
                                .is_some_and(|at| at.distance(feet) < HUNT_FAR)
                            && visited.get(&(e, name)).is_none_or(|t| now - t >= 300.0)
                    });
            if (hunt_turn || near || chased)
                && !far_and_goal_near
                && let Some(&(id, at)) = all.first()
            {
                eprintln!(
                    "[{level}] t={:.0} wall={:.0} hunt, {} enemies left, nearest {} {at} from {feet}",
                    c.d.time(),
                    started.elapsed().as_secs_f32(),
                    all.len(),
                    c.d.session().gameplay().entity_name(id).unwrap_or("?")
                );
                if !walk_and_fight(&mut c, at, 25.0, GOAL_SECONDS, &mut ignore) && c.d.on_level() {
                    report.teleports.push((
                        c.d.time(),
                        format!("hunt {at} from {}", c.d.session().feet()),
                    ));
                    // Beside the enemy on the mesh's floor, or on the collision's where the mesh
                    // has none (T09-671: the Fidos in `1_5`'s trench, four metres under a ledge
                    // that no shot passes), or far under a flier (T09-674).
                    if let Some(spot) = on_floor(&c, at)
                        .or_else(|| floor_beside(&c, at))
                        .or_else(|| floor_below(&c, at))
                    {
                        c.d.teleport(spot);
                        c.d.wait(0.5);
                    }
                }
                if c.d.on_level() && !c.shoot(id) {
                    *report
                        .unkillable
                        .entry(format!("hunt at {at}"))
                        .or_insert(0) += 1;
                    if chased {
                        chase_skip.insert(id, c.d.time() + 15.0);
                    } else {
                        ignore.insert(id, c.d.time() + 90.0);
                    }
                }
                continue;
            }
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
                // A trap's detector far under the floor the bot walks on, where the mesh has
                // no floor (the pit of `1_6`'s hall, T09-661): a player does not go there, and
                // the bot would fall in, be thrown back three times and then be left in it.
                if at.y < feet.y - PIT_DEPTH && on_floor(&c, at).is_none() {
                    return None;
                }
                if visited
                    .get(&(e, name.clone()))
                    .is_some_and(|t| now - t < 300.0)
                {
                    return None;
                }
                // Detectors first (they move the chapters), then switches, then pickups.
                // In a stall the nearest goal of any kind: the detectors may all be walked through
                // already, and the switch is what the scripts wait for.
                let rank = if now - last_progress.0 > FREE_ORDER_AFTER {
                    0.0
                } else {
                    match kind {
                        Goal::Enter => 0.0,
                        Goal::Use => 1000.0,
                        Goal::Pick => 2000.0,
                    }
                };
                Some((rank + feet.distance(at), e, name, kind, at))
            })
            .collect();
        // Late in the level the way out is wanted first: the entity the scripts start the next
        // level from.
        if now > exit_after
            && now - last_progress.0 > 200.0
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
        // A pickup is taken by touching it: walk onto it (the walker stops within `reach`,
        // and 1.5 m from a key is not touching it).
        let reach = match kind {
            Goal::Use => 1.8,
            Goal::Pick => 0.3,
            Goal::Enter => 0.6,
        };
        let arrived = walk_and_fight(&mut c, at, reach, GOAL_SECONDS, &mut ignore);
        if !arrived && c.d.on_level() {
            report.teleports.push((
                c.d.time(),
                format!("{label} {at} from {}", c.d.session().feet()),
            ));
            // Something to be used is a thing in the way (a toilet cabin): a teleport into it
            // would shut the player in, so it is not visited. Nor is a goal teleported to while
            // enemies are after the player and the quiet is not long (found by T09-622: `1_6`'s
            // first fight opens `door_06` when all of its zombies are dead; the bot went past the
            // locked door by teleport, left the fight and its neanderthals behind, and a fight
            // the player had to win was left standing for 1500 s).
            let chased = c.d.session().gameplay().alive_puppets().any(|p| {
                p.alignment == ss2_game::entities::Alignment::Evil && p.blackboard.foe.is_some()
            });
            if kind != Goal::Use
                && !(chased && now - last_progress.0 < CHASED_QUIET_SECONDS)
                && let Some(spot) = on_floor(&c, at)
            {
                c.d.teleport(spot);
                c.d.wait(0.5);
            }
        }
        // A switch the walk did not reach (the bot is on a roof or a floor it cannot come down
        // from: T09-672, `3_1`'s first chapter waits for a switch that stands on the street the bot
        // had left by teleport): beside it, never on it, on a floor of the mesh.
        let mut arrived = arrived;
        if kind == Goal::Use
            && !arrived
            && c.d.on_level()
            && let Some(spot) = beside(&c, at)
        {
            c.d.teleport(spot);
            c.d.wait(0.5);
            arrived = true;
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

/// Walk to `to` like [`City::travel`], in short legs; whatever comes within [`ESCORT_RANGE`] on
/// the way is shot first (a player does not run on with zombies at his heels, and a goal beyond a
/// door that a fight opens must not be reached by a teleport before the fight is won).
fn walk_and_fight(
    c: &mut City,
    to: Vec3,
    reach: f32,
    seconds: f32,
    ignore: &mut BTreeMap<EntityId, f32>,
) -> bool {
    let end = c.d.time() + seconds;
    let mut stuck = 0;
    while c.d.on_level() && c.d.time() < end {
        let now = c.d.time();
        let near = c.near_enemies(ESCORT_RANGE);
        if let Some(&(id, _)) = near
            .iter()
            .find(|(id, _)| ignore.get(id).is_none_or(|until| now > *until))
        {
            if !c.shoot(id) {
                ignore.insert(id, c.d.time() + 60.0);
            }
            continue;
        }
        if cut_off(c, to) {
            // Nothing walks there (a pit across the way, T09-661): the straight line the walker
            // falls back on would end in the pit, three throws back and then for good.
            return false;
        }
        let before = flat(c.d.session().feet(), to);
        if c.travel(to, reach, LEG_SECONDS.min(end - now)) {
            return true;
        }
        // Off the mesh and not getting nearer (T09-671: the ledge over `1_5`'s trench, where the
        // mesh ends and the straight line to a goal runs into a wall for the whole 90 s): go back
        // to the mesh, from where its routes lead on.
        if c.d.on_level() && before - flat(c.d.session().feet(), to) < 0.5 {
            stuck += 1;
            if stuck >= 2 {
                stuck = 0;
                back_to_mesh(c);
            }
        } else {
            stuck = 0;
        }
    }
    !c.d.on_level()
}

/// Walk to the nearest part of the navigation mesh when the player stands off it (within 25 m and
/// 4 m of height); a player who has wandered onto a ledge the mesh does not cover goes back the way
/// he came.
fn back_to_mesh(c: &mut City) {
    let feet = c.d.session().feet();
    if c.nav
        .floor_within(feet.x, feet.z, feet.y - 3.0, feet.y + 3.0)
        .is_some()
    {
        return;
    }
    let nearest = c
        .nav
        .mesh()
        .nodes
        .iter()
        .map(|n| n.center())
        .filter(|p| (p.y - feet.y).abs() < 4.0 && flat(*p, feet) < 25.0)
        .min_by(|a, b| flat(*a, feet).total_cmp(&flat(*b, feet)));
    if let Some(spot) = nearest {
        eprintln!("[auto] off the mesh at {feet}: back to {spot}");
        c.travel(spot, 1.5, 15.0);
    }
}

/// A spot beside `at` where the player can stand on the level's collision (no mesh floor there, as
/// in `1_5`'s trench, T09-671): 3 m off in the first of eight directions whose floor is within
/// 0.6 m of `at`'s height and whose line to `at` is free.
fn floor_beside(c: &City, at: Vec3) -> Option<Vec3> {
    let world = c.d.session().collision_world();
    let walk = ss2_physics::query::QueryFilter {
        mask: ss2_physics::spatial::Layers::PLATFORM,
        ..Default::default()
    };
    (0..8).find_map(|k| {
        let a = k as f32 * std::f32::consts::FRAC_PI_4;
        let spot = Vec3::new(at.x + 3.0 * a.cos(), at.y + 1.5, at.z + 3.0 * a.sin());
        let ray = ss2_physics::geometry::Ray::new(spot, Vec3::NEG_Y)?;
        let hit = ss2_physics::query::SpatialQuery::raycast(world, &ray, 4.0, &walk)?;
        if (hit.point.y - at.y).abs() > 0.6 {
            return None;
        }
        // The eyes see the enemy from there.
        let eyes = Vec3::new(spot.x, hit.point.y + 1.5, spot.z);
        let target = at + Vec3::Y * 0.6;
        let line = target - eyes;
        let sight = ss2_physics::geometry::Ray::new(eyes, line)?;
        let blocked =
            ss2_physics::query::SpatialQuery::raycast(world, &sight, line.length(), &walk)
                .is_some();
        (!blocked).then(|| Vec3::new(spot.x, hit.point.y + 0.3, spot.z))
    })
}

/// Whether the player stands on the navigation mesh and `to` is on it too, and no route of the
/// mesh joins them (the two halves of a level that a pit divides).
fn cut_off(c: &City, to: Vec3) -> bool {
    let feet = c.d.session().feet();
    c.nav
        .floor_within(feet.x, feet.z, feet.y - 3.0, feet.y + 3.0)
        .is_some()
        && on_floor(c, to).is_some()
        && c.nav.find_path(feet, to).is_none()
}

/// A spot to teleport to near `at`: on the navigation mesh's floor under it. A detector hangs a
/// little above the floor; where there is none (over a shaft, or the cabin of `2_4`'s cable car
/// that a script is to carry past the detector) the bot does not go there: the player would fall
/// to his death and the chapter would start again (T09-623).
fn on_floor(c: &City, at: Vec3) -> Option<Vec3> {
    c.nav
        .floor_within(at.x, at.z, at.y - 6.0, at.y + 3.0)
        .map(|y| Vec3::new(at.x, y + 0.3, at.z))
}

/// A spot to stand under an enemy that hovers high above every floor (T09-674: the jet packers
/// and the helicopter of `1_6`'s chapter 7 wait 12 to 20 m over the plateau, where `on_floor`
/// finds nothing): the highest floor of the mesh under it, nearest first, within [`AIR_DEPTH`].
pub(super) fn floor_below(c: &City, at: Vec3) -> Option<Vec3> {
    for radius in [0.0_f32, 4.0, 8.0, 15.0] {
        let steps = if radius == 0.0 { 1 } else { 8 };
        let mut best: Option<Vec3> = None;
        for step in 0..steps {
            let angle = step as f32 * std::f32::consts::FRAC_PI_4;
            let (x, z) = (at.x + radius * angle.cos(), at.z + radius * angle.sin());
            if let Some(y) = c.nav.floor_within(x, z, at.y - AIR_DEPTH, at.y)
                && best.is_none_or(|b| y > b.y - 0.3)
            {
                best = Some(Vec3::new(x, y + 0.3, z));
            }
        }
        if best.is_some() {
            return best;
        }
    }
    None
}

/// A spot on the navigation mesh's floor 1.6 to 3 m from `at` (a switch is a thing to stand
/// beside, not on), nearest the goal's height.
fn beside(c: &City, at: Vec3) -> Option<Vec3> {
    let mut best: Option<(f32, Vec3)> = None;
    for radius in [1.6_f32, 2.2, 3.0] {
        for step in 0..8 {
            let angle = step as f32 * std::f32::consts::FRAC_PI_4;
            let (x, z) = (at.x + radius * angle.cos(), at.z + radius * angle.sin());
            if let Some(y) = c.nav.floor_within(x, z, at.y - 3.0, at.y + 3.0) {
                let spot = Vec3::new(x, y + 0.3, z);
                let score = (y - at.y).abs() + radius * 0.1;
                if best.is_none_or(|(s, _)| score < s) {
                    best = Some((score, spot));
                }
            }
        }
        if best.is_some() {
            break;
        }
    }
    best.map(|(_, spot)| spot)
}

/// `SS2_AUTO_PROBE`: where every enemy stands and whether the navigation mesh leads to it.
fn probe(level: &str, c: &City) {
    if std::env::var_os("SS2_AUTO_PROBE").is_none() {
        return;
    }
    let from = c.d.session().feet();
    let g = c.d.session().gameplay();
    // `SS2_AUTO_VARS`: script variables (comma-separated) and the entities they name.
    if let Ok(names) = std::env::var("SS2_AUTO_VARS") {
        for index in 0..g.macros().instance_count() {
            for name in names.split(',') {
                if let Some(v) = g.macros().variable(index, name) {
                    let at: Vec<_> = v
                        .entities()
                        .into_iter()
                        .map(|e| (g.entity_name(e).unwrap_or("?"), g.entity_position(e)))
                        .collect();
                    eprintln!("[{level}] VAR instance {index} {name} = {at:?}");
                }
            }
        }
    }
    // `SS2_AUTO_PATH_TO` (`x,y,z`): whether the navigation mesh leads from the player to a spot,
    // and the floor it has under the spot.
    if let Ok(spot) = std::env::var("SS2_AUTO_PATH_TO") {
        let n: Vec<f32> = spot
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect();
        if let [x, y, z] = n[..] {
            let to = Vec3::new(x, y, z);
            eprintln!(
                "[{level}] PATH from {from} to {to}: {:?}, floor under it {:?}",
                c.nav.find_path(from, to).map(|p| p.len()),
                on_floor(c, to)
            );
        }
    }
    // `SS2_AUTO_FLOOR_AT` (`x,y,z`): what a ray down from `y` meets on a grid of 9 x 9 points
    // half a metre apart round (x, z): the first surface's height (collision, as the walker meets
    // it), and where the navigation mesh has its floor.
    if let Ok(spot) = std::env::var("SS2_AUTO_FLOOR_AT") {
        let n: Vec<f32> = spot
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect();
        if let [x, y, z] = n[..] {
            let world = c.d.session().collision_world();
            let walk = ss2_physics::query::QueryFilter {
                mask: ss2_physics::spatial::Layers::PLATFORM,
                dynamics: std::env::var_os("SS2_AUTO_FLOOR_DYN").is_some(),
                ..Default::default()
            };
            // The doors and their ids as colliders.
            let g = c.d.session().gameplay();
            for (id, door) in g.doors() {
                let at = g.door_placement(id).map(|p| p.position);
                if at.is_some_and(|a| (a.x - x).abs() < 40.0 && (a.z - z).abs() < 40.0) {
                    eprintln!(
                        "[{level}] DOORID {} collider {} at {at:?} {:?}",
                        g.entity_name(id).unwrap_or("?"),
                        id.to_u64(),
                        door.state
                    );
                }
            }
            for b in g.static_breakables() {
                if b.entity.to_u64() == 4 {
                    eprintln!(
                        "[{level}] BREAKABLE {} collider 4 at {:?} model {:?} phase {} gone {}",
                        g.entity_name(b.entity).unwrap_or("?"),
                        g.entity_position(b.entity),
                        b.model(),
                        b.phase(),
                        b.gone()
                    );
                }
            }
            for prop in g.alive_props() {
                if prop.entity.to_u64() == 4
                    || ((prop.position.x - x).abs() < 12.0 && (prop.position.z - z).abs() < 12.0)
                {
                    eprintln!(
                        "[{level}] PROP {} collider {} at {:?} model {:?} mechanism {:?} destroyed {}",
                        g.entity_name(prop.entity).unwrap_or("?"),
                        prop.entity.to_u64(),
                        prop.position,
                        prop.model_path,
                        prop.mechanism,
                        prop.destroyed
                    );
                }
            }
            // Every surface on the vertical through (x, z), down from `y`.
            let mut from = y;
            for _ in 0..8 {
                let Some(hit) = ss2_physics::geometry::Ray::new(Vec3::new(x, from, z), Vec3::NEG_Y)
                    .and_then(|ray| {
                        ss2_physics::query::SpatialQuery::raycast(world, &ray, 300.0, &walk)
                    })
                else {
                    break;
                };
                eprintln!(
                    "[{level}] COLUMN at ({x}, {z}): y {:.2} normal {:?} collider {:?}",
                    hit.point.y, hit.normal, hit.collider
                );
                from = hit.point.y - 0.02;
            }
            for row in -4..=4 {
                let mut line = String::new();
                for col in -4..=4 {
                    let at = Vec3::new(x + col as f32 * 0.5, y, z + row as f32 * 0.5);
                    let hit = ss2_physics::geometry::Ray::new(at, Vec3::NEG_Y)
                        .and_then(|ray| {
                            ss2_physics::query::SpatialQuery::raycast(world, &ray, 300.0, &walk)
                        })
                        .map(|h| h.point.y);
                    let nav = c.nav.floor_within(at.x, at.z, y - 100.0, y + 3.0);
                    line += &format!(
                        " {}/{}",
                        hit.map_or("none".to_string(), |h| format!("{h:.1}")),
                        nav.map_or("-".to_string(), |h| format!("{h:.1}"))
                    );
                }
                eprintln!("[{level}] FLOOR z {:.1}:{line}", z + row as f32 * 0.5);
            }
        }
    }
    // `SS2_AUTO_MAP` (`x0,x1,z0,z1,y`): the first surface under `y` on a grid one metre apart, as the
    // tenths of a metre above the level's own zero (T09-671: the trench of `1_5` chapter 4).
    if let Ok(spec) = std::env::var("SS2_AUTO_MAP") {
        let n: Vec<f32> = spec
            .split(',')
            .filter_map(|v| v.trim().parse().ok())
            .collect();
        if let [x0, x1, z0, z1, y] = n[..] {
            let world = c.d.session().collision_world();
            let walk = ss2_physics::query::QueryFilter {
                mask: ss2_physics::spatial::Layers::PLATFORM,
                ..Default::default()
            };
            let mut z = z0;
            while z <= z1 {
                let mut line = format!("z {z:6.1}:");
                let mut x = x0;
                while x <= x1 {
                    let hit = ss2_physics::geometry::Ray::new(Vec3::new(x, y, z), Vec3::NEG_Y)
                        .and_then(|ray| {
                            ss2_physics::query::SpatialQuery::raycast(world, &ray, 300.0, &walk)
                        })
                        .map(|h| h.point.y);
                    line += &hit.map_or("  .. ".to_string(), |h| format!("{h:5.1}"));
                    x += 1.0;
                }
                eprintln!("[{level}] MAP {line}");
                let mut line = format!("z {z:6.1}:");
                let mut x = x0;
                while x <= x1 {
                    let nav = c.nav.floor_within(x, z, y - 100.0, y + 3.0);
                    line += &nav.map_or("  .. ".to_string(), |h| format!("{h:5.1}"));
                    x += 1.0;
                }
                eprintln!("[{level}] NAV {line}");
                z += 1.0;
            }
        }
    }
    // `SS2_AUTO_NAMES`: entities whose name contains the text, where they are now.
    if let Ok(text) = std::env::var("SS2_AUTO_NAMES") {
        for (id, name) in g.named_entities() {
            if name.contains(&text) {
                eprintln!(
                    "[{level}] NAME {name} #{} at {:?} mover {:?}",
                    id.to_u64(),
                    g.entity_position(id),
                    g.mover(id).map(|m| format!("{m:?}"))
                );
            }
        }
    }
    // `SS2_AUTO_AREAS`: detector areas whose name contains the text, with their state.
    if let Ok(text) = std::env::var("SS2_AUTO_AREAS") {
        for (id, area) in g.trigger_areas() {
            if g.entity_name(id).is_some_and(|n| n.contains(&text)) {
                eprintln!(
                    "[{level}] AREA {} {area:?}",
                    g.entity_name(id).unwrap_or("?")
                );
            }
        }
    }
    // The pickups within 80 m: where they are and what they are (a quest item that is not there
    // or is out of reach is the whole stall).
    for item in g.alive_items() {
        if (item.position - from).length() < 80.0 {
            eprintln!(
                "[{level}] ITEM at {:?} model {:?}",
                item.position, item.model_path
            );
        }
    }
    for (id, door) in g.doors() {
        let at = g.door_placement(id).map(|p| p.position);
        if at.is_some_and(|a| a.distance(from) < 60.0) {
            eprintln!(
                "[{level}] PROBE door {} at {at:?}: {:?} locked {}",
                g.entity_name(id).unwrap_or("?"),
                door.state,
                door.locked
            );
        }
    }
    for (id, at) in c.d.enemies() {
        let name = c.d.session().gameplay().entity_name(id).unwrap_or("?");
        let path = c.nav.find_path(from, at);
        eprintln!(
            "[{level}] PROBE from {from} enemy {name} at {at}: path {:?}",
            path.map(|p| p.len())
        );
    }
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
    probe("stall", c);
    for p in g
        .alive_puppets()
        .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil)
    {
        eprintln!(
            "  STALL enemy {:?} at {:?} health {} ai {:?} foe {:?} hidden {} invulnerable {} name {:?} ground {:?} refusal {:?} climb {:?} refused {} jumps {}",
            p.params_path,
            p.position,
            p.health,
            p.ai,
            p.blackboard.foe,
            p.hidden,
            p.invulnerable,
            g.entity_name(p.entity),
            p.ground.footing(),
            p.ground.last_refusal(),
            p.ground.last_no_climb(),
            p.ground.refused(),
            p.ground.jumps()
        );
    }
    // Where the mesh leads from each enemy to the player (T09-671): the nodes under both, the
    // route within the enemy's own step limits, and how many nodes the enemy's island has.
    for p in g
        .alive_puppets()
        .filter(|p| p.alignment == ss2_game::entities::Alignment::Evil)
    {
        let lim = p.nav.settings.limits(p.motion.as_ref());
        let island = island_size(&c.nav, p.position, lim.up, lim.down);
        eprintln!(
            "  STALL route {:?} at {:?}: node {:?} (player's {:?}) route {:?} back {:?} step {:?} island {island:?} fall {:?}",
            p.params_path
                .as_deref()
                .map(|s| s.rsplit('/').next().unwrap_or(s)),
            p.position,
            c.nav.node_at(p.position),
            c.nav.node_at(feet),
            c.nav
                .find_waypoints(p.position, feet, lim.down, lim.up)
                .map(|w| w.len()),
            c.nav
                .find_waypoints(feet, p.position, lim.down, lim.up)
                .map(|w| w.len()),
            lim,
            p.nav.settings.ground_limits(p.motion.as_ref()).fall,
        );
    }
    report.stalls.push((
        now,
        format!("no chapter event for {QUIET_SECONDS} s at {feet}"),
    ));
}

/// How many nodes of the mesh a body at `at` reaches over the links of its step limits (counted up
/// to 5000), `None` with no node under it.
fn island_size(nav: &ss2_world::nav::NavGraph, at: Vec3, up: f32, down: f32) -> Option<usize> {
    let nodes = &nav.mesh().nodes;
    let start = nav.node_at(at)?;
    let mut seen = vec![false; nodes.len()];
    let mut queue = vec![start];
    seen[start] = true;
    let mut next = 0;
    while next < queue.len() && queue.len() < 5000 {
        let owner = queue[next];
        next += 1;
        for link in &nodes[owner].links {
            let t = link.target as usize;
            let (x, z) = (link.point.x, link.point.z);
            let change = nodes[t].height_at(x, z) - nodes[owner].height_at(x, z);
            if seen[t] || change > up || -change > down {
                continue;
            }
            seen[t] = true;
            queue.push(t);
        }
    }
    Some(queue.len())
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
    // `SS2_AUTO_TRACE=Part,Part`: every event whose name contains one of the parts, with its time.
    if let Ok(parts) = std::env::var("SS2_AUTO_TRACE") {
        let parts: Vec<&str> = parts.split(',').collect();
        for (t, e) in
            c.d.events
                .iter()
                .filter(|(_, e)| parts.iter().any(|p| e.contains(p)))
        {
            eprintln!("  traced event {t:.1} {e}");
        }
    }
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

/// T09-670: the Chifang suburbs, a level of many stairs, played by the generic bot (to compare the floor
/// probe's rules: `SS2_AUTO_MAX` is the game seconds).
#[test]
#[ignore = "T09-670: long, run by hand"]
fn auto_3_1() {
    run(
        "3_1_chifang_suburbs",
        std::env::var("SS2_AUTO_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500.0),
    );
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

/// The levels the headless census (`ss2-game`'s `level_exits`, which has no scene) cannot leave:
/// the same bot, with the scene and the real collision. `SS2_AUTO_MAX` is the game seconds.
fn auto_stuck(level: &str) {
    run(
        level,
        std::env::var("SS2_AUTO_MAX")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(1500.0),
    );
}

#[test]
#[ignore = "long, run by hand"]
fn auto_1_6() {
    auto_stuck("1_6_inside_temple");
}

#[test]
#[ignore = "long, run by hand"]
fn auto_2_4() {
    auto_stuck("2_4_woodstock");
}

#[test]
#[ignore = "long, run by hand"]
fn auto_3_3() {
    auto_stuck("3_3_chaolin_chambers");
}

#[test]
#[ignore = "long, run by hand"]
fn auto_5_4() {
    auto_stuck("5_4_town_sewers");
}

#[test]
#[ignore = "long, run by hand"]
fn auto_5_6() {
    auto_stuck("5_6_skyislands");
}

/// T09-672: the switch of `3_1`'s first chapter (`StaticModel086`), used from a spot beside it,
/// ends the chapter and starts the next.
#[test]
#[ignore = "T09-672: data-gated, a minute"]
fn the_switch_of_3_1_ends_the_first_chapter() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = {
        let d = Driver::start_at("3_1_chifang_suburbs", None).expect("game data");
        City {
            d,
            nav: navigation("3_1_chifang_suburbs"),
            side: false,
        }
    };
    c.d.wait(3.0);
    let g = c.d.session().gameplay();
    let switch = g
        .macros()
        .awaited_events()
        .into_iter()
        .find(|(e, n)| n == "Used" && g.entity_name(*e) == Some("StaticModel086"))
        .map(|(e, _)| e)
        .expect("a script waits for the switch to be used");
    let at = g.entity_position(switch).expect("the switch is placed");
    eprintln!("switch at {at:?}");
    let spot = std::env::var("SS2_AUTO_FROM")
        .ok()
        .map(|v| {
            let n: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            Vec3::new(n[0], n[1], n[2])
        })
        .unwrap_or(at + Vec3::new(1.5, 0.3, 0.0));
    c.d.teleport(spot);
    c.d.wait(1.0);
    eprintln!("player at {:?}", c.d.session().feet());
    c.d.playing_mut().session.look_at(at);
    let key = c.d.use_key();
    c.press(key);
    c.d.wait(2.0);
    let ended = c.d.run_until(60.0, |d| d.seen("Started@ChapterInfo001_b"));
    for (t, e) in
        c.d.events
            .iter()
            .filter(|(_, e)| e.contains("Chapter") || e.contains("Used@"))
    {
        eprintln!("  t={t:.1} {e}");
    }
    eprintln!("unsupported: {}", c.d.unsupported());
    assert!(ended, "the switch did not start the next chapter");
}

/// `1_6_inside_temple`, chapter 7: the explosive switch lights a fuze, the fuze's clips raise
/// their events, and the blocker stone breaks (`Destroyed` is what the chapter's scripts wait
/// for). With the scene, as the app plays it.
#[test]
#[ignore = "T09-620: data-gated, a minute"]
fn the_blocker_stone_of_1_6_breaks_after_the_switch() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = {
        let d = Driver::start_at("1_6_inside_temple", Some("Chapter007")).expect("game data");
        City {
            d,
            nav: navigation("1_6_inside_temple"),
            side: false,
        }
    };
    c.d.wait(3.0);
    let g = c.d.session().gameplay();
    let switch = g
        .macros()
        .awaited_events()
        .into_iter()
        .find(|(e, n)| n == "Used" && g.entity_name(*e) == Some("StaticModel089"))
        .map(|(e, _)| e)
        .expect("a script waits for the switch to be used");
    let at = g.entity_position(switch).expect("the switch is placed");
    c.d.teleport(at + Vec3::new(1.5, 0.3, 0.0));
    c.d.wait(1.0);
    c.d.playing_mut().session.look_at(at);
    let key = c.d.use_key();
    c.press(key);
    {
        let g = c.d.session().gameplay();
        for (id, name) in g.named_entities() {
            if name.contains("Fuze") || name.contains("Smoke") || name.contains("Blocker") {
                eprintln!(
                    "  {name}: mover {} clips {:?}, at {:?}",
                    g.mover(id).is_some(),
                    g.mover(id).map(|m| m.looping),
                    g.entity_position(id)
                );
            }
        }
    }
    probe("1_6", &c);
    let broke = c.d.run_until(120.0, |d| d.seen("Destroyed@StaticModel090"));
    for (t, e) in c.d.events.iter().filter(|(_, e)| {
        e.contains("Fuze") || e.contains("Destroyed@Static") || e.contains("Used@")
    }) {
        eprintln!("  t={t:.1} {e}");
    }
    eprintln!("unsupported: {}", c.d.unsupported());
    assert!(broke, "the blocker stone did not break");
}

/// T09-674: after the blocker stone of `1_6`'s chapter 7 breaks, its jet packers and helicopter
/// hover far above the plateau; can the player hurt them from the floor under them?
#[test]
#[ignore = "T09-674: data-gated, a minute"]
fn the_flyers_of_1_6_chapter_7_can_be_shot() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = {
        let d = Driver::start_at("1_6_inside_temple", Some("Chapter007")).expect("game data");
        City {
            d,
            nav: navigation("1_6_inside_temple"),
            side: false,
        }
    };
    c.d.wait(3.0);
    let g = c.d.session().gameplay();
    let switch = g
        .macros()
        .awaited_events()
        .into_iter()
        .find(|(e, n)| n == "Used" && g.entity_name(*e) == Some("StaticModel089"))
        .map(|(e, _)| e)
        .expect("a script waits for the switch to be used");
    let at = g.entity_position(switch).expect("the switch is placed");
    c.d.teleport(at + Vec3::new(1.5, 0.3, 0.0));
    c.d.wait(1.0);
    c.d.playing_mut().session.look_at(at);
    let key = c.d.use_key();
    c.press(key);
    let broke = c.d.run_until(120.0, |d| d.seen("Destroyed@StaticModel090"));
    assert!(broke, "the blocker stone did not break");
    c.d.wait(40.0);
    let foes = c.d.enemies();
    for (id, at) in &foes {
        let g = c.d.session().gameplay();
        let p = g.puppet(*id).expect("puppet");
        eprintln!(
            "  foe {:?} at {at:?} health {} ai {:?} foe {:?}",
            p.params_path
                .as_deref()
                .map(|s| s.rsplit('/').next().unwrap_or(s)),
            p.health,
            p.ai.phase,
            p.blackboard.foe
        );
    }
    for (id, at) in foes.into_iter().filter(|(_, at)| at.y > 40.0) {
        let Some(spot) = on_floor(&c, at - Vec3::new(0.0, 8.0, 0.0)) else {
            eprintln!("  no floor under {at:?}");
            continue;
        };
        c.d.teleport(spot);
        c.d.wait(0.5);
        let before =
            c.d.session()
                .gameplay()
                .puppet(id)
                .map(|p| (p.health, p.ground.footing(), p.invulnerable, p.hidden));
        let killed = c.shoot(id);
        let after =
            c.d.session()
                .gameplay()
                .puppet(id)
                .map(|p| (p.health, p.position));
        eprintln!("  shot {at:?} from {spot:?}: before {before:?} after {after:?} killed {killed}");
    }
}

/// Can the bot walk the plateau of `1_6`'s chapter 7 to the explosive switch? (A drive of the
/// whole level never pressed it.)
#[test]
#[ignore = "T09-620: data-gated, a minute"]
fn the_switch_of_1_6_can_be_walked_to() {
    let _ = ss2_testkit::require_game_data!();
    let mut c = {
        let d = Driver::start_at("1_6_inside_temple", Some("Chapter007")).expect("game data");
        City {
            d,
            nav: navigation("1_6_inside_temple"),
            side: false,
        }
    };
    c.d.wait(3.0);
    let switch = Vec3::new(169.538, 52.792, 1.911);
    for from in [
        Vec3::new(141.2, 52.1, -1.7),
        Vec3::new(124.9, 36.5, -19.0),
        Vec3::new(118.7, 46.7, -19.9),
    ] {
        c.d.teleport(from);
        c.d.wait(1.0);
        let path = c.nav.find_path(from, switch);
        eprintln!("from {from}: path {:?}", path.as_ref().map(Vec::len));
        let arrived = c.travel(switch, 2.0, 60.0);
        eprintln!(
            "  arrived {arrived} at {} (switch {switch})",
            c.d.session().feet()
        );
    }
}

/// `5_4_town_sewers`, chapter 4: the prisoner's panic loop (`AttackMelee("IdleCrouch_Panic")`
/// then an event that starts the loop again) must run at the pace of the clip, not many times a
/// tick.
#[test]
#[ignore = "T09-621: data-gated, a minute"]
fn the_panic_loop_of_5_4_runs_at_the_pace_of_its_clip() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start_at("5_4_town_sewers", Some("Chapter004")).expect("game data");
    d.wait(10.0);
    let loops = d
        .events
        .iter()
        .filter(|(_, e)| e.starts_with("Panic_Loop"))
        .count();
    eprintln!("Panic_Loop events in 10 s: {loops}");
    for p in d.session().gameplay().alive_puppets() {
        if let Some(brain) = &p.brain {
            let names: Vec<_> = brain
                .attacks
                .swings
                .iter()
                .map(|(n, s)| (n.as_str(), s.animation.as_str()))
                .collect();
            if names
                .iter()
                .any(|(n, _)| n.contains("Panic") || n.contains("Bow"))
                || p.params_path
                    .as_deref()
                    .is_some_and(|s| s.contains("Elvian"))
            {
                eprintln!("{:?}: swings {names:?}", p.params_path);
            }
        }
    }
    assert!(loops < 200, "{loops} Panic_Loop events in 10 s");
}

/// `2_4_woodstock`, T09-623: the chapter markers ride the cable car, which the chapter's first
/// script sends to its stop before `TeleportPlayersToCurentChapter` puts the player on the
/// marker. The player must stand on the car after that, not at the place the car left (the
/// player fell to his death there, and each restart began the same walk, every 3.5 s).
#[test]
#[ignore = "T09-623: data-gated, seconds"]
fn the_player_stands_on_the_cable_car_when_chapter_2_of_2_4_begins() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start_at("2_4_woodstock", Some("Chapter002")).expect("game data");
    d.wait(6.0);
    let g = d.session().gameplay();
    let car = g
        .named_entities()
        .find(|(_, n)| *n == "Platform_Mover")
        .and_then(|(id, _)| g.entity_position(id))
        .expect("the cable car is placed");
    let feet = d.session().feet();
    eprintln!("player {feet}, cable car {car}");
    assert!(
        (feet.x - car.x).hypot(feet.z - car.z) < 8.0 && (feet.y - car.y).abs() < 25.0,
        "the player stands at {feet}, the car at {car}"
    );
    assert!(feet.y > car.y - 22.0, "the player fell: {feet}");
}

/// `1_6_inside_temple`: the pit of `DetectorArea034` (y -54, under the hall) throws a player that
/// falls in back to a marker, three times; the navigation mesh does not lead across it to the cave
/// of chapter 6's end, and the bot does not take the trap's detector for a place to go (T09-661).
#[test]
#[ignore = "T09-661: data-gated, seconds"]
fn the_pit_of_1_6_throws_the_player_back_and_the_bot_keeps_out_of_it() {
    let _ = ss2_testkit::require_game_data!();
    let mut d = Driver::start_at("1_6_inside_temple", Some("Chapter006")).expect("game data");
    d.wait(3.0);
    let (pit, marker, cave) = {
        let g = d.session().gameplay();
        let place = |name: &str| {
            g.named_entities()
                .find(|(_, n)| *n == name)
                .and_then(|(id, _)| g.entity_position(id))
                .unwrap_or_else(|| panic!("{name} is placed"))
        };
        (
            place("DetectorArea034"),
            place("PathMarker028"),
            place("DetectorArea025"),
        )
    };
    let nav = navigation("1_6_inside_temple");
    let city = City {
        d,
        nav,
        side: false,
    };

    // The mesh has no floor under the trap's detector, and the two halves of the hall are not
    // joined: a walk straight on ends in the pit.
    assert!(on_floor(&city, pit).is_none(), "no floor under the pit");
    let south = Vec3::new(94.6, -24.94, 34.8);
    let north = Vec3::new(93.4, -24.97, 8.15);
    assert!(city.nav.find_path(south, cave).is_none());
    assert!(city.nav.find_path(north, cave).is_some());
    assert!(on_floor(&city, cave).is_some());

    // Three falls are thrown back to the marker, each with an `Activated`.
    let mut d = city.d;
    for fall in 1..=3 {
        d.teleport(pit + Vec3::new(0.0, 0.5, 0.0));
        // Not longer: the enemies of the hall find whoever stands at the marker, and their blows
        // throw him down again (T09-122).
        d.wait(0.3);
        let seen = d
            .events
            .iter()
            .filter(|(_, e)| e == "Activated@DetectorArea034")
            .count();
        assert_eq!(seen, fall, "fall {fall} fires the detector once");
        let feet = d.session().feet();
        assert!(
            feet.y > marker.y - 2.0,
            "fall {fall} is thrown back to the marker, not left in the pit: {feet}"
        );
    }
}
