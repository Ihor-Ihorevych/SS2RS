//! T09-020a: the first boss fight (`1_8_bossarena`) driven through the app with the player's
//! data. The player is kept alive; the boss's health is set down to the arena script's own
//! thresholds (the fight at full health takes many minutes), and the last of it is shot away.

use super::*;
use ss2_game::entities::Alignment;
use ss2_game::foe::Foe;
use ss2_game::projectile::DamageTarget as _;
use std::collections::BTreeSet;

/// The registered boss: id, place, health, whether it lives.
fn boss(d: &Driver) -> Option<(EntityId, Vec3, f32, bool)> {
    let g = d.session().gameplay();
    let (id, _) = g.boss()?;
    g.puppet(id).map(|p| (id, p.position, p.health, p.alive))
}

/// Set the boss's health and report it to the scripts as damage.
fn hurt_to(d: &mut Driver, health: f32) {
    let (id, ..) = boss(d).expect("a boss");
    let puppet = d
        .playing_mut()
        .session
        .gameplay_mut()
        .puppet_mut(id)
        .expect("the boss");
    puppet.health = health;
    puppet.damaged_pending = true;
}

fn set_invulnerable(d: &mut Driver, on: bool) {
    let (id, ..) = boss(d).expect("a boss");
    let gameplay = d.playing_mut().session.gameplay_mut();
    gameplay.puppet_mut(id).expect("the boss").invulnerable = on;
}

fn invulnerable(d: &Driver) -> bool {
    boss(d).is_some_and(|(id, ..)| {
        d.session()
            .gameplay()
            .puppet(id)
            .is_some_and(|p| p.invulnerable)
    })
}

fn arrivals(d: &Driver) -> usize {
    d.events
        .iter()
        .filter(|(_, e)| e == "LastTacticMarkerReached@LeggedCharacter001")
        .count()
}

fn report(d: &Driver, what: &str) {
    let state = boss(d).map(|(_, p, h, a)| (p, h, a));
    println!("{what}: t {:.1} boss {state:?}", d.time());
}

#[test]
fn kwongo_is_fought_and_won() {
    let Some(mut d) = Driver::start("1_8_bossarena") else {
        return;
    };
    // The player stands still where the arena begins: the boss's rock would kill one with 100
    // of health and armour, and the death would start the fight again (T09-209).
    d.refill_to_the_most();
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, start, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 100_000.0, "the parameter file's health");
    let bar = d.session().gameplay().boss_bar().expect("a health bar");
    assert_eq!(bar.1, 1.0);
    report(&d, "start");

    // Part 1: the boss throws its rocks, and the catapults' crews walk to them and shoot it.
    let (mut rock, mut hit) = (false, false);
    let end = d.time() + 60.0;
    while !(rock && hit) && d.time() < end && d.frame() {
        let Some((_, at, health, _)) = boss(&d) else {
            break;
        };
        hit |= health < 100_000.0;
        // A young projectile near the boss; a catapult's shot is born half a kilometre off.
        rock |= d
            .session()
            .projectiles()
            .views()
            .any(|p| p.age < 0.5 && p.position.distance(at) < 350.0);
    }
    report(&d, "rock thrown and catapult hit");
    assert!(rock, "the boss never shot");
    assert!(hit, "no catapult ever hurt the boss");
    assert_eq!(d.session().deaths(), 0, "the fight was started again");

    // The three parts: under each threshold the boss walks on to the next stand. Four manned
    // catapults would kill it in about a minute, so from here the drive sets the pace.
    set_invulnerable(&mut d, true);
    for (part, health) in [74_000.0, 49_000.0, 9_000.0].into_iter().enumerate() {
        let before = arrivals(&d);
        hurt_to(&mut d, health);
        let arrived = d.run_until(90.0, |d| arrivals(d) > before);
        report(&d, "stand reached");
        assert!(arrived, "part {} never reached its stand", part + 2);
        d.wait(3.0);
        assert!(
            boss(&d).expect("a boss").1.y > -2.0,
            "the catapults' hits must not bury it"
        );
    }
    assert!(boss(&d).expect("a boss").1.distance(start) > 100.0);

    // Up close: its fist takes the turrets.
    let fist = d.run_until(60.0, |d| d.seen("RightFistDown@LeggedCharacter001"));
    report(&d, "fist");
    assert!(fist, "the fist never came down");
    d.wait(5.0);
    let catapults = d
        .session()
        .gameplay()
        .alive_puppets()
        .filter(|p| {
            p.params_path
                .as_deref()
                .is_some_and(|p| p.contains("KwongoCatapult"))
        })
        .count();
    assert_eq!(catapults, 0, "the first fist takes the catapults");

    // And it strikes again at a player standing under it.
    let fists = |d: &Driver| {
        d.events
            .iter()
            .filter(|(_, e)| e.contains("FistDown@"))
            .count()
    };
    let before = fists(&d);
    let at = boss(&d).expect("a boss").1;
    d.teleport(at + Vec3::new(0.0, 3.0, -60.0));
    let again = d.run_until(60.0, |d| fists(d) > before);
    assert!(again, "no further fist attack");

    // The last of its health, with the minigun: its aim point is high above its feet.
    set_invulnerable(&mut d, false);
    d.arm();
    hurt_to(&mut d, 300.0);
    let puppet = d.session().gameplay().puppet(id).expect("the boss");
    let (at, aim) = (puppet.position, puppet.aim_point());
    d.teleport(at + Vec3::new(0.0, 3.0, -30.0));
    let end = d.time() + 20.0;
    while d.time() < end && boss(&d).is_some_and(|b| b.3) {
        d.playing_mut().session.look_at(aim);
        d.set_firing(true);
        d.frame();
    }
    d.set_firing(false);
    report(&d, "killed");
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(d.session().gameplay().boss_bar().is_none());
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    // The world that loaded is the one whose exit leads on to `2_2`: the swamp, `2_1`.
    assert!(
        playing.session.gameplay().player_starts().iter().any(|s| s
            .next_level
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().contains("2_2_"))),
        "not 2_1 but {}",
        playing.name
    );
}

