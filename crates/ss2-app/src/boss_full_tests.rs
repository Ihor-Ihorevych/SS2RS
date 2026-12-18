//! T09-630, data-gated, run by hand: a boss fight at full health, shot with the minigun by a bot
//! that never dies. The level is `SS2_BOSS_LEVEL` (from the chapter `SS2_BOSS_CHAPTER`), the
//! game-time cap `SS2_BOSS_MAX` (default 1500 s). The bot teleports to a place with a clear line
//! to the boss (what is real: the boss, its scripts, the hits; what is not: the player's
//! walking) and prints, every 10 s, the boss's health, state and invulnerability and what the
//! scripts still wait for, so a stall (a boss that does not take damage, a script that waits for
//! something that never happens) shows in the log.

use super::*;
use ss2_game::projectile::DamageTarget as _;

fn env_f32(name: &str, default: f32) -> f32 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// What the scripts of the level still wait for, as `Event@Object`.
fn awaited(d: &Driver) -> Vec<String> {
    let g = d.session().gameplay();
    g.macros()
        .awaited_events()
        .iter()
        .filter(|(_, n)| !n.starts_with("Started") && !n.starts_with("Finished"))
        .map(|(e, n)| format!("{n}@{}", g.entity_name(*e).unwrap_or("?")))
        .collect()
}

