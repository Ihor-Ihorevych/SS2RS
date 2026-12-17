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