/// T09-171: the arena's spawned enemies leave the player alone and kill the Simbas at the
/// catapults, who are replaced.
#[test]
fn the_catapult_crews_are_attacked_and_replaced() {
    let Some(mut d) = Driver::start("1_8_bossarena") else {
        return;
    };
    // A death would make the crews anew with the rest of the chapter (T09-209), not replace one.
    d.refill_to_the_most();
    assert!(d.run_until(5.0, |d| boss(d).is_some()), "no boss");
    set_invulnerable(&mut d, true);
    let boss = boss(&d).expect("a boss").0;
    let mut crews = BTreeSet::new();
    let mut hunters = BTreeSet::new();
    while d.time() < 60.0 && d.frame() {
        let gameplay = d.session().gameplay();
        let mut alive = 0;
        for puppet in gameplay.alive_puppets() {
            if puppet.alignment == Alignment::Good {
                crews.insert(puppet.entity);
                alive += 1;
            } else if puppet.entity != boss
                && let Some(Foe::Puppet(foe)) = puppet.blackboard.foe
                && crews.contains(&foe)
            {
                hunters.insert(puppet.entity);
            }
        }
        let after_the_player = gameplay.alive_puppets().any(|p| {
            hunters.contains(&p.entity) && p.blackboard.foe.is_some_and(|f| f.is_player())
        });
        assert!(
            alive == 0 || !after_the_player,
            "a spawned enemy turned on the player"
        );
        // Four crew the catapults; a fifth is the first replacement.
        if crews.len() > 4 {
            break;
        }
    }
    assert!(!hunters.is_empty(), "nobody went for the crews");
    assert!(crews.len() > 4, "no crew died and was replaced: {crews:?}");
    assert_eq!(d.session().deaths(), 0, "the chapter was started again");
}

/// T09-306: Kwongo's first rock (a touch with direct damage 0 and range damage 300) hurts the player it
/// strikes: the player stands where the arena begins and the rock arrives about 11.7 s in.
#[test]
fn kwongo_s_rock_hurts_the_player_it_strikes() {
    let Some(mut d) = Driver::start("1_8_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    let (health, armor) = d.refill;
    let mut worst = 0.0_f32;
    while d.time() < 15.0 && d.frame() {
        let lost = (health - d.session().health()) + (armor - d.session().armor());
        worst = worst.max(lost);
    }
    assert!(
        worst >= 250.0,
        "the rock did {worst} of its 300 points to the player it struck"
    );
}

/// The breakable static models of the entity name, with the middle of their box.
fn statics_named(d: &Driver, name: &str) -> Vec<(EntityId, Vec3)> {
    let g = d.session().gameplay();
    g.static_breakables()
        .filter(|s| g.entity_name(s.entity) == Some(name))
        .map(|s| (s.entity, s.bounds().center()))
        .collect()
}

fn flower_left(d: &Driver, id: EntityId) -> bool {
    let g = d.session().gameplay();
    g.static_breakable(id).is_some_and(|s| !s.is_destroyed())
}

/// A point of the breakable static model that a shot from the player's eye meets. The middle of a
/// flower's box is empty, and a shot passes its petals from behind (T07-062).
fn part_in_view(d: &Driver, id: EntityId) -> Option<Vec3> {
    let model = d.session().gameplay().static_breakable(id)?;
    let (world, eye) = (d.session().collision_world(), d.session().camera().position);
    let (low, size) = (model.bounds().min, model.bounds().max - model.bounds().min);
    let shot = QueryFilter {
        front_only: true,
        ..QueryFilter::default()
    };
    (0..8 * 8 * 8).find_map(|n: u16| {
        let along = |m: u16| (f32::from(m % 8) + 0.5) / 8.0;
        let to = low + size * Vec3::new(along(n), along(n / 64), along(n / 8));
        let hit = world.raycast(&Ray::new(eye, to - eye)?, 200.0, &shot)?;
        hit.triangle
            .is_some_and(|t| model.owns_triangle(t))
            .then_some(hit.point)
    })
}

/// T09-020b: the ZumZum fight as it is: nothing is set but the player's health, weapon and
/// place. The player shoots the boss while it can be hurt and the flower it recharges from.
#[test]
fn zumzum_is_fought_and_won() {
    let Some(mut d) = Driver::start("2_6_bossarena") else {
        return;
    };
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, _, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 5_000.0, "the parameter file's health");
    let flowers = statics_named(&d, "flower_07");
    assert_eq!(flowers.len(), 4, "the four flowers break");
    let start = d.session().feet();
    d.arm();
    let (mut recharges, mut interrupted, mut healed, mut low) = (0, 0, false, health);
    let (mut hurt, mut kicked_cage, mut pictured) = (0.0, false, 0);
    let (mut was_healing, mut before) = (false, health);
    let (mut lowest_boss, mut highest_boss) = (f32::MAX, f32::MIN);
    // The flower being shot from, how often the place was changed, and since when its phase
    // has stood still.
    let mut place: Option<(EntityId, u32, usize, f32)> = None;
    let mut reported = 0.0;
    while d.time() < 600.0 && boss(&d).is_some_and(|b| b.3) {
        let g = d.session().gameplay();
        let puppet = g.puppet(id).expect("the boss");
        let (at, aim, now, safe) = (
            puppet.position,
            puppet.aim_point(),
            puppet.health,
            puppet.invulnerable,
        );
        let healing = puppet.vigour.healing() && !puppet.script.no_recharge;
        healed |= now > before + 0.5;
        before = now;
        low = low.min(now);
        lowest_boss = lowest_boss.min(at.y);
        highest_boss = highest_boss.max(at.y);
        recharges += u32::from(healing && !was_healing);
        // A recharge cut short: it stopped well under the end health.
        interrupted += u32::from(was_healing && !healing && now < 4_900.0);
        was_healing = healing;
        kicked_cage |= statics_named(&d, "Cage_01").iter().any(|c| {
            d.session()
                .gameplay()
                .static_breakable(c.0)
                .is_some_and(|s| s.phase() > 0)
        });
        // The flower to shoot: the one the boss recharges from, or, while it cannot be hurt,
        // the first one left.
        let flower = if healing {
            flowers
                .iter()
                .filter(|f| flower_left(&d, f.0))
                .min_by(|a, b| a.1.distance(at).total_cmp(&b.1.distance(at)))
        } else if safe {
            flowers.iter().find(|f| flower_left(&d, f.0))
        } else {
            None
        };
        let target = match flower {
            Some(&(entity, middle)) => {
                let phase = d
                    .session()
                    .gameplay()
                    .static_breakable(entity)
                    .map_or(0, |s| s.phase());
                let (tries, stuck) = match place {
                    Some((e, tries, p, since)) if e == entity && p == phase => {
                        (tries, d.time() - since > 4.0)
                    }
                    Some((e, tries, ..)) if e == entity => (tries, false),
                    _ => (0, true),
                };
                let moved = place.is_none_or(|p| p.0 != entity) || stuck;
                if moved {
                    let tries = tries + u32::from(place.is_some_and(|p| p.0 == entity));
                    let in_from = Vec3::new(-middle.x, 0.0, -middle.z).normalize_or_zero();
                    let side = ss2_core::math::Quat::from_rotation_y(tries as f32 * 0.8);
                    let spot = middle + side * in_from * 25.0;
                    d.teleport(Vec3::new(spot.x, middle.y, spot.z));
                    place = Some((entity, tries, phase, d.time()));
                } else if let Some(p) = place.as_mut()
                    && p.2 != phase
                {
                    (p.2, p.3) = (phase, d.time());
                }
                part_in_view(&d, entity).unwrap_or(middle)
            }
            None => {
                if place.take().is_some() {
                    d.teleport(start);
                }
                aim
            }
        };
        if d.time() >= reported {
            reported += 10.0;
            println!(
                "t {:.0}: health {now}, recharging {healing}, flower phases {:?}",
                d.time(),
                flowers
                    .iter()
                    .map(|f| d
                        .session()
                        .gameplay()
                        .static_breakable(f.0)
                        .map(|s| s.phase()))
                    .collect::<Vec<_>>(),
            );
        }
        if pictured < 4 && d.time() > 3.0 + 7.0 * pictured as f32 {
            d.set_firing(false);
            d.picture(&format!("zumzum_{pictured}"), aim);
            pictured += 1;
        }
        d.playing_mut().session.look_at(target);
        d.set_firing(true);
        if let Some(w) = d.playing_mut().weapons.as_mut() {
            w.ammo_mut().add(AmmoKind::Bullets, 5);
        }
        if !d.frame() {
            break;
        }
        hurt += 100.0 - d.session().health().min(100.0);
    }
    d.set_firing(false);
    println!(
        "won at {:.1} s: recharges {recharges}, cut short {interrupted}, lowest health {low}, hurt {hurt}, cage broken {kicked_cage}, height {lowest_boss}..{highest_boss}",
        d.time(),
    );
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(recharges > 0 && healed, "it never recharged");
    assert!(
        interrupted > 0,
        "breaking the flower did not stop a recharge"
    );
    assert!(highest_boss - lowest_boss > 20.0, "it flies up and down");
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    // The world that loaded is the one whose exit leads on to `3_2`: Chi Fang's suburbs, `3_1`.
    let exits: Vec<_> = playing
        .session
        .gameplay()
        .player_starts()
        .iter()
        .filter_map(|s| s.next_level.clone())
        .collect();
    assert!(
        exits
            .iter()
            .any(|n| n.to_ascii_lowercase().contains("3_2_")),
        "not 3_1 but {} with exits {exits:?}",
        playing.name
    );
}