fn full_fight(level: &str, chapter: Option<&str>, seconds: f32) {
    let Some(mut d) = Driver::start_at(level, chapter) else {
        return;
    };
    let started = std::time::Instant::now();
    d.refill_to_the_most();
    d.arm();
    let mut seen_boss = false;
    let mut next_log = 0.0f32;
    let mut best = f32::MAX;
    let mut best_at = d.time();
    let mut place_until = 0.0f32;
    let mut attempt = 0u32;
    let mut shown = 0usize;
    let mut dead_at: Option<f32> = None;
    while d.on_level() && d.time() < seconds {
        let now = d.time();
        for (t, e) in d.events.iter().skip(shown) {
            if e.contains("Chapter")
                || e.contains("Boss")
                || e.contains("Died")
                || e.contains("Next")
            {
                eprintln!("[{level}] EVENT t={t:.0} {e}");
            }
        }
        shown = d.events.len();
        let boss = d.session().gameplay().boss().map(|(id, _)| id);
        let puppet = boss.and_then(|id| {
            d.session().gameplay().puppet(id).map(|p| {
                (
                    id,
                    p.position,
                    p.aim_point(),
                    p.health,
                    p.max_health,
                    p.alive,
                    p.invulnerable,
                )
            })
        });
        if let Some((id, at, aim, health, max, alive, invulnerable)) = puppet {
            seen_boss = true;
            if now >= next_log {
                next_log = now + 10.0;
                let bar = d.session().gameplay().boss_bar();
                eprintln!(
                    "[{level}] t={now:.0} wall={:.0} boss {id:?} at {at} health {health}/{max} alive {alive} invuln {invulnerable} bar {bar:?} player {} {} feet {}",
                    started.elapsed().as_secs_f32(),
                    d.session().health(),
                    d.session().armor(),
                    d.session().feet()
                );
            }
            if health < best - 1.0 {
                best = health;
                best_at = now;
            }
            if now - best_at > 120.0 && !invulnerable && alive {
                eprintln!(
                    "[{level}] STALL t={now:.0}: boss health {health} has not gone down for 120 s; awaiting {:?}",
                    awaited(&d)
                );
                best_at = now;
            }
            if alive && !invulnerable {
                if now >= place_until {
                    // A new place when the shots did not land, a near one to begin with.
                    if now - best_at > 3.0 || place_until == 0.0 {
                        let spot = |n: u32| {
                            let angle = n as f32 * 2.4;
                            let distance = [45.0, 25.0, 70.0, 12.0][(n / 3 % 4) as usize];
                            let up = [0.5, 3.0, 0.5, 8.0][(n / 5 % 4) as usize];
                            at + Vec3::new(angle.cos() * distance, up, angle.sin() * distance)
                        };
                        let next = (attempt..attempt + 24)
                            .find(|&n| d.can_shoot_from(spot(n), aim))
                            .unwrap_or(attempt);
                        d.teleport(spot(next));
                        attempt = next + 1;
                    }
                    place_until = now + 4.0;
                    d.arm();
                }
                d.playing_mut().session.look_at(aim);
                d.set_firing(true);
            } else {
                d.set_firing(false);
            }
            if !alive && dead_at.is_none() {
                dead_at = Some(now);
                eprintln!("[{level}] boss dead at t={now:.0}");
            }
        } else {
            d.set_firing(false);
            if now >= next_log {
                next_log = now + 10.0;
                eprintln!(
                    "[{level}] t={now:.0} no boss registered (seen before: {seen_boss}); awaiting {:?}",
                    awaited(&d)
                );
            }
        }
        if let Some(t) = dead_at
            && now - t > 90.0
            && now - t < 91.0
        {
            eprintln!(
                "[{level}] STALL: the boss died {:.0} s ago and the level is not left; awaiting {:?}",
                now - t,
                awaited(&d)
            );
        }
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    eprintln!(
        "==== {level}: game time {:.0} s, wall {:.0} s, boss seen {seen_boss}, left level {}",
        d.time(),
        started.elapsed().as_secs_f32(),
        !d.on_level()
    );
    eprintln!("unsupported: {}", d.unsupported());
    if d.playing().is_some() && !d.on_level() {
        // The statistics screen is read and left by the frames.
        d.run_until(30.0, |d| d.playing().is_none());
    }
    if d.playing().is_none() {
        d.until_loaded();
        eprintln!("next level: {:?}", d.playing().map(|p| p.name.clone()));
    }
}

#[test]
#[ignore = "T09-630: long, run by hand with SS2_BOSS_LEVEL"]
fn a_boss_at_full_health_is_shot_dead() {
    let Ok(level) = std::env::var("SS2_BOSS_LEVEL") else {
        return;
    };
    let chapter = std::env::var("SS2_BOSS_CHAPTER").ok();
    full_fight(&level, chapter.as_deref(), env_f32("SS2_BOSS_MAX", 1500.0));
}

/// T09-633, run by hand: Prince Chan's temple on foot. The player starts where `3_5_bossarena`
/// puts him and walks the navigation mesh towards the boss with no teleport; it prints where he
/// is every 5 s, and whether there is a clear line from his feet to the boss, and stops when
/// there is one or after `SS2_WALK_MAX` s (default 300). Before the walk it prints what the
/// mesh reaches and which of its places have a clear line to the boss and to the gong; with
/// `SS2_WALK_SHOOT` set it instead shoots at the boss from a grid of floor places (teleports:
/// the one thing that is not real) and prints what each took off him.
#[test]
#[ignore = "T09-633: run by hand"]
fn the_temple_is_walked_to_on_foot() {
    let _ = ss2_testkit::require_game_data!();
    let level = std::env::var("SS2_BOSS_LEVEL").unwrap_or_else(|_| "3_5_bossarena".into());
    let chapter = std::env::var("SS2_BOSS_CHAPTER").ok();
    let Some(d) = Driver::start_at(&level, chapter.as_deref()) else {
        return;
    };
    let mut c = super::city::City {
        d,
        nav: super::city::navigation(&level),
        side: false,
    };
    c.d.wait(2.0);
    let max = env_f32("SS2_WALK_MAX", 300.0);
    let boss_of = |c: &super::city::City| {
        let g = c.d.session().gameplay();
        g.boss()
            .map(|(id, _)| id)
            .and_then(|id| g.puppet(id).map(|p| (p.position, p.aim_point())))
    };
    let start = c.d.session().feet();
    let target = boss_of(&c);
    eprintln!(
        "start {start}; boss {target:?}; awaiting {:?}",
        awaited(&c.d)
    );
    if let Some((at, _)) = target {
        eprintln!("path start->boss: {:?}", c.nav.find_path(start, at));
    }
    mesh_report(&c, start, target.map(|t| t.0));
    if let Some((at, aim)) = target {
        // Every place of the mesh (where a player can stand) against the boss's aim point.
        let mut clear: Vec<(f32, Vec3)> = Vec::new();
        let mut total = 0;
        for n in &c.nav.mesh().nodes {
            for (fx, fz) in [(0.5, 0.5), (0.0, 0.0), (1.0, 1.0), (0.0, 1.0), (1.0, 0.0)] {
                let x = n.x as f32 + n.width as f32 * fx;
                let z = n.z as f32 + n.depth as f32 * fz;
                let y = n.plane[0] + n.plane[1] * x + n.plane[2] * z;
                let spot = Vec3::new(x, y + 0.5, z);
                total += 1;
                if c.d.can_shoot_from(spot, aim) {
                    clear.push((spot.distance(at), spot));
                }
            }
        }
        {
            let world = c.d.session().collision_world();
            let level = QueryFilter {
                mask: Layers::PLATFORM,
                ..QueryFilter::default()
            };
            for (x, y, z) in [
                (-6.2, 0.0, -151.0),
                (-6.2, 0.0, -120.0),
                (-6.2, 0.0, -60.0),
                (-6.2, 7.8, -100.0),
                (-30.0, 0.0, -150.0),
            ] {
                let from = aim + Vec3::Y;
                let to = Vec3::new(x, y + 1.5, z);
                let hit = Ray::new(from, to - from)
                    .and_then(|ray| world.raycast(&ray, from.distance(to), &level));
                eprintln!("ray from boss to {to}: {hit:?}");
            }
        }
        clear.sort_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!(
            "lines: {} of {total} mesh places have a clear line to {aim}; nearest {:?}",
            clear.len(),
            clear.iter().take(5).collect::<Vec<_>>()
        );
    }
    {
        // The gong, once it has come out (the arena script slides it from the temple).
        let find = |c: &super::city::City| {
            let g = c.d.session().gameplay();
            g.alive_props()
                .find(|p| g.entity_name(p.entity) == Some("Gong"))
                .map(|p| p.position + Vec3::Y * 3.0)
        };
        let rest = find(&c);
        c.d.wait(15.0);
        let out = find(&c);
        eprintln!("gong at rest {rest:?}, after 15 s {out:?}");
        if let Some(gong) = out {
            let mut clear: Vec<(f32, Vec3)> = Vec::new();
            for n in &c.nav.mesh().nodes {
                for (fx, fz) in [(0.5, 0.5), (0.0, 0.0), (1.0, 1.0), (0.0, 1.0), (1.0, 0.0)] {
                    let x = n.x as f32 + n.width as f32 * fx;
                    let z = n.z as f32 + n.depth as f32 * fz;
                    let y = n.plane[0] + n.plane[1] * x + n.plane[2] * z;
                    let spot = Vec3::new(x, y + 0.5, z);
                    if c.d.can_shoot_from(spot, gong) {
                        clear.push((spot.distance(gong), spot));
                    }
                }
            }
            clear.sort_by(|a, b| a.0.total_cmp(&b.0));
            eprintln!(
                "gong lines: {} clear mesh places; nearest {:?}, farthest {:?}",
                clear.len(),
                clear.first(),
                clear.last()
            );
        }
        let boss_now = boss_of(&c);
        eprintln!("boss after 15 s: {boss_now:?}");
    }
    if std::env::var_os("SS2_WALK_SHOOT").is_some() {
        // Real shots from places on the floor of the arena: does the boss's health go down?
        c.d.refill_to_the_most();
        let mut hits = 0;
        for z in [-150.0f32, -130.0, -100.0, -70.0, -40.0, -10.0, 20.0] {
            for x in [-70.0f32, -40.0, -6.0, 25.0, 55.0] {
                let Some(n) = c.nav.node_at(Vec3::new(x, 0.0, z)) else {
                    continue;
                };
                let node = &c.nav.mesh().nodes[n];
                let y = node.plane[0] + node.plane[1] * x + node.plane[2] * z;
                c.d.teleport(Vec3::new(x, y + 0.3, z));
                c.d.arm();
                c.d.wait(0.5);
                let Some((_, aim)) = boss_of(&c) else { break };
                let g = |c: &super::city::City| {
                    let g = c.d.session().gameplay();
                    g.boss()
                        .and_then(|(id, _)| g.puppet(id).map(|p| p.health))
                        .unwrap_or(0.0)
                };
                let before = g(&c);
                c.d.playing_mut().session.look_at(aim);
                c.d.set_firing(true);
                let end = c.d.time() + 2.0;
                while c.d.time() < end && c.d.frame() {}
                c.d.set_firing(false);
                let lost = before - g(&c);
                if lost > 0.0 {
                    hits += 1;
                }
                eprintln!("shot from ({x}, {y:.1}, {z}): boss lost {lost}");
            }
        }
        eprintln!("places where the boss was hurt: {hits}");
        return;
    }
    let began = c.d.time();
    let mut next_log = 0.0f32;
    while c.d.on_level() && c.d.time() - began < max {
        c.d.arm();
        let now = c.d.time() - began;
        let feet = c.d.session().feet();
        let Some((at, aim)) = boss_of(&c) else {
            eprintln!("t={now:.0} no boss yet; feet {feet}");
            c.d.wait(2.0);
            continue;
        };
        let line = c.d.can_shoot_from(feet + Vec3::Y * 0.5, aim);
        if now >= next_log {
            next_log = now + 5.0;
            eprintln!(
                "t={now:.0} feet {feet} boss {at} dist {:.1} line {line} path {:?}",
                feet.distance(at),
                c.nav.find_path(feet, at).map(|p| p.len())
            );
        }
        if line && feet.distance(at) < 120.0 {
            eprintln!("t={now:.0} CLEAR LINE at {feet}, boss {at}");
            break;
        }
        c.travel(at, 3.0, 4.0);
    }
    eprintln!(
        "end t={:.0} feet {} left level {}",
        c.d.time() - began,
        c.d.session().feet(),
        !c.d.on_level()
    );
}

/// The navigation mesh as the walk sees it: the heights of its nodes, the part reachable from
/// the start over the links (any step), and what lies under the boss.
fn mesh_report(c: &super::city::City, start: Vec3, boss: Option<Vec3>) {
    let nodes = &c.nav.mesh().nodes;
    let mut lowest = f32::MAX;
    let mut highest = f32::MIN;
    for n in nodes {
        let (cx, cz) = n.center_xz();
        let h = n.plane[0] + n.plane[1] * cx + n.plane[2] * cz;
        lowest = lowest.min(h);
        highest = highest.max(h);
    }
    eprintln!("mesh: {} nodes, height {lowest}..{highest}", nodes.len());
    let Some(first) = c.nav.node_at(start) else {
        eprintln!("mesh: nothing under the start");
        return;
    };
    let mut seen = vec![false; nodes.len()];
    let mut stack = vec![first];
    seen[first] = true;
    let mut top = f32::MIN;
    while let Some(i) = stack.pop() {
        let (cx, cz) = nodes[i].center_xz();
        top = top.max(nodes[i].plane[0] + nodes[i].plane[1] * cx + nodes[i].plane[2] * cz);
        for l in &nodes[i].links {
            if !seen[l.target as usize] {
                seen[l.target as usize] = true;
                stack.push(l.target as usize);
            }
        }
    }
    eprintln!(
        "mesh: {} nodes reachable from the start, the highest at {top}",
        seen.iter().filter(|s| **s).count()
    );
    if let Some(b) = boss {
        let under = c.nav.node_at(b);
        eprintln!(
            "mesh: under the boss {under:?} (reachable: {:?})",
            under.map(|u| seen[u])
        );
        // The nodes within 40 m of the boss in the plane, by height.
        let mut near: Vec<(f32, bool)> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, n)| {
                let (cx, cz) = n.center_xz();
                ((cx - b.x).hypot(cz - b.z) < 40.0)
                    .then(|| (n.plane[0] + n.plane[1] * cx + n.plane[2] * cz, seen[i]))
            })
            .collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        eprintln!("mesh: nodes within 40 m of the boss (height, reachable): {near:?}");
    }
}
