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