/// T09-020b probe (local): how the boss moves and what it fires in a minute, the player standing
/// at the level's start and not shooting.
#[test]
#[ignore = "probe"]
fn zumzum_probe() {
    let Some(mut d) = Driver::start("2_6_bossarena") else {
        return;
    };
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, ..) = boss(&d).expect("a boss");
    let feet = d.session().feet();
    let mut anims: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let mut last_anim: Option<String> = None;
    let (mut inside, mut near10, mut samples) = (0u32, 0u32, 0u32);
    let mut dist_sum = 0.0;
    let mut hits = 0u32;
    let mut printed = 0.0;
    let mut last_pos = boss(&d).unwrap().1;
    let start = d.time();
    let mut tactics: std::collections::BTreeMap<String, u32> = std::collections::BTreeMap::new();
    let mut lost = 0.0_f32;
    let secs: f32 = std::env::var("ZZ_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60.0);
    while d.time() - start < secs {
        d.playing_mut().session.teleport(feet);
        d.playing_mut().session.set_vitals(100.0, 100.0);
        if !d.frame() {
            break;
        }
        let g = d.session().gameplay();
        let p = g.puppet(id).expect("boss");
        let player = d.session().feet();
        let to = p.position - player;
        let dist = to.length();
        let flat = to.x.hypot(to.z);
        samples += 1;
        dist_sum += dist;
        inside += u32::from(flat < p.hull.radius + 0.5 && to.y < 2.0 && to.y + p.hull.top > 0.0);
        near10 += u32::from(dist < 10.0);
        let anim = p.actions.animation().map(str::to_string);
        if anim != last_anim {
            if let Some(a) = &anim {
                *anims.entry(a.clone()).or_default() += 1;
            }
            last_anim = anim.clone();
        }
        let tactic = format!(
            "{:?}/{:?}",
            p.blackboard.mover_reason,
            p.patrol.current_tactic.and_then(|t| g.entity_name(t))
        );
        *tactics.entry(tactic.clone()).or_default() += 1;
        hits += d.session().health().lt(&100.0) as u32;
        lost += (100.0 - d.session().health()).max(0.0);
        let t = d.time() - start;
        if t >= printed {
            printed += 0.5;
            let speed = (p.position - last_pos).length() / 0.5;
            last_pos = p.position;
            println!(
                "t {t:5.1} dist {dist:6.1} flat {flat:6.1} up {:6.1} speed {speed:5.1} anim {:?} {tactic} hp {}",
                to.y, anim, p.health
            );
        }
    }
    println!(
        "PROBE mean dist {:.1}, inside {:.1}%, within 10 m {:.1}%, player hurt frames {hits}, health lost {lost:.0}, anim starts {anims:?}, movers {tactics:?}",
        dist_sum / samples as f32,
        100.0 * inside as f32 / samples as f32,
        100.0 * near10 as f32 / samples as f32,
    );
}

/// The Gong of `3_5_bossarena` and a point on it to shoot at.
fn gong(d: &Driver) -> (EntityId, Vec3) {
    let g = d.session().gameplay();
    g.alive_props()
        .find(|p| g.entity_name(p.entity) == Some("Gong"))
        .map(|p| (p.entity, p.position + Vec3::Y * 3.0))
        .expect("the gong")
}

