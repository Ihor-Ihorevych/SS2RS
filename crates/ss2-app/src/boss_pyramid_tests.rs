//! T09-020g: the last boss, the Pyramid of `7_7_mental`, driven through the app with the
//! player's data from the level's boss chapter.

use super::*;
use ss2_game::hull::part_id;

/// The Pyramid: id, place, health, whether it lives.
fn pyramid(d: &Driver) -> Option<(EntityId, Vec3, f32, bool)> {
    let g = d.session().gameplay();
    let id = g
        .named_entities()
        .find(|(_, n)| *n == "Pyramid")
        .map(|(id, _)| id)?;
    g.puppet(id).map(|p| (id, p.position, p.health, p.alive))
}

/// Where the centre of the Pyramid's part `part` is in the world now.
fn part_point(d: &Driver, id: EntityId, part: &str) -> Vec3 {
    let p = d.session().gameplay().puppet(id).expect("the Pyramid");
    let mut centre = p
        .solids
        .iter()
        .find(|s| s.part == part_id(part))
        .unwrap_or_else(|| panic!("no hull of part {part}"))
        .centre;
    // Where the face's clip has put it.
    if let Some(m) = p.moved_parts.iter().find(|m| m.part == part_id(part)) {
        centre = m.moved.transform_point3(centre);
    }
    let (_, rotation, _) = p.model_transform.to_scale_rotation_translation();
    p.position + rotation * (centre * p.puppet_stretch())
}

/// A bullet of `amount` from the player at `point` on the Pyramid; its health after (0 once it
/// is gone).
fn hit(d: &mut Driver, id: EntityId, point: Vec3, amount: f32) -> f32 {
    use ss2_game::projectile::{DamageHit, DamageType, TargetId};
    let gameplay = d.playing_mut().session.gameplay_mut();
    let wanted = TargetId(id.to_u64() + 1);
    let mut targets = gameplay.damage_targets_mut();
    let target = targets
        .iter_mut()
        .find(|t| t.target_id() == wanted)
        .expect("the Pyramid is a damage target");
    target.receive_damage(DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Piercing,
        dealer: ss2_game::play::PLAYER_TARGET,
        direction: Vec3::Z,
        point,
    });
    drop(targets);
    pyramid(d).map_or(0.0, |p| p.2)
}

/// Where a shot from the fighter at `aim` first meets the Pyramid: a shot ends on the first hull
/// it runs into, so it never reaches a point inside the body.
fn shot_at(d: &Driver, id: EntityId, aim: Vec3) -> Vec3 {
    let p = d.session().gameplay().puppet(id).expect("the Pyramid");
    let from = d.session().feet();
    (0..=4000)
        .map(|i| from.lerp(aim, i as f32 / 4000.0))
        .find(|at| p.part_at(*at).is_some())
        .expect("the shot meets the Pyramid")
}

fn emotion(d: &Driver, id: EntityId) -> u32 {
    let p = d.session().gameplay().puppet(id).expect("the Pyramid");
    p.actions.status.emotion
}

