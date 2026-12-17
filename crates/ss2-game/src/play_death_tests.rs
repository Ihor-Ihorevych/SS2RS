use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

use crate::damage::{Damage, Dealer};
use crate::play::{PlayInput, PlaySession};
use crate::projectile::DamageType;

const DT: f32 = 1.0 / 60.0;

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    let mut s = PlaySession::new(room, physics);
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
    s
}

fn kill_player(s: &mut PlaySession) {
    s.apply_damage_to_player(Damage {
        amount: 1.0e6,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

fn held(s: &mut PlaySession, fire: bool, seconds: f32) {
    let input = PlayInput {
        fire,
        movement: Vec3::Z,
        ..PlayInput::default()
    };
    for _ in 0..(seconds / DT).round() as u32 {
        s.update(&input, DT);
    }
}

#[test]
fn a_dead_player_waits_for_fire_pressed_after_a_second() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    let eye = s.camera().position;
    kill_player(&mut s);
    // Fire pressed at once is ignored, and held it stays ignored.
    held(&mut s, true, 2.0);
    assert!(s.waiting_to_respawn() && !s.vitals().is_alive());
    let lying = s.rendered_camera(1.5).position;
    assert!(
        lying.y < eye.y - 0.5,
        "the view sank: {lying:?} from {eye:?}"
    );
    assert!((s.camera().position.x - eye.x).abs() < 0.01, "nobody walks");
    assert!((s.camera().position.z - eye.z).abs() < 0.01, "nobody walks");
    held(&mut s, false, DT);
    held(&mut s, true, DT);
    assert!(!s.waiting_to_respawn() && s.vitals().is_alive());
    assert!(s.hands_busy(), "the press does not also shoot");
}

#[test]
fn a_press_in_the_first_second_does_nothing() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    kill_player(&mut s);
    held(&mut s, false, 0.5);
    held(&mut s, true, DT);
    held(&mut s, false, 1.0);
    assert!(s.waiting_to_respawn());
}

#[test]
fn without_a_fire_key_to_wait_for_the_respawn_is_at_once() {
    let mut s = session();
    kill_player(&mut s);
    held(&mut s, false, DT);
    assert!(!s.waiting_to_respawn() && s.vitals().is_alive());
}

#[test]
fn with_no_lives_left_the_view_sinks_and_no_fire_press_respawns() {
    use crate::rules::{GameMode as _, GameRuleToggles, GameRules, SinglePlayerCampaign};
    let mut s = session();
    s.set_respawn_on_fire(true);
    // One life, already spent: the next death is the game over (T09-571).
    *s.game_mode_mut() = SinglePlayerCampaign::new(GameRules::new(
        crate::difficulty::Difficulty::Normal,
        &crate::difficulty::DifficultyTable::PC,
        GameRuleToggles {
            max_lives: 1,
            ..GameRuleToggles::SINGLE_PLAYER
        },
    ));
    s.game_mode_mut().on_player_death();
    let eye = s.camera().position;
    kill_player(&mut s);
    assert!(
        s.game_over() && !s.waiting_to_respawn(),
        "no respawn prompt"
    );
    held(&mut s, false, 1.5);
    held(&mut s, true, DT);
    held(&mut s, false, DT);
    held(&mut s, true, DT);
    assert!(
        s.game_over() && !s.vitals().is_alive(),
        "fire does not respawn"
    );
    assert!(
        s.rendered_camera(1.5).position.y < eye.y - 0.5,
        "the view sank"
    );
}

fn kill_in_an_abyss(s: &mut PlaySession) {
    s.apply_damage_to_player(Damage {
        amount: crate::entities::KILL_SENTINEL,
        damage_type: DamageType::Abyss,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
}

#[test]
fn an_abyss_is_watched_from_where_the_player_fell_looking_at_the_body() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    let fell_at = s.walker.position;
    kill_in_an_abyss(&mut s);
    assert!(s.shows_dead_body(), "the body is drawn behind him");
    held(&mut s, false, 0.1);
    // The body has gone on: the view stays and turns to it.
    s.walker.position = fell_at + Vec3::new(3.0, 0.0, -4.0);
    let view = s.rendered_camera(1.5);
    assert!(
        (view.position - fell_at).length() < 1e-4,
        "{:?}",
        view.position
    );
    let expected = Vec3::new(3.0, 0.0, -4.0) / 5.0;
    assert!(view.forward().dot(expected) > 0.999, "{:?}", view.forward());
    // Straight under it: the heading is 0 and the view looks down.
    s.walker.position = fell_at - Vec3::Y * 50.0;
    let view = s.rendered_camera(1.5);
    assert!(view.forward().dot(-Vec3::Y) > 0.999, "{:?}", view.forward());
}

#[test]
fn another_death_keeps_the_view_over_the_body() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    let eye = s.camera().position;
    kill_player(&mut s);
    assert!(!s.shows_dead_body());
    held(&mut s, false, 1.5);
    s.walker.position += Vec3::new(3.0, 0.0, 0.0);
    let lying = s.rendered_camera(1.5).position;
    assert!(
        lying.y < eye.y - 0.5,
        "the view sank: {lying:?} from {eye:?}"
    );
}

#[test]
fn the_abyss_view_ends_with_the_respawn() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    kill_in_an_abyss(&mut s);
    held(&mut s, false, 1.2);
    held(&mut s, true, DT);
    assert!(s.vitals().is_alive() && !s.shows_dead_body());
}

