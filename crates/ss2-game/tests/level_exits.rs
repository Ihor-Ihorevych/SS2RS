//! Data-gated (skips without `SS2_DATA_DIR`): can each campaign level still be left? A level
//! changes only when a script or a detector area starts the chapter that names the next level, so
//! one unsupported step on the way there leaves the player in the level for good (roadmap T09-027).
//!
//! Every level is spawned and its scripts run, with a player that cheats all it can: it never
//! dies, it is wherever the scripts are waiting for somebody (there is no geometry, so no door or
//! wall holds it), every enemy and prop is destroyed as soon as it is there, and a custom
//! detector is touched by whatever was registered with it, what a script waits to be used is
//! used, and a ride a script waits to be boarded is boarded (T09-162). What it never does is call
//! a script,
//! a spawner, a door or a chapter. So a level reached here may still be blocked by something in
//! its geometry, but a level not reached is blocked by the scripts. (A puppet with more than 1000 health is
//! worn down by 500 a second instead, so what a script does as it loses health happens.)
//!
//! `SS2_LEVEL` limits the run to the levels whose id contains it; `--nocapture` shows the table.
//! `SS2_NEAREST` sends the player to the nearest place first, and to a chapter's own place when it
//! starts: it keeps the order the level was built for better than "least visited" does.
//! `SS2_TRACE` (comma-separated parts of `Event@Object`) prints the matching events as they come.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::{GameplayWorld, player_entity_id};
use ss2_game::items::PlayerPickups;
use ss2_game::player::PlayerVitals;
use ss2_game::player_hull::PlayerHull;
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use ss2_physics::query::QueryWorld;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const DT: f32 = 1.0 / 20.0;
/// Sim seconds a level is given.
const LIMIT: f32 = 1500.0;

/// How long nothing may happen before the player goes to a place held back for last.
const QUIET: f32 = 40.0;
/// Sim seconds a single chapter is given.
const CHAPTER_LIMIT: f32 = 400.0;
/// A puppet with more health than this is hurt in steps of [`BIG_BLOW`] a second.
const BIG_HEALTH: f32 = 1000.0;
/// The damage a big puppet takes a second.
const BIG_BLOW: f32 = 500.0;
/// Runs of one level, each holding back one more shortcut.
const RUNS: usize = 12;

struct Outcome {
    /// Sim seconds until the chapter a run was made for finished.
    finished: Option<f32>,
    /// Sim seconds until the next level was asked for.
    left: Option<f32>,
    /// The chapter the level was in at the end.
    current: String,
    /// Chapters before the exit that never started.
    skipped: Vec<String>,
    /// Where the player went last.
    last_goal: Option<EntityId>,
    /// Areas a script still listens to that went off before it began to.
    spent: Vec<EntityId>,
    /// What the scripts still waited for when time ran out and never heard.
    awaited: Vec<String>,
    unsupported: String,
}

fn name(world: &GameplayWorld, id: EntityId) -> String {
    world
        .entity_name(id)
        .map_or_else(|| format!("{id:?}"), str::to_string)
}

/// What a run is for.
#[derive(Clone, Copy, Default)]
struct Plan {
    /// Start the level at this chapter of the chain and end the run when it finishes.
    chapter: Option<usize>,
    /// Nearest place first (`SS2_NEAREST`; always on for a single chapter).
    nearest: bool,
}