/// T09-020g: the Pyramid fight (`7_7_mental`) from its chapter. The player is put in a fighter
/// (`PlayerBorn`), the boss registers with its bar, its face turns frightened and its doors open
/// on the crystal, which takes the bullets; with the doors shut the armour takes none. Killed,
/// it brings the end of the campaign. The drive sets the boss's health down.
#[test]
fn pyramid_is_fought_and_won() {
    let Some(mut d) = Driver::start_at("7_7_mental", Some("Boss_Fight_Chapter")) else {
        return;
    };
    assert!(
        d.run_until(15.0, |d| d.session().gameplay().boss().is_some()),
        "no boss registered"
    );
    let (id, _, health, _) = pyramid(&d).expect("the Pyramid");
    assert_eq!(d.session().gameplay().boss().map(|b| b.0), Some(id));
    assert_eq!(health, 1_000_000.0, "the parameter file's health");
    let bar = d.session().gameplay().boss_bar().expect("a health bar");
    assert_eq!(bar.1, 1.0);
    // T09-631: the bar has a name after all: the one the arena script registers the boss with, a tagged text that
    // the string table translates (the character's own file stores none).
    assert!(
        bar.0.contains("MENTAL INSTITUTION"),
        "the script's name for the bar: {:?}",
        bar.0
    );
    assert!(
        d.run_until(5.0, |d| d.session().riding().is_some()),
        "the player was not put in a fighter"
    );

    // Frightened (emotion 0) it opens its doors, and the crystal behind them takes bullets.
    assert!(
        d.run_until(10.0, |d| emotion(d, id) == 0),
        "its face never turned frightened"
    );
    let moved: Vec<u64> = d
        .session()
        .gameplay()
        .puppet(id)
        .expect("p")
        .moved_parts
        .iter()
        .map(|m| m.part)
        .collect();
    assert!(
        moved.contains(&part_id("Door_Left")) && moved.contains(&part_id("Door_Right")),
        "the doors did not open: {moved:?}"
    );
    let crystal = part_point(&d, id, "Crystal");
    let before = pyramid(&d).expect("the Pyramid").2;
    assert!(
        hit(&mut d, id, crystal, 1_000.0) < before,
        "the crystal took nothing"
    );

    // Back to normal the doors shut, and a door (armour of its own) takes nothing.
    assert!(
        d.run_until(25.0, |d| emotion(d, id) == 1),
        "its face never turned back to normal"
    );
    d.wait(0.5);
    assert!(
        d.session()
            .gameplay()
            .puppet(id)
            .expect("p")
            .moved_parts
            .is_empty()
    );
    let door = part_point(&d, id, "Door_Left");
    let before = pyramid(&d).expect("the Pyramid").2;
    assert_eq!(
        hit(&mut d, id, door, 1_000.0),
        before,
        "a shut door took damage"
    );
    let crystal = shot_at(&d, id, part_point(&d, id, "Crystal"));
    assert_eq!(
        hit(&mut d, id, crystal, 1_000.0),
        before,
        "the shut crystal took damage"
    );

    // Killed through the open doors, the bar goes and the scripts end the campaign: "THE END"
    // in the app.
    {
        let p = d
            .playing_mut()
            .session
            .gameplay_mut()
            .puppet_mut(id)
            .expect("p");
        p.health = 1.0;
    }
    assert!(
        d.run_until(10.0, |d| emotion(d, id) == 0),
        "its face never turned frightened again"
    );
    d.wait(0.5);
    let crystal = part_point(&d, id, "Crystal");
    assert!(hit(&mut d, id, crystal, 1_000.0) <= 0.0);
    assert!(
        d.run_until(5.0, |d| !pyramid(d).is_some_and(|p| p.3)),
        "the Pyramid did not die"
    );
    assert!(
        d.run_until(3.0, |d| d.session().gameplay().boss_bar().is_none()),
        "the health bar stayed"
    );
    assert!(
        d.run_until(15.0, |d| d.playing().is_some_and(|p| p.the_end > 0.0)),
        "the campaign's end sequence never came"
    );
    println!("the end at {:.1} s", d.time());
}

