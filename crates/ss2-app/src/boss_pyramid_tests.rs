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
        amount,
        damage_type: DamageType::Piercing,
        dealer: ss2_game::play::PLAYER_TARGET,
        direction: Vec3::Z,
        point,
    });
    drop(targets);
    pyramid(d).map_or(0.0, |p| p.2)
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
    assert_eq!(
        d.session().gameplay().boss_bar().expect("a health bar").1,
        1.0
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
    let crystal = part_point(&d, id, "Crystal");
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
    while d.time() < secs && d.frame() {
        if shoot && let Some((id, ..)) = pyramid(&d) {
            let g = d.session().gameplay();
            let p = g.puppet(id).expect("puppet");
            let crystal = p
                .world_from_model()
                .transform_point3(Vec3::new(0.0, 40.0, -28.0));
            d.playing_mut().session.look_at(crystal);
            d.set_firing(true);
        }
        if d.time() >= printed {
            printed += 2.0;
            let g = d.session().gameplay();
            let p = pyramid(&d).and_then(|(id, ..)| g.puppet(id));
            println!(
                "t {:5.1} shots {} player {:?} hp {} riding {:?} boss {:?} pyr {:?}",
                d.time(),
                d.session().projectiles().views().count(),
                d.session().feet(),
                d.session().health(),
                d.session().riding(),
                g.boss().map(|b| b.0),
                p.map(|p| (
                    p.position,
                    p.health,
                    p.invulnerable,
                    p.blackboard.state,
                    p.actions.status.emotion,
                    p.moved_parts.len(),
                    p.actions.animation().map(str::to_string)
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