fn play(vfs: &dyn Vfs, bytes: &[u8], last: &BTreeSet<EntityId>, plan: Plan) -> Outcome {
    let mut world = GameplayWorld::new();
    world.spawn_level(bytes).expect("the level spawns");
    let target = plan
        .chapter
        .and_then(|n| world.chapter_chain().get(n).copied());
    if let Some(chapter) = target {
        assert!(world.set_start_chapter(chapter), "a chapter of the chain");
    }
    let nearest = plan.nearest || target.is_some();
    let profile = AiProfile::default();
    world.resolve_enemy_attacks(vfs, &profile);
    world.resolve_macro_files(vfs);
    world.resolve_animation_lengths(vfs);
    let physics = QueryWorld::new();
    let mut cache = ss2_game::weapon_data::WeaponDataCache::new(false);
    let mut weapons = ss2_game::weapon_switch::PlayerWeapons::new(
        ss2_game::weapon_switch::starting_weapons(false),
        ss2_game::weapon_switch::AutoChangeWeapon::OnlyIfStronger,
        1,
        &mut cache,
        vfs,
    );
    let mut pickups = PlayerPickups::default();
    // Where the app starts the player: the first chapter of the chain.
    let mut at = target
        .or_else(|| world.chapter_chain().first().copied())
        .and_then(|c| world.entity_position(c))
        .or_else(|| world.player_starts().first().map(|s| s.position))
        .unwrap_or(Vec3::ZERO);
    let mut visits: BTreeMap<EntityId, u32> = BTreeMap::new();
    let mut started: BTreeSet<EntityId> = BTreeSet::new();
    let mut last_goal = None;
    let mut news = 0.0f32;
    let mut heard: BTreeSet<(String, Option<EntityId>)> = BTreeSet::new();
    world.set_event_log(true);
    let (mut time, mut step) = (0.0f32, 0u32);
    let limit = if target.is_some() {
        CHAPTER_LIMIT
    } else {
        LIMIT
    };
    let mut finished = None;
    while time < limit && world.activated_level_exit().is_none() && finished.is_none() {
        let hull = PlayerHull::standing(at);
        world.set_player_hull(0, hull);
        world.sync_player(0, at, true, 100.0);
        world.think_triggers(DT, at);
        world.think_mechanisms(DT);
        let _ = world.think_spawners(DT);
        world.think_rides(&physics, DT);
        for (event, object) in world.take_event_log() {
            if let Some(traced) = std::env::var_os("SS2_TRACE") {
                let line = format!(
                    "{event}@{}",
                    object.map_or_else(String::new, |o| name(&world, o))
                );
                if traced
                    .to_str()
                    .is_some_and(|t| t.split(',').any(|t| line.contains(t)))
                {
                    println!("    {time:7.1} {line}");
                }
            }
            if event == "Started"
                && let Some(chapter) = object
            {
                started.insert(chapter);
                // A chapter is started where the player stands in it.
                if nearest && let Some(place) = world.entity_position(chapter) {
                    at = place;
                }
            }
            if event == "Finished" && object.is_some() && object == target {
                finished = Some(time);
            }
            if heard.insert((event, object)) {
                news = time;
            }
        }
        world.step_items(&physics, DT);
        let _ = world.think_ai(&physics, &[at], &profile, DT);
        // What a character holds and a brain or script throws leaves its hand (the play session
        // aims it on the thrower's arc; here it only has to be let go of).
        for throw in world.take_picked_throws() {
            world.throw_picked_item(throw.from, throw.item, Vec3::Y);
        }
        world.step_flights(&physics, DT);
        let mut vitals = PlayerVitals::spawn(1.0, 0.0);
        let _ = world.collect_pickups(&hull, &mut vitals, &mut pickups, Some(&mut weapons));
        // Everything that can be hurt dies, a second after the last time.
        if step % 20 == 19 {
            // A big one (a boss, `2_5`'s spider with 4000) is worn down in steps, so what its
            // script does as it loses health is seen (T09-256); the rest die at once.
            let big: BTreeSet<TargetId> = world
                .alive_puppets()
                .filter(|p| p.health > BIG_HEALTH)
                .map(DamageTarget::target_id)
                .collect();
            for target in world.damage_targets_mut() {
                let point = target.position();
                let amount = if big.contains(&target.target_id()) {
                    BIG_BLOW
                } else {
                    1.0e7
                };
                target.receive_damage(DamageHit {
                    impulse: None,
                    amount,
                    damage_type: DamageType::Piercing,
                    dealer: TargetId(0),
                    direction: Vec3::Y,
                    point,
                });
            }
            world.sync_deaths();
        }
        // Every half second, somewhere else somebody is waited for.
        if step % 10 == 0 {
            let awaited = world.macros().awaited_events();
            let area = |id: EntityId| world.trigger_areas().find(|(a, _)| *a == id);
            // The areas scripts listen to, and the ones that start something by themselves.
            let mut goals: Vec<(EntityId, Vec3)> = awaited
                .iter()
                .filter_map(|(id, _)| area(*id))
                .map(|(id, a)| (id, a.position))
                .chain(
                    world
                        .trigger_areas()
                        .filter(|(_, a)| a.target.is_some())
                        .map(|(id, a)| (id, a.position)),
                )
                .collect();
            // Things to pick up that a script waits for.
            let picking = awaited.iter().any(|(_, e)| e.ends_with("Picked"));
            if picking {
                goals.extend(world.alive_items().map(|i| (i.entity, i.position)));
            }
            let custom: Vec<(EntityId, EntityId)> = world
                .trigger_areas()
                .flat_map(|(id, a)| a.registered.iter().map(move |&e| (id, e)))
                .collect();
            // The least visited goal, so that one that can't be satisfied does not hold the
            // rest; the places held back only once nothing new happens.
            let quiet = time - news > QUIET;
            if let Some(&(id, position)) = goals
                .iter()
                .filter(|(id, _)| quiet || !last.contains(id))
                .min_by_key(|(id, p)| {
                    let seen = visits.get(id).copied().unwrap_or(0);
                    // Nearest first: a person walks on from where they are.
                    let far = if nearest { p.distance(at) } else { 0.0 };
                    (seen, (far * 100.0) as i64)
                })
            {
                *visits.entry(id).or_insert(0) += 1;
                at = position;
                last_goal = Some(id);
            }
            // What a script waits to be used, if it can be used, and the ride it waits for
            // somebody to sit in, if a seat of it is open to a player.
            let player = player_entity_id(0);
            for (id, event) in &awaited {
                if event == "Used" {
                    world.use_entity(*id);
                }
                if event == "AllRidersSittingInRide"
                    && let Some(seat) = world.open_seat(*id)
                {
                    world.leave_ride(player);
                    world.board(player, *id, seat);
                }
            }
            for (area, entity) in custom {
                world.touch_custom_detection(area, entity);
            }
        }
        step += 1;
        time += DT;
    }
    let spent = world
        .macros()
        .awaited_events()
        .into_iter()
        .filter(|(id, event)| {
            heard.contains(&(event.clone(), Some(*id)))
                && world.trigger_areas().any(|(area, _)| area == *id)
        })
        .map(|(id, _)| id)
        .collect();
    let awaited: BTreeSet<String> = world
        .macros()
        .awaited_events()
        .into_iter()
        .filter(|(id, event)| !heard.contains(&(event.clone(), Some(*id))))
        .map(|(id, event)| format!("{}.{event}", name(&world, id)))
        .collect();
    // The chapters of the chain before the one that was left from.
    let chain = world.chapter_chain();
    let before = chain
        .iter()
        .position(|&c| Some(c) == world.current_chapter())
        .unwrap_or(0);
    Outcome {
        finished,
        left: world.activated_level_exit().map(|_| time),
        skipped: chain[..before]
            .iter()
            .filter(|c| !started.contains(c))
            .map(|&c| name(&world, c))
            .collect(),
        last_goal,
        spent,
        current: world
            .current_chapter()
            .map_or_else(String::new, |c| name(&world, c)),
        awaited: awaited.into_iter().collect(),
        unsupported: format!(
            "macros {:?}\n    actions {:?}\n    targets {:?}",
            world.macros().unsupported(),
            world.unsupported_actions_by_class(),
            world.trigger_unsupported_targets()
        ),
    }
}