/// Shoot at the gong until it is struck (its `Gong` event comes once more): whether it was.
fn strike_gong(d: &mut Driver, seconds: f32) -> bool {
    let count = |d: &Driver| d.events.iter().filter(|(_, e)| e == "Gong@Gong").count();
    let before = count(d);
    let end = d.time() + seconds;
    while count(d) == before && d.time() < end && d.playing().is_some() {
        let at = gong(d).1;
        d.playing_mut().session.look_at(at);
        d.set_firing(true);
        if let Some(w) = d.playing_mut().weapons.as_mut() {
            w.ammo_mut().add(AmmoKind::Bullets, 5);
        }
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    count(d) > before
}

fn boss_state(d: &Driver, id: EntityId) -> (u16, Option<String>) {
    let p = d.session().gameplay().puppet(id).expect("the boss");
    (
        p.blackboard.state,
        p.actions.animation().map(str::to_string),
    )
}

/// T09-020c: the Prince Chan fight (`3_5_bossarena`). The gong slides out of the temple and
/// takes 5000 of the boss's 50,000 points each time it is struck; under half the boss leaves
/// its balcony, comes down to the arena in its `Agressive` state and swings at the player; the
/// last of it is struck away with the gong and `4_1` loads. The drive sets the boss's health
/// between the parts (the whole fight is ten strikes of the gong, half a minute each).
#[test]
fn prince_chan_is_fought_and_won() {
    let Some(mut d) = Driver::start("3_5_bossarena") else {
        return;
    };
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, balcony, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 50_000.0, "the parameter file's health");
    assert_eq!(
        d.session().gameplay().boss_bar().expect("a health bar").1,
        1.0
    );
    assert_eq!(boss_state(&d, id).0, 0, "it starts in its Default state");
    let rest = gong(&d).1;

    // Part one: the gong comes out over the boss's head; striking it hurts him.
    d.arm();
    assert!(
        d.run_until(10.0, |d| gong(d).1.z > rest.z + 50.0),
        "the gong never came out"
    );
    assert!(strike_gong(&mut d, 30.0), "the gong was never struck");
    report(&d, "gong struck");
    assert!(d.seen("GongDamage@LeggedCharacter001"));
    let after = boss(&d).expect("a boss").2;
    assert!(
        (40_000.0..=45_000.0).contains(&after),
        "a strike takes 5000: {after}"
    );
    let gong_clip = |d: &Driver| {
        d.session()
            .gameplay()
            .macro_animations(id)
            .iter()
            .any(|a| a.clip.eq_ignore_ascii_case("Gong"))
    };
    assert!(d.run_until(2.0, gong_clip), "he does not cover his ears");
    assert!(
        d.run_until(30.0, |d| d.seen("Closed@Gong")),
        "the gong never went back"
    );

    // Part two: under half he comes down and fights.
    hurt_to(&mut d, 24_000.0);
    let agressive = d.run_until(60.0, |d| boss_state(d, id).0 == 1);
    report(&d, "agressive");
    assert!(agressive, "he never turned Agressive");
    let down = boss(&d).expect("a boss").1;
    assert!(
        down.y < balcony.y - 40.0,
        "he is not down in the arena: {down:?}"
    );
    let swung = d.run_until(90.0, |d| {
        boss_state(d, id)
            .1
            .is_some_and(|a| a.ends_with("_Hand_Sweep"))
    });
    report(&d, "swing");
    assert!(swung, "he never swung at the player");

    // The end: the gong still hurts him.
    hurt_to(&mut d, 3_000.0);
    let mut struck = false;
    while !struck && d.time() < 900.0 && boss(&d).is_some_and(|b| b.3) {
        struck = strike_gong(&mut d, 60.0);
    }
    report(&d, "killed");
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(d.session().gameplay().boss_bar().is_none());
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    // The world that loaded is the one whose exit leads on to `4_2`: the wasteland, `4_1`.
    let exits: Vec<_> = playing
        .session
        .gameplay()
        .player_starts()
        .iter()
        .filter_map(|s| s.next_level.clone())
        .collect();
    assert!(
        exits
            .iter()
            .any(|n| n.to_ascii_lowercase().contains("4_2_")),
        "not 4_1 but {} with exits {exits:?}",
        playing.name
    );
}

/// T09-020c: in his `Agressive` state Prince Chan sweeps away the houses in his way (the arena
/// script's `ExecuteAIMoment`, whose clips carry his melee blasts). The boss is put by a house
/// with the player beyond it.
#[test]
fn prince_chan_sweeps_the_houses_in_his_way() {
    let Some(mut d) = Driver::start("3_5_bossarena") else {
        return;
    };
    assert!(d.run_until(5.0, |d| boss(d).is_some()), "no boss");
    let id = boss(&d).expect("a boss").0;
    hurt_to(&mut d, 24_000.0);
    assert!(
        d.run_until(60.0, |d| boss_state(d, id).0 == 1),
        "never Agressive"
    );
    let (house, at) = {
        let g = d.session().gameplay();
        g.static_breakables()
            .find(|s| g.entity_name(s.entity) == Some("House_18"))
            .map(|s| (s.entity, s.bounds().center()))
            .expect("a house of the script's obstacles")
    };
    let ground = boss(&d).expect("a boss").1.y;
    let away = (Vec3::new(0.0, at.y, -40.0) - at).normalize();
    let foot = Vec3::new(at.x, ground, at.z);
    d.playing_mut()
        .session
        .gameplay_mut()
        .puppet_mut(id)
        .expect("the boss")
        .position = foot + away * 22.0;
    d.teleport(foot - away * 15.0);
    let swept = d.run_until(20.0, |d| {
        boss_state(d, id)
            .1
            .is_some_and(|a| a.ends_with("_Hand_Sweep"))
    });
    assert!(swept, "no sweep");
    let broken = d.run_until(20.0, |d| {
        d.session()
            .gameplay()
            .static_breakable(house)
            .is_some_and(|s| s.phase() > 0)
    });
    assert!(broken, "the house stands");
}

/// The health of a diamond hand of `4_4_bossarena`.
fn hand_health(d: &Driver, hand: EntityId) -> i32 {
    let g = d.session().gameplay();
    g.diamond_hand(hand).expect("a diamond hand").health()
}