#[test]
#[ignore = "probe"]
fn pyramid_probe() {
    let Some(mut d) = Driver::start_at("7_7_mental", Some("Boss_Fight_Chapter")) else {
        return;
    };
    d.refill_to_the_most();
    let secs: f32 = std::env::var("PY_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60.0);
    let mut printed = 0.0;
    let mut seen = 0;
    {
        let (id, ..) = pyramid(&d).expect("the Pyramid");
        let p = d.session().gameplay().puppet(id).expect("puppet");
        let names = [
            "Pyramid",
            "Door_Left",
            "Door_Right",
            "Door_Up",
            "Hole",
            "Crystal",
        ];
        for s in p.solids.iter() {
            let n = names
                .iter()
                .find(|n| ss2_game::hull::part_id(n) == s.part)
                .unwrap_or(&"?");
            println!(
                "solid {n} kind {} at {:?} size {:?}",
                s.kind, s.centre, s.size
            );
        }
    }
    let shoot = std::env::var("PY_SHOOT").is_ok();
    let mut said_tactic = false;
    let (mut lost, mut ride_min, mut hits) = (0.0f32, f32::MAX, 0u32);
    let mut ended: std::collections::BTreeMap<String, (Vec3, f32)> = Default::default();
    while d.time() < secs && d.frame() {
        // The drive sets the vitals before each frame: what is missing now was taken in this one.
        let missing = 200.0 - d.session().health() + 200.0 - d.session().armor();
        if missing > 0.0 {
            lost += missing;
            hits += 1;
            println!("   t {:.2} player lost {missing}", d.time());
        }
        if std::env::var("PY_LAUNCH").is_ok() {
            let pyr_at = pyramid(&d).map(|p| p.1);
            let now: Vec<(String, Vec3, f32)> = d
                .session()
                .projectiles()
                .views()
                .map(|v| (format!("{:?}", v.id), v.position, v.age))
                .collect();
            for (k, (at, age)) in &ended {
                if !now.iter().any(|n| &n.0 == k) {
                    println!(
                        "   END t {:.2} at {:?} age {:.2} player {:?} pyramid {:?} pyr hp {:?}",
                        d.time(),
                        at,
                        age,
                        d.session().feet(),
                        pyr_at,
                        pyramid(&d).map(|p| p.2)
                    );
                }
            }
            ended = now.into_iter().map(|(k, a, g)| (k, (a, g))).collect();
        }
        if let Some(r) = d
            .session()
            .riding()
            .and_then(|r| d.session().gameplay().puppet(r))
        {
            if r.health < ride_min {
                println!("   t {:.2} ride hp {}", d.time(), r.health);
            }
            ride_min = ride_min.min(r.health);
        }
        if shoot && let Some((id, ..)) = pyramid(&d) {
            let g = d.session().gameplay();
            let p = g.puppet(id).expect("puppet");
            let crystal = p
                .world_from_model()
                .transform_point3(Vec3::new(0.0, 40.0, -28.0));
            d.playing_mut().session.look_at(crystal);
            d.set_firing(true);
        }
        if !said_tactic
            && let Some((id, ..)) = pyramid(&d)
            && let Some(t) = d
                .session()
                .gameplay()
                .puppet(id)
                .and_then(|p| p.patrol.current_tactic)
        {
            said_tactic = true;
            println!("   TACTIC {:?}", d.session().gameplay().tactic(t));
        }
        if d.time() >= printed {
            printed += 2.0;
            let g = d.session().gameplay();
            let p = pyramid(&d).and_then(|(id, ..)| g.puppet(id));
            println!("   player lost {lost} in {hits} frames, ride min {ride_min}");
            println!(
                "t {:5.1} shots {} player {:?} hp {} riding {:?} ridehp {:?} boss {:?} pyr {:?}",
                d.time(),
                d.session().projectiles().views().count(),
                d.session().feet(),
                d.session().health(),
                d.session().riding(),
                d.session().riding().and_then(|r| g.puppet(r)).map(|r| (
                    r.health,
                    r.max_health,
                    r.alive
                )),
                g.boss().map(|b| b.0),
                p.map(|p| (
                    p.position,
                    p.health,
                    p.invulnerable,
                    p.blackboard.state,
                    p.actions.status.emotion,
                    p.moved_parts.len(),
                    p.actions.animation().map(str::to_string),
                    (
                        p.patrol.default_tactic,
                        p.patrol.desired_tactic,
                        p.patrol.current_tactic
                    )
                )),
            );
            if std::env::var("PY_SHOTS").is_ok() {
                for v in d.session().projectiles().views().take(8) {
                    println!(
                        "   shot {:?} at {:?} v {:?} age {:.1}",
                        v.source, v.position, v.velocity, v.age
                    );
                }
            }
            for (t, e) in &d.events[seen..] {
                println!("   {t:5.1} {e}");
            }
            seen = d.events.len();
        }
    }
    println!("{}", d.unsupported());
}

/// T09-631, data-gated, run by hand (`SS2_PYRAMID_MAX` game seconds, default 1500): the Pyramid at full health, shot to
/// death with the player's own fighter guns. The player shoots at the crystal behind the doors, which opens between
/// the phases (the armour takes none), and flies backwards as the Pyramid walks up to him: it kills what it touches.
/// The drive only keeps the player and his fighter alive; with `SS2_PYRAMID_HOLD` (game seconds) it also keeps the
/// Pyramid whole until then, so that the fight goes through its phases (all of them by 345 s).
#[test]
#[ignore = "T09-631: long, run by hand"]
fn the_pyramid_is_shot_dead_at_the_crystal() {
    let Some(mut d) = Driver::start_at("7_7_mental", Some("Boss_Fight_Chapter")) else {
        return;
    };
    let max: f32 = std::env::var("SS2_PYRAMID_MAX")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1500.0);
    assert!(d.run_until(15.0, |d| pyramid(d).is_some()), "no Pyramid");
    let (id, ..) = pyramid(&d).expect("the Pyramid");
    let (mut next_log, mut shown) = (0.0f32, 0usize);
    let mut died = None;
    let hold: f32 = std::env::var("SS2_PYRAMID_HOLD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);
    let (mut back, mut mended, mut least) = (false, 0u32, f32::MAX);
    while d.time() < max && d.playing().is_some() && d.on_level() {
        let g = d.session().gameplay();
        let Some(p) = g.puppet(id).filter(|p| p.alive) else {
            // Gone or dead: the end of the fight (the level moves on a few seconds later).
            died = Some(d.time());
            break;
        };
        let crystal = p
            .world_from_model()
            .transform_point3(Vec3::new(0.0, 40.0, -28.0));
        let pyramid_z = p.position.z;
        let line = (d.time() >= next_log).then(|| {
            format!(
                "t {:.0} pyramid z {pyramid_z:.0} fighter z {:.0} mended {mended} least {least} health {} emotion {} moved parts {} player {} riding {}",
                d.time(),
                d.session().feet().z,
                p.health,
                p.actions.status.emotion,
                p.moved_parts.len(),
                d.session().health(),
                d.session().riding().is_some()
            )
        });
        if let Some(line) = line {
            next_log = d.time() + 10.0;
            d.refill_to_the_most();
            println!("{line}");
            for (t, e) in &d.events[shown..] {
                if e.contains("Phase") || e.contains("Died") || e.ends_with("Picked@Repair01") {
                    println!("   {t:.0} {e}");
                }
            }
            shown = d.events.len();
        }
        // Its base reaches some 205 m ahead of its middle.
        let gap = d.session().feet().z - (pyramid_z + 205.0);
        if back != (gap < if back { 150.0 } else { 60.0 }) {
            back = !back;
            d.key(KeyCode::S, back);
        }
        if let Some(ride) = d.session().riding()
            && let Some(r) = d.playing_mut().session.gameplay_mut().puppet_mut(ride)
        {
            least = least.min(r.health);
            if r.health < r.max_health * 0.5 {
                r.health = r.max_health;
                mended += 1;
            }
        }
        if d.time() < hold
            && let Some(p) = d.playing_mut().session.gameplay_mut().puppet_mut(id)
        {
            p.health = p.health.max(900_000.0);
        }
        d.playing_mut().session.look_at(crystal);
        d.set_firing(true);
        if !d.frame() {
            break;
        }
    }
    d.set_firing(false);
    println!(
        "the Pyramid died at {died:?} (game time {:.0}), Died seen {}",
        d.time(),
        d.seen("Died@Pyramid")
    );
    assert!(died.is_some(), "the Pyramid was not shot dead in {max} s");
    // Held whole past the end of his room to fly back in, the player is run over and starts again.
    assert!(
        hold > 0.0 || !d.seen("OneKilled@FighterSpawner"),
        "the fighter was lost on the way"
    );
    d.key(KeyCode::S, false);
    assert!(
        d.run_until(30.0, |d| d.playing().is_some_and(|p| p.the_end > 0.0)),
        "the campaign's end sequence never came"
    );
    println!(
        "the end at {:.1} s, fighter mended {mended} times",
        d.time()
    );
}