/// Levels the headless walker cannot leave. It has no scene: a script that breaks a static
/// model (`macDestroyOnePhase`) finds none registered, and the levels whose first fight needs a
/// door or a player's walk to a place stay shut for it. The scene-driven bot of
/// `ss2-app/src/campaign_auto_tests.rs` is the tool for these (roadmap T09-620 to T09-624). Take a
/// level out once it gets through. (`2_4_woodstock` and `5_4_town_sewers` left this list: they
/// are left by the walker since the mover-clip events of T09-164.)
const KNOWN_STUCK: [&str; 3] = [
    "1_6_inside_temple",
    "3_3_chaolin_chambers",
    "5_6_skyislands",
];

#[test]
#[ignore = "minutes in a release build: run with --release -- --ignored --nocapture"]
fn every_campaign_level_can_be_left() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let only = std::env::var("SS2_LEVEL").unwrap_or_default();
    let mut levels: Vec<_> = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        // The campaign's last level names no next one.
        .filter(|l| l.has_map_type("SINGLE") && l.id != "7_7_mental" && l.id.contains(&only))
        .collect();
    levels.sort_by(|a, b| a.id.cmp(&b.id));
    let plan = Plan {
        chapter: None,
        nearest: std::env::var_os("SS2_NEAREST").is_some(),
    };
    let mut stuck = Vec::new();
    for level in &levels {
        let bytes = vfs.read(&level.wld).unwrap();
        // A place that ends the level while chapters are still to come, or that went off before
        // the script listening to it began, is one that the level's walls keep the player from:
        // hold it back and play again.
        let mut last = BTreeSet::new();
        let mut best: Option<Outcome> = None;
        for _ in 0..RUNS {
            let outcome = play(&vfs, &bytes, &last, plan);
            let early = match outcome.left {
                Some(_) if outcome.skipped.is_empty() => Vec::new(),
                Some(_) => outcome.last_goal.into_iter().collect(),
                None => outcome.spent.clone(),
            };
            let better = best
                .as_ref()
                .is_none_or(|b| outcome.left.is_some() && outcome.skipped.len() <= b.skipped.len());
            if better {
                best = Some(outcome);
            }
            let held = last.len();
            last.extend(early);
            if last.len() == held {
                break;
            }
        }
        let outcome = best.expect("played at least once");
        match outcome.left {
            Some(t) => println!(
                "{:<28} left after {t:.0} s, chapters never started: {:?}\n    {}",
                level.id, outcome.skipped, outcome.unsupported
            ),
            None => {
                println!(
                    "{:<28} STUCK in {}\n    awaits {:?}\n    {}",
                    level.id, outcome.current, outcome.awaited, outcome.unsupported
                );
                stuck.push(level.id.clone());
            }
        }
    }
    println!(
        "{} of {} levels left",
        levels.len() - stuck.len(),
        levels.len()
    );
    stuck.retain(|level| !KNOWN_STUCK.contains(&level.as_str()));
    assert!(
        stuck.is_empty(),
        "levels that could be left before: {stuck:?}"
    );
}