/// Shoot at a diamond hand with the minigun until it is hurt.
fn shoot_hand(d: &mut Driver, hand: EntityId, seconds: f32) -> bool {
    let at = d
        .session()
        .gameplay()
        .diamond_hand(hand)
        .expect("a hand")
        .centre;
    let end = d.time() + seconds;
    while hand_health(d, hand) == 500 && d.time() < end && d.playing().is_some() {
        d.playing_mut().session.look_at(at);
        d.set_firing(true);
        if let Some(w) = d.playing_mut().weapons.as_mut() {
            w.ammo_mut().add(AmmoKind::Bullets, 5);
        }
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    hand_health(d, hand) < 500
}

/// Shoot a diamond hand all the way open, as the player's bullets would.
fn open_hand(d: &mut Driver, hand: EntityId) {
    use ss2_game::projectile::{DamageHit, DamageType, TargetId};
    let gameplay = d.playing_mut().session.gameplay_mut();
    let wanted = TargetId(hand.to_u64() + 1);
    let mut targets = gameplay.damage_targets_mut();
    let target = targets
        .iter_mut()
        .find(|t| t.target_id() == wanted)
        .expect("the hand is a damage target");
    target.receive_damage(DamageHit {
        impulse: None,
        amount: 500.0,
        damage_type: DamageType::Piercing,
        dealer: ss2_game::play::PLAYER_TARGET,
        direction: Vec3::Y,
        point: Vec3::ZERO,
    });
}

/// T09-020d: the Kleerofski fight (`4_4_bossarena`). Hurt to 80 % he flies up to the diamond
/// over the arena and heals there; shooting the diamond hands open joins them with a beam, and
/// when the circle closes the diamond goes, the boss turns `Agressive` and can be killed; six
/// seconds after his death the next level loads. The drive sets the boss's health and opens the
/// hands past the first (fourteen hands of 500 points each).
#[test]
fn kleerofski_is_fought_and_won() {
    let Some(mut d) = Driver::start("4_4_bossarena") else {
        return;
    };
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, _, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 5_000.0, "the parameter file's health");
    assert_eq!(
        d.session().gameplay().boss_bar().expect("a health bar").1,
        1.0
    );
    let hands: Vec<EntityId> = d
        .session()
        .gameplay()
        .diamond_hands()
        .map(|h| h.entity)
        .collect();
    assert_eq!(hands.len(), 14, "the arena's diamond hands");
    d.wait(2.0);

    // Hurt under 80 % he flies to the diamond and recharges.
    hurt_to(&mut d, 3_500.0);
    assert!(
        d.run_until(20.0, |d| d.seen("HealingStarted@SP_Kleerofski")),
        "he never started healing"
    );
    let up = boss(&d).expect("a boss").1;
    report(&d, "healing");
    assert!(up.y > 35.0, "he heals up at the diamond: {up:?}");
    assert!(
        d.run_until(15.0, |d| d.seen("RechargingOver@SP_Kleerofski")),
        "the recharge never ended"
    );
    assert_eq!(boss(&d).expect("a boss").2, 5_000.0);
    // T09-265: and he can be hurt again. `VulnerabilityControl`'s `Main` loop makes him so; it
    // stopped while its `Invulnerable` handler counted the same `i` when the two threads shared
    // their variables.
    assert!(
        d.run_until(5.0, |d| !invulnerable(d)),
        "he stays invulnerable after the recharge"
    );

    // The hands take the player's bullets.
    d.arm();
    let first = hands[0];
    assert!(shoot_hand(&mut d, first, 20.0), "a hand took no bullets");

    // All hands open: the beam goes round and the circle closes.
    // The arena's own script closes a hand now and then (`ClosingCandidate`, the first hand and
    // a random one the beam has reached: `SetHealthRatio(100)`, which the hand's next hit clamps
    // back to a closed 500), so the drive keeps every hand it has opened shot open (T09-630).
    let mut closed = false;
    for _ in 0..(60.0 / DT.as_secs_f32()) as u32 {
        if d.frames % 30 == 0 {
            for &hand in &hands {
                if hand_health(&d, hand) > 0 {
                    open_hand(&mut d, hand);
                }
            }
        }
        if !d.frame() {
            break;
        }
        if d.seen("CircleClosed@LastDiamond") {
            closed = true;
            break;
        }
    }
    assert!(closed, "the circle never closed");
    report(&d, "circle closed");
    let agressive = d.run_until(10.0, |d| boss_state(d, id).0 != 0);
    assert!(agressive, "he never turned Agressive");
    assert!(d.session().gameplay().diamond_hands().all(|h| h.disabled()));

    // The end: he can be killed, and the next level loads.
    hurt_to(&mut d, 1.0);
    d.arm();
    let end = d.time() + 60.0;
    while d.time() < end && boss(&d).is_some_and(|b| b.3) {
        let at = boss(&d).expect("a boss").1 + Vec3::new(0.0, 3.0, 0.0);
        d.playing_mut().session.look_at(at);
        d.set_firing(true);
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    report(&d, "killed");
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    println!("next: {} ({})", playing.level_id, playing.name);
    assert!(
        playing.level_id.to_ascii_lowercase().contains("5_1_"),
        "not 5_1 but {} ({})",
        playing.level_id,
        playing.name
    );
}

/// The crossbow turret of `5_7_bossarena` and the arrows lying about for it.
fn crossbow(d: &Driver) -> (EntityId, Vec3, Vec<Vec3>) {
    let g = d.session().gameplay();
    let turret = g
        .alive_puppets()
        .find(|p| {
            p.params_path
                .as_deref()
                .is_some_and(|s| s.ends_with("Turret_CrossBow.ep"))
        })
        .map(|p| (p.entity, p.position))
        .expect("the crossbow turret");
    let arrows = g
        .alive_items()
        .filter(|i| {
            i.model_path
                .as_deref()
                .is_some_and(|m| m.ends_with("CrossBow_Item.mdl"))
        })
        .map(|i| i.position)
        .collect();
    (turret.0, turret.1, arrows)
}

/// T09-020e: the Dragon fight (`5_7_bossarena`). The Dragon flies at the player and breathes
/// fire; the arrows the player picks up are counted by the arena's scripts and become the
/// crossbow turret's shots when he sits in it, and they come back; an arrow takes 5000 of the
/// boss's 50,000; the arrow on the crossbow is put away when it is shot and the next is drawn.
/// The drive picks up all eight arrows and sets the boss's health so that two hits kill it; when
/// it dies the next level loads.
#[test]
fn dragon_is_fought_and_won() {
    let Some(mut d) = Driver::start("5_7_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, _, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 50_000.0, "the parameter file's health");
    assert_eq!(
        d.session().gameplay().boss_bar().expect("a health bar").1,
        1.0
    );
    // The turret and the arrows come from their spawners.
    d.wait(1.0);
    let (turret, at, arrows) = crossbow(&d);
    assert_eq!(arrows.len(), 8, "eight arrows lie about");
    let start = d.session().feet();
    let me = ss2_game::entities::player_entity_id(0);
    for (n, arrow) in arrows.iter().enumerate() {
        d.teleport(*arrow);
        let picked = d.run_until(2.0, |d| {
            d.session().gameplay().custom_data(me) == n as i64 + 1
        });
        assert!(picked, "arrow {n} was not counted");
    }

    // Away from where they lay: the Dragon flies about and breathes fire, and the arrows come
    // back (each spawner respawns by group, and its group is one arrow).
    d.teleport(start);
    let breathed = std::cell::Cell::new(false);
    let back = d.run_until(60.0, |d| {
        breathed.set(
            breathed.get()
                || d.session()
                    .gameplay()
                    .puppet(id)
                    .and_then(|p| p.actions.animation())
                    == Some("FireBreath"),
        );
        breathed.get() && crossbow(d).2.len() == 8
    });
    report(&d, "arrows back");
    assert!(breathed.get(), "it never breathed fire");
    assert!(back, "the arrows did not come back");

    // Into the turret: the arrows are its shots, and one is drawn on the crossbow.
    d.teleport(at + Vec3::new(2.0, 0.0, 0.0));
    d.wait(0.2);
    assert!(d.playing_mut().session.enter_ride(turret, 0), "no seat");
    let loaded = d.run_until(2.0, |d| {
        let g = d.session().gameplay();
        g.ride_ammo(turret, 0) == Some(8) && !g.held_tools(turret).is_empty()
    });
    assert!(loaded, "the turret did not take the arrows");
    assert_eq!(d.session().gameplay().custom_data(me), 0);
    // T09-266: the Dragon makes its passes at the turret's rider and its breath hurts him (the
    // seat lets its rider be hurt). A pass that began a few metres from him used to hang over
    // his head, never breathing (`air_pass`'s own test; here the pass starts elsewhere).
    let whole = d.session().health() + d.session().armor();
    assert!(
        d.run_until(40.0, |d| d.session().health() + d.session().armor() < whole),
        "the rider was never hurt"
    );
    d.refill_to_the_most();

    // Shoot at it when it is near, until two arrows have hit.
    hurt_to(&mut d, 9_000.0);
    let (mut first_hit, mut stored, mut redrawn) = (None, false, false);
    let end = d.time() + 120.0;
    while d.time() < end && boss(&d).is_some_and(|b| b.3) && d.playing().is_some() {
        let g = d.session().gameplay();
        let (boss_at, aim, now) = {
            let p = g.puppet(id).expect("the boss");
            (p.position, p.aim_point(), p.health)
        };
        if first_hit.is_none() && now < 9_000.0 {
            first_hit = Some(now);
        }
        let held = !g.held_tools(turret).is_empty();
        redrawn |= stored && held;
        stored |= !held;
        let near = boss_at.distance(d.session().feet()) < 80.0;
        let left = g.ride_ammo(turret, 0).unwrap_or(0);
        if left == 0 {
            break;
        }
        d.playing_mut().session.look_at(aim);
        d.set_firing(near);
        d.frame();
    }
    d.set_firing(false);
    report(&d, "arrows shot");
    assert!(
        d.seen("ArrowFired@?"),
        "the crossbow's clip sent no ArrowFired"
    );
    assert!(
        stored && redrawn,
        "the arrow on the crossbow was not put away and drawn again"
    );
    assert_eq!(first_hit, Some(4_000.0), "an arrow takes 5000");
    assert!(d.seen("Damaged@LeggedCharacter001"));
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(d.session().gameplay().boss_bar().is_none());
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    let exits: Vec<_> = playing
        .session
        .gameplay()
        .player_starts()
        .iter()
        .filter_map(|s| s.next_level.clone())
        .collect();
    println!("loaded {} with exits {exits:?}", playing.name);
    assert!(
        exits
            .iter()
            .any(|n| n.to_ascii_lowercase().contains("6_2_")),
        "not 6_1 but {} with exits {exits:?}",
        playing.name
    );
}

/// The index of the boss's behaviour state `name`.
fn state_named(d: &Driver, id: EntityId, name: &str) -> u16 {
    let p = d.session().gameplay().puppet(id).expect("the boss");
    let def = &p.brain.as_ref().expect("a brain").def;
    def.state_index(name)
        .and_then(|i| u16::try_from(i).ok())
        .unwrap_or_else(|| panic!("no state {name}"))
}

/// The player's helicopter of `6_5_bossarena` (the newest one, a death makes another).
fn helicopter(d: &Driver) -> Option<EntityId> {
    d.session()
        .gameplay()
        .alive_puppets()
        .filter(|p| {
            p.params_path
                .as_deref()
                .is_some_and(|p| p.contains("PlayerHelicopter"))
        })
        .map(|p| p.entity)
        .max_by_key(|e| e.to_u64())
}

/// Fire the ride's primary (the helicopter's rockets) at the boss for `seconds`, keeping the
/// rockets coming; whether the boss lost health.
fn rocket_the_boss(d: &mut Driver, heli: EntityId, seconds: f32) -> bool {
    let (id, _, before, _) = boss(d).expect("a boss");
    let end = d.time() + seconds;
    while d.time() < end && boss(d).is_some_and(|b| b.3 && b.2 >= before) {
        let aim = d
            .session()
            .gameplay()
            .puppet(id)
            .expect("the boss")
            .aim_point();
        d.playing_mut().session.look_at(aim);
        if let Some(ride) = d.playing_mut().session.gameplay_mut().puppet_mut(heli) {
            ride.script.ammo[0] = Some(6);
        }
        // One press a shot: the fire key starts the rockets' series.
        d.set_firing(!d.firing);
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    boss(d).is_some_and(|b| b.2 < before) || boss(d).is_none_or(|b| !b.3)
}

/// Run until `event` is seen, keeping the player (on foot) out of the reach of the boss `id`: a spot
/// some 130 units from it with ground and a clear line, whenever he is nearer than 90.
#[track_caller]
fn expect_clear(d: &mut Driver, event: &str, seconds: f32) {
    let end = d.time() + seconds;
    let mut attempt = 0u32;
    while !d.seen(event) && d.time() < end && d.playing().is_some() {
        let feet = d.session().feet();
        let at = boss(d).map(|b| b.1);
        if let Some(at) = at.filter(|at| at.distance(feet) < 90.0 && d.session().riding().is_none())
        {
            let spot = |n: u32| {
                let angle = n as f32 * 0.7;
                at + Vec3::new(angle.cos() * 130.0, 1.0, angle.sin() * 130.0)
            };
            if let Some(n) = (attempt..attempt + 40).find(|&n| d.can_shoot_from(spot(n), at)) {
                d.teleport(spot(n));
                attempt = n + 1;
            }
        }
        d.frame();
    }
    d.expect(event, 0.0);
}

/// T09-020f: the Transformer (`6_5_bossarena`). Invulnerable, he walks his tactic markers through
/// the town (eight chapters), smashing the walls in his way (`WallHit` of his `Melee` clip) and
/// turning `Outside` at chapter 6 (his blasts kill a player who stands in his way: the chapter
/// then boots again and teleports him to its marker, so the walk goes on). At
/// chapter 8 the player's helicopter is spawned; at chapter 9 he stands `Static` and can be hurt,
/// and under 80 % (or after 30 s) he turns `Flying`, takes off on his waiting tactic and fights
/// from the air. Six seconds after his death the next level loads. The drive sits the player in
/// the helicopter, keeps it alive and its rockets coming, and sets the boss's health between the
/// parts (100,000 points is twenty rockets of 5,000).
#[test]
fn transformer_is_fought_and_won() {
    let Some(mut d) = Driver::start("6_5_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, _, health, _) = boss(&d).expect("a boss");
    assert_eq!(health, 100_000.0, "the parameter file's health");
    assert_eq!(
        d.session().gameplay().boss_bar().expect("a health bar").1,
        1.0
    );
    assert!(
        d.session()
            .gameplay()
            .puppet(id)
            .expect("the boss")
            .invulnerable
    );

    // The walk through the town: his tactics lead him from chapter to chapter. A chapter that
    // boots again puts the player back at its start, which is where the boss's smash lands
    // (every swing is a blast of 10,000): a player who stays there dies at each round and the
    // walk starts again, so the drive steps aside as a player would (T09-630).
    expect_clear(&mut d, "WallHit@LeggedCharacter001", 120.0);
    let outside = state_named(&d, id, "Outside");
    for chapter in ["Chapter006", "Chapter007", "Chapter008"] {
        expect_clear(&mut d, &format!("Started@{chapter}"), 120.0);
        report(&d, chapter);
    }
    assert_eq!(boss_state(&d, id).0, outside, "Outside from chapter 6 on");

    // The helicopter: the player sits in it, and the boss stands Static and can be hurt.
    assert!(
        d.run_until(10.0, |d| helicopter(d).is_some()),
        "no helicopter spawned"
    );
    let heli = helicopter(&d).expect("a helicopter");
    assert!(d.playing_mut().session.enter_ride(heli, 0), "not seated");
    assert_eq!(
        d.session().gameplay().ride_ammo(heli, 0),
        Some(6),
        "macSetPrimaryAmmo(6)"
    );
    d.expect("Started@Chapter009", 120.0);
    let static_state = state_named(&d, id, "Static");
    assert!(
        d.run_until(5.0, |d| boss_state(d, id).0 == static_state),
        "never Static"
    );
    assert!(
        !d.session()
            .gameplay()
            .puppet(id)
            .expect("the boss")
            .invulnerable
    );
    report(&d, "static");
    d.playing_mut()
        .session
        .gameplay_mut()
        .puppet_mut(heli)
        .expect("the helicopter")
        .health = 1.0e9;
    assert!(rocket_the_boss(&mut d, heli, 20.0), "the rockets missed");
    report(&d, "rocketed");

    // Under 80 % he takes off.
    hurt_to(&mut d, 79_000.0);
    let flying = state_named(&d, id, "Flying");
    assert!(
        d.run_until(15.0, |d| boss_state(d, id).0 == flying),
        "never Flying"
    );
    let flies = d.run_until(20.0, |d| {
        boss(d).is_some_and(|b| b.1.y > 30.0)
            && d.session()
                .gameplay()
                .puppet(id)
                .expect("the boss")
                .abilities()
                & ss2_game::motion::MA_FLY
                != 0
    });
    report(&d, "flying");
    assert!(flies, "he never took off");

    // The end: the last of him is rocketed away, and the next level loads.
    hurt_to(&mut d, 1_000.0);
    assert!(
        rocket_the_boss(&mut d, heli, 30.0),
        "the rockets missed him in the air"
    );
    assert!(
        d.run_until(10.0, |d| !boss(d).is_some_and(|b| b.3)),
        "the boss did not die"
    );
    report(&d, "killed");
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    println!("next: {} ({})", playing.level_id, playing.name);
    assert!(
        playing.level_id.to_ascii_lowercase().contains("7_1"),
        "not 7_1 but {} ({})",
        playing.level_id,
        playing.name
    );
}

/// T09-631: a player who dies in the Transformer's walk (`6_5_bossarena`, standing where he was born) comes back at the
/// start of the chapter now current, which is the original's rule (`GotoCurrentChapter` puts him at the chapter's own
/// placement; there is no checkpoint nearer to the boss). The data keeps that start well ahead of the boss, whom the
/// chapter's reboot teleports back to its own marker: he is out of the reach of his blasts (50 m) and has some ten
/// seconds to walk on before the boss is on him again.
#[test]
fn a_player_who_dies_in_the_transformers_walk_starts_ahead_of_him() {
    let Some(mut d) = Driver::start("6_5_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    assert!(
        d.run_until(60.0, |d| d.session().deaths() > 0),
        "the boss never reached the player who stood still"
    );
    let place = d
        .session()
        .gameplay()
        .current_chapter_placement()
        .expect("the chapter's placement");
    let feet = d.session().feet();
    assert!(
        feet.distance(place.position) < 1.0,
        "born at the chapter's start: {feet:?} against {:?}",
        place.position
    );
    let (_, boss_at, health, alive) = boss(&d).expect("a boss");
    assert!(alive && health == 100_000.0);
    assert!(
        boss_at.distance(feet) > 60.0,
        "the boss is on top of the new player: {boss_at:?} against {feet:?}"
    );
}

/// Shoot the diamond hand `hand` open from where it can be hit, with the player's own minigun, until its health is gone
/// or the circle has closed: whether the hand is open.
fn shoot_hand_open(d: &mut Driver, hand: EntityId, ground: f32, seconds: f32) -> bool {
    let at = d
        .session()
        .gameplay()
        .diamond_hand(hand)
        .expect("a hand")
        .centre;
    let spot = |n: u32| {
        let angle = n as f32 * 0.9;
        let distance = 20.0 + (n % 5) as f32 * 8.0;
        Vec3::new(
            at.x + angle.cos() * distance,
            ground,
            at.z + angle.sin() * distance,
        )
    };
    if let Some(n) = (0..120).find(|&n| d.can_shoot_from(spot(n), at)) {
        d.teleport(spot(n));
    }
    let end = d.time() + seconds;
    while hand_health(d, hand) > 0
        && d.time() < end
        && d.playing().is_some()
        && !d.seen("CircleClosed@LastDiamond")
    {
        d.playing_mut().session.look_at(at);
        d.set_firing(true);
        if let Some(w) = d.playing_mut().weapons.as_mut() {
            w.ammo_mut().add(AmmoKind::Bullets, 5);
        }
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    hand_health(d, hand) == 0
}

/// T09-631: the Kleerofski fight (`4_4_bossarena`) played the way a player does it: after the first recharge the
/// diamond hands are shot open one by one with the minigun (the script closes a hand again now and then, so the rounds
/// go on) until the circle closes in time, and then he is shot dead from his full health. The drive only puts the player
/// where each hand can be hit and hurts the boss once, to bring on the first recharge.
#[test]
fn kleerofski_is_beaten_with_real_bullets_at_the_hands() {
    let Some(mut d) = Driver::start("4_4_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    assert!(
        d.run_until(5.0, |d| boss(d).is_some()),
        "no boss registered"
    );
    let (id, ..) = boss(&d).expect("a boss");
    let hands: Vec<EntityId> = d
        .session()
        .gameplay()
        .diamond_hands()
        .map(|h| h.entity)
        .collect();
    assert_eq!(hands.len(), 14, "the arena's diamond hands");
    let ground = d.session().feet().y + 0.5;
    d.wait(2.0);
    hurt_to(&mut d, 3_500.0);
    assert!(
        d.run_until(20.0, |d| d.seen("HealingStarted@SP_Kleerofski")),
        "he never started healing"
    );
    assert!(
        d.run_until(15.0, |d| d.seen("RechargingOver@SP_Kleerofski")),
        "the recharge never ended"
    );
    assert!(
        d.run_until(5.0, |d| !invulnerable(d)),
        "he stays invulnerable after the recharge"
    );

    // Round after round: every hand that is not open is shot open, until the circle closes.
    d.arm();
    let started = d.time();
    let mut rounds = 0;
    while !d.seen("CircleClosed@LastDiamond") && d.time() < started + 600.0 && d.playing().is_some()
    {
        rounds += 1;
        for &hand in &hands {
            if d.seen("CircleClosed@LastDiamond") {
                break;
            }
            if hand_health(&d, hand) > 0 {
                shoot_hand_open(&mut d, hand, ground, 20.0);
            }
        }
        // The beam goes round the open hands before the circle closes.
        d.wait(2.0);
        println!(
            "round {rounds}: t {:.0} open hands {}",
            d.time() - started,
            hands.iter().filter(|&&h| hand_health(&d, h) == 0).count()
        );
    }
    println!(
        "circle closed {} after {:.0} s and {rounds} rounds",
        d.seen("CircleClosed@LastDiamond"),
        d.time() - started
    );
    assert!(
        d.seen("CircleClosed@LastDiamond"),
        "the circle was never closed by bullets"
    );
    assert!(
        d.run_until(10.0, |d| boss_state(d, id).0 != 0),
        "he never turned Agressive"
    );

    // Then he is shot dead from his full health, and the next level loads.
    assert_eq!(boss(&d).expect("a boss").2, 5_000.0);
    assert!(d.kill(id, 240.0), "he was not shot dead");
    report(&d, "killed");
    assert!(!boss(&d).is_some_and(|b| b.3), "the boss did not die");
    assert!(
        d.run_until(15.0, |d| d.playing().is_none()),
        "the level never changed"
    );
    d.until_loaded();
    let playing = d.playing().expect("playing");
    assert!(
        playing.level_id.to_ascii_lowercase().contains("5_1_"),
        "not 5_1 but {} ({})",
        playing.level_id,
        playing.name
    );
}

/// T09-262: the five machine guns of Kwongo's arena are manned with the use key, shoot with the
/// fire key and are left with the use key again.
#[test]
#[ignore = "drives the arena for over 20 s"]
fn kwongo_s_machine_guns_are_manned_with_the_use_key() {
    let Some(mut d) = Driver::start("1_8_bossarena") else {
        return;
    };
    d.refill_to_the_most();
    d.wait(1.0);
    let guns: Vec<(EntityId, Vec3)> = d
        .session()
        .gameplay()
        .alive_puppets()
        .filter(|p| {
            p.params_path
                .as_deref()
                .is_some_and(|s| s.ends_with("Kwongo_MachineGun.ep"))
        })
        .map(|p| (p.entity, p.position))
        .collect();
    assert_eq!(guns.len(), 5);
    let key = d.use_key();
    for (gun, at) in guns {
        d.teleport(at + Vec3::new(0.0, 0.5, -2.5));
        d.wait(0.5);
        d.playing_mut().session.look_at(at + Vec3::Y);
        d.key(key, true);
        d.frame();
        d.key(key, false);
        d.wait(3.0);
        assert_eq!(d.session().riding(), Some(gun), "not in the gun at {at}");
        let target = d.session().camera().position + Vec3::new(0.0, 10.0, 100.0);
        d.playing_mut().session.look_at(target);
        d.set_firing(true);
        let (mut shots, end) = (0, d.time() + 2.0);
        while d.time() < end && d.frame() {
            shots += usize::from(
                d.session()
                    .gameplay()
                    .macro_animations(gun)
                    .iter()
                    .any(|a| a.clip == "Fire"),
            );
        }
        d.set_firing(false);
        assert!(shots > 0, "the gun at {at} never fired");
        d.key(key, true);
        d.frame();
        d.key(key, false);
        assert!(
            d.run_until(5.0, |d| d.session().riding().is_none()),
            "stuck in the gun at {at}"
        );
    }
}