#[test]
fn falling_out_of_the_level_is_an_abyss_death_that_takes_a_life() {
    use crate::rules::GameMode as _;
    let mut s = session();
    s.set_respawn_on_fire(true);
    let lives = s.game_mode().lives_left().unwrap();
    s.teleport(Vec3::new(0.0, -1.0e6, 0.0));
    held(&mut s, false, 1.5);
    assert_eq!(
        (s.respawns(), s.deaths()),
        (1, 1),
        "one death, however long it falls"
    );
    assert_eq!(s.game_mode().lives_left(), Some(lives - 1));
    assert!(!s.vitals().is_alive() && s.waiting_to_respawn() && s.shows_dead_body());
    held(&mut s, false, DT);
    held(&mut s, true, DT);
    assert!(s.vitals().is_alive());
    assert!(s.feet().y > -100.0, "back at the start");
}

#[test]
fn falling_out_with_no_life_left_is_the_game_over() {
    use crate::rules::GameMode as _;
    let mut s = session();
    s.set_respawn_on_fire(true);
    for _ in 0..4 {
        s.game_mode_mut().on_player_death();
    }
    assert!(s.game_over());
    s.teleport(Vec3::new(0.0, -1.0e6, 0.0));
    held(&mut s, false, 1.5);
    assert!(!s.vitals().is_alive() && !s.waiting_to_respawn());
}

fn own_rocket_blast(amount: f32) -> Damage {
    Damage {
        amount,
        damage_type: DamageType::Explosion,
        dealer: Dealer::Puppet(crate::play::PLAYER_TARGET),
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    }
}

#[test]
fn his_own_blast_hurts_him_on_normal_but_not_on_tourist_or_easy() {
    use crate::difficulty::Difficulty;
    for (level, hurt) in [
        (Difficulty::Tourist, false),
        (Difficulty::Easy, false),
        (Difficulty::Normal, true),
        (Difficulty::Hard, true),
        (Difficulty::Serious, true),
    ] {
        let mut s = session();
        s.set_difficulty(level);
        let before = s.vitals();
        s.apply_damage_to_player(own_rocket_blast(30.0));
        let after = s.vitals();
        let lost = (before.health() + before.armor()) - (after.health() + after.armor());
        assert_eq!(lost > 0.0, hurt, "{level}: lost {lost}");
        assert!(after.is_alive());
    }
}

#[test]
fn another_dealers_blast_still_hurts_him_on_tourist() {
    use crate::difficulty::Difficulty;
    let mut s = session();
    s.set_difficulty(Difficulty::Tourist);
    let before = s.vitals();
    let mut damage = own_rocket_blast(30.0);
    damage.dealer = Dealer::Puppet(crate::projectile::TargetId(9));
    s.apply_damage_to_player(damage);
    let after = s.vitals();
    assert!(after.health() + after.armor() < before.health() + before.armor());
}