/// Does each chapter of a level finish when the level starts at it? The player goes to the
/// nearest place a script waits for, as in the census above, so what it shows is what the
/// scripts and the engine can do: a chapter that does not finish lists what its scripts still
/// wait for. (Doors and walls still do not exist here.) `SS2_LEVEL` picks the levels and `SS2_CHAIN` one chapter of the chain.
#[test]
#[ignore = "seconds per chapter in a release build: run with --release -- --ignored --nocapture"]
fn every_chapter_can_be_finished_where_it_starts() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let only = std::env::var("SS2_LEVEL").unwrap_or_default();
    let mut levels: Vec<_> = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .filter(|l| l.has_map_type("SINGLE") && l.id.contains(&only))
        .collect();
    levels.sort_by(|a, b| a.id.cmp(&b.id));
    for level in &levels {
        let bytes = vfs.read(&level.wld).unwrap();
        let count = {
            let mut world = GameplayWorld::new();
            world.spawn_level(&bytes).expect("the level spawns");
            world.chapter_chain().len()
        };
        let only_chain = std::env::var("SS2_CHAIN")
            .ok()
            .and_then(|c| c.parse::<usize>().ok());
        for n in 0..count {
            if only_chain.is_some_and(|c| c != n) {
                continue;
            }
            let plan = Plan {
                chapter: Some(n),
                nearest: true,
            };
            let outcome = play(&vfs, &bytes, &BTreeSet::new(), plan);
            if std::env::var_os("SS2_UNSUPPORTED").is_some() {
                println!("{} chain {n}: {}", level.id, outcome.unsupported);
            }
            match (outcome.finished, outcome.left) {
                (Some(t), _) => println!("{} chain {n}: finished after {t:.0} s", level.id),
                (None, Some(t)) => println!("{} chain {n}: level left after {t:.0} s", level.id),
                (None, None) => println!(
                    "{} chain {n}: NOT finished in {} (waits {:?})",
                    level.id, outcome.current, outcome.awaited
                ),
            }
        }
    }
}
