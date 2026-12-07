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
}
