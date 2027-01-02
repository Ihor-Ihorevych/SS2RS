//! Headless tests of the play session on the procedural test room.

use crate::world_sounds::WorldSound;
use std::sync::Arc;

use super::*;
use ss2_sim::{Record, RecordValue, Transform};
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

const DT: f32 = 1.0 / 60.0;

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

fn run(s: &mut PlaySession, input: &PlayInput, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        s.update(input, DT);
    }
}

fn forward() -> PlayInput {
    PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    }
}

/// T03-107: the walker steps in substeps of 1/120 s, so on a frame that ends between two the view stood where the last one left it.
/// The frame is drawn on from there along the way the body was going; for a co-op game, stepped in ticks, by what the frame is
/// past the last one ([`PlaySession::set_view_ahead`]). The game itself does not see it.
#[test]
fn the_view_is_drawn_on_along_the_way_of_the_body_and_the_game_does_not_see_it() {
    let mut s = session();
    run(&mut s, &forward(), 1.0);
    // A frame of 1/144 s: a substep and a bit, or none.
    let mut leads = Vec::new();
    for _ in 0..24 {
        s.update(&forward(), 1.0 / 144.0);
        let eye = s.camera().position;
        leads.push((s.rendered_camera(16.0 / 9.0).position - eye).length());
    }
    assert!(
        leads.iter().any(|l| *l > 1.0e-4),
        "a frame between two substeps is drawn on: {leads:?}"
    );
    assert!(
        leads.iter().all(|l| *l < 0.08),
        "by less than a substep's way: {leads:?}"
    );
    // A tick of 1/60 s is two whole substeps: nothing is left over, and what is asked for is what is added.
    let mut s = session();
    run(&mut s, &forward(), 1.0);
    let eye = s.camera().position;
    let still = s.rendered_camera(16.0 / 9.0).position;
    assert!(
        (still - eye).length() < 1.0e-5,
        "no lead after a whole tick"
    );
    let feet = s.feet();
    s.set_view_ahead(0.008);
    let ahead = s.rendered_camera(16.0 / 9.0).position;
    assert!(
        (ahead - eye).length() > 0.01 && (ahead - eye).length() < 0.1,
        "{:?}",
        ahead - eye
    );
    assert_eq!(s.feet(), feet, "the body itself is where it was");
    assert_eq!(
        s.camera().position,
        eye,
        "and so is the eye the game aims from"
    );
    s.set_view_ahead(f32::NAN);
    assert!((s.rendered_camera(16.0 / 9.0).position - eye).length() < 1.0e-5);
}

/// T09-882: a walker a lift carries is drawn on along the lift's way as well, as far as the frame is past the step: a view that
/// stood where the tick left it while the lift's own picture went on would step at 60 a second at any frame rate.
#[test]
fn the_view_of_a_walker_that_a_platform_carries_is_drawn_on_with_the_platform() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 1.0);
    s.set_view_ahead(0.01);
    let still = s.rendered_camera(16.0 / 9.0).position;
    // A platform that took him 5 m a second to the east in the last step.
    s.ridden = Vec3::new(5.0, 0.0, 0.0);
    let carried = s.rendered_camera(16.0 / 9.0).position;
    assert!(
        ((carried - still) - Vec3::new(0.05, 0.0, 0.0)).length() < 1.0e-4,
        "{:?}",
        carried - still
    );
    // Not in a game that is stepped to the end of every frame, which asks for no lead.
    s.set_view_ahead(0.0);
    assert!((s.rendered_camera(16.0 / 9.0).position - still).length() < 1.0e-4);
    // And the game's own place is where it was.
    assert!((s.camera().position - still).length() < 1.0e-4);
}

/// T08-157: who hosts and plays is stepped before his guests, and what a lift did to the last of them was left in the place of
/// what the ground did to him: his picture was drawn on with a lift that somebody else rode, and not with his own.
#[test]
fn the_view_of_a_player_is_not_drawn_on_with_the_lift_of_another() {
    use crate::coop::PlayerSlot;
    let mut s = session();
    s.seat_player(PlayerSlot(1), "Guest");
    run(&mut s, &PlayInput::default(), 1.0);
    s.set_view_ahead(0.01);
    let still = s.rendered_camera(16.0 / 9.0).position;
    let up = Vec3::new(0.0, 5.0, 0.0);
    // The guest's step on a lift, after the host's own.
    s.as_seat(PlayerSlot(1), |s| s.ridden = up);
    let after = s.rendered_camera(16.0 / 9.0).position;
    assert!((after - still).length() < 1.0e-4, "{:?}", after - still);
    // His own lift still carries his view when the guest stands.
    s.ridden = up;
    s.as_seat(PlayerSlot(1), |s| s.ridden = Vec3::ZERO);
    let carried = s.rendered_camera(16.0 / 9.0).position;
    assert!(
        ((carried - still) - up * 0.01).length() < 1.0e-4,
        "{:?}",
        carried - still
    );
}

/// T09-891: the option "View bobbing" takes the lean of the view as the player goes sideways, and that only.
#[test]
fn the_view_leans_as_the_player_goes_sideways_unless_he_chose_not() {
    let mut s = session();
    let sideways = PlayInput {
        movement: Vec3::new(1.0, 0.0, 0.0),
        ..PlayInput::default()
    };
    run(&mut s, &sideways, 0.5);
    let lean = |s: &PlaySession| s.rendered_camera(16.0 / 9.0).right().y.abs();
    assert!(lean(&s) > 0.005, "{}", lean(&s));
    s.set_view_bobbing(false);
    assert!(lean(&s) < 1.0e-5, "{}", lean(&s));
}

/// T09-891: the option "Use auto jump" is the player's at this machine; the legs of a guest, whose choice nothing tells the
/// host, keep it.
#[test]
fn a_player_climbs_what_is_in_his_way_by_himself_unless_he_chose_not() {
    let highest = |auto_jump: bool| {
        let mut s = session();
        s.set_auto_jump(auto_jump);
        // In front of the room's high step (1 m), which he can only jump onto.
        s.walker.position = Vec3::new(-3.0, 0.0, 1.0);
        (0..180).fold(0.0f32, |top, _| {
            s.update(&forward(), 1.0 / 60.0);
            top.max(s.feet().y)
        })
    };
    let (with, without) = (highest(true), highest(false));
    assert!(with > without + 0.4, "{with} against {without}");

    let mut s = session();
    let guest = crate::coop::PlayerSlot(1);
    assert!(s.seat_player(guest, "Guest"));
    s.set_auto_jump(false);
    let mut input = PlayInput::default();
    assert!(!s.walk_now(&input).auto_jump);
    assert_eq!(
        s.as_seat(guest, |s| s.walk_now(&input).auto_jump),
        Some(true)
    );
    // T09-894: a guest's own choice comes with his input, and is none of the host's.
    input.no_auto_jump = true;
    assert_eq!(
        s.as_seat(guest, |s| s.walk_now(&input).auto_jump),
        Some(false)
    );
    s.set_auto_jump(true);
    assert!(s.walk_now(&input).auto_jump);
}

#[test]
fn a_started_shaker_shakes_the_rendered_camera_and_not_the_player_s_own_eye() {
    // T09-255: the thunder of `1_7`.
    let mut s = session();
    let eye = s.camera().position;
    let record = Record {
        placement: Some(Transform::from_translation(eye.to_array())),
        ..Record::new(1, "CLocatorEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1));
    let report = s.gameplay.spawn_records(&[record]);
    let id = report.entities[0].1.expect("spawned");
    s.gameplay_mut().insert_shaker(
        id,
        crate::shaker::Shaker::new(crate::shaker::ShakingParams::default()),
    );
    s.gameplay_mut().start_shaking(id);
    let mut moved = false;
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
        let seen = s.rendered_camera(16.0 / 9.0);
        moved |= (seen.position - s.camera().position).length() > 1.0e-4
            || seen.rotation != s.camera().rotation;
    }
    assert!(moved, "the view moved");
    assert!(
        (s.camera().position - eye).length() < 0.5,
        "the eye itself did not"
    );
}

#[test]
fn a_session_starts_walking_at_the_spawn_with_the_eye_above_it() {
    let s = session();
    assert_eq!(s.mode(), Mode::Walk);
    let spawn = LevelScene::test_room().start();
    let cam = s.camera();
    assert!(
        (cam.position - (spawn.position + Vec3::Y * WalkConfig::PROVISIONAL.eye_height)).length()
            < 0.05
    );
    // Yaw 0 looks down -Z.
    assert!(
        (cam.forward() - Vec3::NEG_Z).length() < 1e-3,
        "{}",
        cam.forward()
    );
    assert!(cam.is_valid());
}

#[test]
fn walking_forward_moves_towards_the_steps_and_stays_on_the_floor() {
    let mut s = session();
    run(&mut s, &forward(), 0.4);
    let feet = s.feet();
    // From z = 6: at least 2 m in 0.4 s.
    assert!(feet.z < 4.0, "{feet}");
    assert!(feet.y.abs() < 0.05, "{feet}");
    assert!(s.grounded());
}

#[test]
fn looking_turns_the_walk_direction() {
    let mut s = session();
    // Turn right a quarter turn (look x positive turns right), then walk forward: towards +X.
    let quarter = std::f32::consts::FRAC_PI_2 / FreeFlyConfig::default().sensitivity;
    s.update(
        &PlayInput {
            look: Vec2::new(quarter, 0.0),
            ..PlayInput::default()
        },
        DT,
    );
    run(&mut s, &forward(), 0.3);
    let feet = s.feet();
    assert!(feet.x > 1.0 && (feet.z - 6.0).abs() < 0.3, "{feet}");
}

/// T10-096: a mouse count turns the view by 0.003 radian (the original's at its default profile) and the sniper scope's field-of-view multiplier scales
/// the turn: at a quarter of the view (the 4x zoom) the same movement turns a quarter as far.
#[test]
fn a_mouse_count_turns_three_thousandths_of_a_radian_and_the_zoom_slows_it() {
    let turned = |multiplier: f32| {
        let mut s = session();
        s.set_sniper_zoom(multiplier, 1.0);
        s.update(
            &PlayInput {
                look: Vec2::new(100.0, 0.0),
                ..PlayInput::default()
            },
            DT,
        );
        s.camera().forward().x.abs().asin()
    };
    assert!((turned(1.0) - 0.3).abs() < 1e-4, "{}", turned(1.0));
    assert!((turned(0.25) - 0.075).abs() < 1e-4, "{}", turned(0.25));
    assert!((turned(0.5) - 0.15).abs() < 1e-4, "{}", turned(0.5));
}

#[test]
fn the_walls_hold_the_walker_in() {
    let mut s = session();
    run(&mut s, &forward(), 4.0);
    assert!(s.feet().z > -10.0 + 0.1 + 0.3, "{}", s.feet());
}

#[test]
fn toggling_fly_lets_the_camera_leave_the_ground_and_back_lands_the_walker() {
    let mut s = session();
    assert!(!s.level_statistics(0).cheated);
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    assert_eq!(s.mode(), Mode::Fly);
    let up = PlayInput {
        movement: Vec3::new(0.0, 1.0, 0.0),
        ..PlayInput::default()
    };
    run(&mut s, &up, 0.5);
    let high = s.camera().position.y;
    assert!(high > 3.0, "{high}");
    // Back to walking: the walker starts where the camera was and falls to the floor.
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    assert_eq!(s.mode(), Mode::Walk);
    run(&mut s, &PlayInput::default(), 1.5);
    assert!(s.grounded() && s.feet().y.abs() < 0.05, "{}", s.feet());
    // T10-152: having flown counts as a cheat for the rest of the level.
    assert!(s.level_statistics(0).cheated);
}

#[test]
fn jumping_leaves_the_ground_and_lands() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.2);
    s.update(
        &PlayInput {
            jump: true,
            ..PlayInput::default()
        },
        DT,
    );
    run(&mut s, &PlayInput::default(), 0.1);
    assert!(!s.grounded() && s.feet().y > 0.3);
    run(&mut s, &PlayInput::default(), 1.5);
    assert!(s.grounded());
    // T06-030: the jump, the landing and (walking on) the footsteps are there to be heard.
    run(&mut s, &forward(), 1.0);
    let heard = s.gameplay_mut().take_world_sounds();
    for event in ["Jump", "Land"] {
        assert!(heard.contains(&WorldSound::Player { event }), "{event}");
    }
    assert!(heard.iter().any(|e| matches!(e, WorldSound::Step { .. })));
}

/// T04-110: a footstep on the ground raises the step effect of the ground's material as well as its sound, once
/// for each sound, at the feet.
#[test]
fn a_footstep_on_the_ground_queues_the_step_effect_with_its_sound() {
    use crate::combat_fx::{CombatFx, Surface};

    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let _ = s.take_combat_fx();
    let _ = s.gameplay_mut().take_world_sounds();
    run(&mut s, &forward(), 1.0);
    let steps = s
        .gameplay_mut()
        .take_world_sounds()
        .into_iter()
        .filter_map(|e| match e {
            WorldSound::Step { material, position } => Some((material, position)),
            _ => None,
        })
        .collect::<Vec<_>>();
    let dust: Vec<_> = s
        .take_combat_fx()
        .into_iter()
        .filter_map(|e| match e {
            CombatFx::Step { impact, stretch } => Some((impact, stretch)),
            _ => None,
        })
        .collect();
    assert!(!steps.is_empty(), "the player walked");
    assert_eq!(dust.len(), steps.len(), "one effect for each step sound");
    for ((material, position), (impact, stretch)) in steps.iter().zip(&dust) {
        assert_eq!(impact.surface, Surface::World(*material));
        assert_eq!(impact.point, *position);
        assert_eq!(*stretch, 1.0);
    }
}

#[test]
fn falling_out_of_the_level_respawns_at_the_start() {
    let mut s = session();
    // Fly outside the room and below the floor, then walk: there is nothing under the walker.
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    s.teleport(Vec3::new(50.0, -5.0, 50.0));
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    run(&mut s, &PlayInput::default(), 5.0);
    let spawn = LevelScene::test_room().start().position;
    assert!((s.feet() - spawn).length() < 0.1, "{}", s.feet());
    assert!(s.respawns() >= 1);
}

#[test]
fn respawn_puts_the_walker_back_at_the_start() {
    let mut s = session();
    run(&mut s, &forward(), 0.5);
    s.respawn();
    let spawn = LevelScene::test_room().start().position;
    assert_eq!(s.feet(), spawn);
    assert_eq!(s.mode(), Mode::Walk);
}

#[test]
fn crouching_lowers_the_eye() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.1);
    let standing_eye = s.camera().position.y;
    run(
        &mut s,
        &PlayInput {
            crouch: true,
            ..PlayInput::default()
        },
        0.3,
    );
    let crouched_eye = s.camera().position.y;
    assert!(
        crouched_eye < standing_eye - 0.5,
        "{standing_eye} vs {crouched_eye}"
    );
}

/// How far the walker travelled forward (yaw 0 looks down -Z, `LevelScene::test_room` starts at
/// z = 6, `a_session_starts_walking_at_the_spawn_with_the_eye_above_it`): a positive distance.
fn forward_distance(s: &PlaySession) -> f32 {
    LevelScene::test_room().start().position.z - s.feet().z
}

#[test]
fn sprinting_speeds_up_walking_and_crouching_cancels_it() {
    // T09-002: `sgp_bEnableSprinting` is off by default (`sprint_is_off_by_default_...` below),
    // so this test of the walker's own sprint *physics* (T09-007) turns the rule on first.
    let mut walk = session();
    run(&mut walk, &forward(), 0.6);
    let normal = forward_distance(&walk);

    let mut sprint = session();
    sprint.game_mode_mut().rules_mut().set_sprint_enabled(true);
    run(
        &mut sprint,
        &PlayInput {
            sprint: true,
            ..forward()
        },
        0.6,
    );
    let fast = forward_distance(&sprint);
    assert!(fast > normal * 1.2, "{fast} vs {normal}");

    // Only a push forward sprints: sideways it is a walk.
    let aside = |sprint| {
        let mut s = session();
        s.game_mode_mut().rules_mut().set_sprint_enabled(true);
        let start = s.feet();
        let input = PlayInput {
            sprint,
            movement: Vec3::X,
            ..PlayInput::default()
        };
        run(&mut s, &input, 0.6);
        (s.feet() - start).length()
    };
    assert!((aside(true) - aside(false)).abs() < 1e-4);

    let mut crouch_sprint = session();
    crouch_sprint
        .game_mode_mut()
        .rules_mut()
        .set_sprint_enabled(true);
    run(
        &mut crouch_sprint,
        &PlayInput {
            sprint: true,
            crouch: true,
            ..forward()
        },
        0.6,
    );
    let crouched = forward_distance(&crouch_sprint);
    // The crouch itself halves the walking speed (T07-087), so it is well under the walk.
    assert!(
        crouched < normal * 0.7,
        "crouching cancels the sprint bonus: {crouched} vs {normal}"
    );
}

/// T09-002: `sgp_bEnableSprinting` defaults to off in single player
/// (`docs/re/helper-classes-params.md` §4, `docs/re/console-config.md`) — holding sprint does
/// nothing to the walker until the rule is turned on.
#[test]
fn sprint_is_off_by_default_even_when_the_input_asks_for_it() {
    let mut walk = session();
    run(&mut walk, &forward(), 0.6);
    let normal = forward_distance(&walk);
    assert!(!walk.game_mode().rules().sprint_enabled());

    let mut asking = session();
    assert!(!asking.game_mode().rules().sprint_enabled());
    run(
        &mut asking,
        &PlayInput {
            sprint: true,
            ..forward()
        },
        0.6,
    );
    let with_sprint_input_but_rule_off = forward_distance(&asking);
    assert!(
        (with_sprint_input_but_rule_off - normal).abs() < 1e-3,
        "{with_sprint_input_but_rule_off} vs {normal}: sprinting should do nothing while the rule is off"
    );
}

/// T09-002: turning `sgp_bEnableSprinting` on mid-session lets the very next frame's sprint input
/// speed the walker up (no session restart needed).
#[test]
fn sprint_speeds_up_once_the_rule_is_turned_on() {
    let mut s = session();
    assert!(!s.game_mode().rules().sprint_enabled());
    s.game_mode_mut().rules_mut().set_sprint_enabled(true);
    assert!(s.game_mode().rules().sprint_enabled());

    let mut baseline = session();
    run(&mut baseline, &forward(), 0.6);
    let normal = forward_distance(&baseline);

    run(
        &mut s,
        &PlayInput {
            sprint: true,
            ..forward()
        },
        0.6,
    );
    let fast = forward_distance(&s);
    assert!(fast > normal * 1.2, "{fast} vs {normal}");
}

#[test]
fn footsteps_are_reported_while_walking_and_empty_while_flying() {
    let mut s = session();
    run(&mut s, &forward(), 0.1);
    let mut total = 0usize;
    for _ in 0..90 {
        s.update(&forward(), DT);
        total += s.footsteps().len();
    }
    assert!(total > 0, "no footsteps while walking");

    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    assert!(s.footsteps().is_empty());
    run(
        &mut s,
        &PlayInput {
            movement: Vec3::new(0.0, 0.0, 1.0),
            ..PlayInput::default()
        },
        0.3,
    );
    assert!(s.footsteps().is_empty(), "no footsteps while flying");
}

#[test]
fn landing_from_a_fall_runs_the_fall_damage_hook() {
    let mut s = session();
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    run(
        &mut s,
        &PlayInput {
            movement: Vec3::new(0.0, 1.0, 0.0),
            ..PlayInput::default()
        },
        0.5,
    );
    s.update(
        &PlayInput {
            toggle_fly: true,
            ..PlayInput::default()
        },
        DT,
    );
    assert_eq!(s.mode(), Mode::Walk);
    let mut saw_height = None;
    for _ in 0..180 {
        s.update(&PlayInput::default(), DT);
        if let Some(h) = s.landed_fall_height() {
            saw_height = Some(h);
            break;
        }
    }
    let h = saw_height.expect("never reported a landing");
    assert!(h > 0.5, "{h}");
    // No formula exists yet (`docs/re/puppet-damage.md`, T01-436): the hook never applies damage.
    assert_eq!(s.last_fall_damage(), None);
}

#[test]
fn bad_time_steps_change_nothing() {
    let mut s = session();
    let before = s.camera();
    for dt in [f32::NAN, -1.0, f32::INFINITY] {
        s.update(&forward(), dt);
    }
    assert_eq!(s.camera(), before);
}

/// T09-035: firing a hitscan weapon from a fresh session, through [`PlaySession::fire_weapon_shot`],
/// hits the test room's own floor/walls and leaves no projectile behind; firing a projectile
/// weapon instead adds one to [`PlaySession::projectiles`], which [`PlaySession::update`] then
/// flies and (eventually) explodes.
#[test]
fn firing_a_weapon_casts_a_hitscan_ray_or_adds_a_projectile() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let mut s = session();
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let colt = s
        .fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
        .expect("the Colt is a real hitscan weapon");
    assert_eq!(colt.hitscan.len(), 1, "one pellet");
    assert!(colt.spawned.is_empty());
    assert_eq!(s.projectiles().len(), 0);

    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let rocket = s
        .fire_weapon_shot(6, 0.0, 1, false, &vfs, &mut no_targets)
        .expect("the rocket launcher is a real projectile weapon");
    assert!(rocket.hitscan.is_empty());
    assert_eq!(rocket.spawned.len(), 1);
    assert_eq!(s.projectiles().len(), 1, "the rocket is now flying");

    // Flying it long enough makes it explode against the test room's own geometry.
    let mut exploded = false;
    for _ in 0..600 {
        s.update(&PlayInput::default(), DT);
        if !s.last_explosions().is_empty() {
            exploded = true;
            break;
        }
    }
    assert!(exploded, "the rocket must eventually explode");
    assert_eq!(s.projectiles().len(), 0, "consumed by the explosion");
}

/// T09-001 end to end: a puppet placed directly in front of the player's eye, with 1 point of
/// health and no armour, is spawned onto the session's own gameplay world (bypassing
/// `spawn_gameplay_entities`'s `.wld` parsing — a synthetic record is enough here), registered as
/// a physics collider, then killed by a single Colt pellet fired through the same
/// [`PlaySession::fire_weapon_shot`] every other shot goes through.
#[test]
fn shooting_a_placed_enemy_reduces_its_health_and_kills_it() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let mut s = session();
    let cam = s.camera();
    let ahead = cam.position + cam.forward() * 2.0;
    let record = Record {
        placement: Some(Transform::from_translation([ahead.x, ahead.y, ahead.z])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let report = s.gameplay.spawn_records(&[record]);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
    s.physics.set_dynamic(s.gameplay.colliders());
    assert_eq!(s.gameplay.puppet_count(), 1);

    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let outcome = s
        .fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
        .expect("the Colt is a real hitscan weapon");
    assert_eq!(outcome.hitscan.len(), 1);
    assert!(
        outcome.hitscan[0].target.is_some(),
        "the pellet hit the puppet, not the test room's own geometry"
    );
    assert_eq!(
        s.gameplay.puppet_count(),
        0,
        "one point of health does not survive a Colt hit"
    );
}

// ---- T09-041: a minimal AI (perception, target choice, idle/chase/attack) ------------------

use crate::ai::AiPhase;

fn spawn_test_puppet(s: &mut PlaySession, id: u32, at: Vec3) -> ss2_sim::EntityId {
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let report = s.gameplay.spawn_records(&[record]);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
    s.physics.set_dynamic(s.gameplay.colliders());
    report.entities[0].1.expect("the puppet spawned")
}

/// T09-780: the player of a loaded game is no newcomer, so an enemy that sleeps between two looks
/// goes on sleeping.
#[test]
fn an_enemy_keeps_the_time_of_its_next_look_over_a_load() {
    let mut played = session();
    let at = played.feet() + Vec3::new(0.0, 0.0, -4.0);
    let id = spawn_test_puppet(&mut played, 1, at);
    let_enemies_react(&mut played);
    for _ in 0..3 {
        played.update(&PlayInput::default(), DT);
    }
    let next = Some(1.0e6);
    played
        .gameplay
        .puppet_mut(id)
        .expect("it lives")
        .foes
        .look_at = next;
    let bytes = played.save_state().expect("encodes");

    let mut loaded = session();
    spawn_test_puppet(&mut loaded, 1, at);
    loaded.load_state(&bytes).expect("loads");
    loaded.update(&PlayInput::default(), DT);
    let puppet = loaded.gameplay.puppet(id).expect("it is back");
    assert_eq!(puppet.foes.look_at, next);
}

/// T09-855: what the props and doors are made of is read from the level's models, not saved: a
/// loaded game takes it from the level again, for the free bodies and for the shots.
#[test]
fn a_loaded_game_knows_what_its_props_are_made_of() {
    use ss2_physics::query::{ColliderId, PhysMaterialId};
    let rubber = crate::free_body::Surface {
        bounce: 0.9,
        ..crate::free_body::Surface::DEFAULT
    };
    let level = || {
        let mut s = session();
        s.gameplay
            .surfaces
            .note_collider(ColliderId(7), || Some(rubber));
        s
    };
    let mut loaded = level();
    loaded
        .load_state(&level().save_state().expect("encodes"))
        .expect("loads");
    let met = loaded
        .gameplay
        .surfaces()
        .met(Some(ColliderId(7)), PhysMaterialId::default());
    assert_eq!(met.bounce, 0.9);
}

/// T02-049: the navigation mesh is in a saved game, as the build that wrote it read the level. Another game in the level
/// begins with the level's own, whatever was loaded in between.
#[test]
fn the_next_game_in_a_level_has_its_mesh_and_not_a_saved_games() {
    let mesh = |width| {
        let mesh = crate::navigation::tests::mesh_of(&[(0, 0, width, 4)]);
        ss2_world::nav::NavGraph::new(mesh)
    };
    let level = |width| {
        let mut s = session();
        s.gameplay.set_nav_graph(Some(mesh(width)));
        s
    };
    let old = level(8).save_state().expect("encodes");
    let mut played = level(4);
    played.load_state(&old).expect("loads");
    let nav = |s: PlaySession| s.into_ground().expect("the collision is sound").nav;
    assert_eq!(nav(played), Some(mesh(4)));
    // A game nothing was loaded in, before its first step and after.
    assert_eq!(nav(level(4)), Some(mesh(4)));
    let mut played = level(4);
    for _ in 0..3 {
        played.update(&PlayInput::default(), DT);
    }
    assert_eq!(nav(played), Some(mesh(4)));
}

/// The enemies look at the player and wait out their reaction delay (T09-096): the next update
/// takes him as the foe and acts on it.
fn let_enemies_react(s: &mut PlaySession) {
    let eye = s.camera.position();
    s.gameplay
        .wait_out_reaction_delay(&s.physics, &[eye], &s.ai_profile);
}

/// T09-041 end to end: a puppet placed a few metres down the corridor the player starts facing
/// sees the player (nothing is in the way, and both are well inside the test room's own walls),
/// walks straight toward them, and stops close to the shared AI profile's attack range instead
/// of walking into them — T09-043: `crate::movers::MoverKind::TowardsFoe` aims at the player
/// directly (not at the attack range), so the one tick that first crosses into the melee band
/// can overshoot by at most that tick's own step before `MoverKind::DontMove` freezes it there
/// (`crate::ai::step` module docs); this no longer converges to an exact clamp the way T09-041's
/// old hard-coded chase did.
#[test]
fn a_visible_puppet_chases_the_player_and_stops_at_attack_range() {
    let mut s = session();
    let cam = s.camera();
    // On the floor (T09-125: a puppet placed at the eyes' height falls to it).
    let ahead = cam.position + cam.forward() * 6.0;
    let ahead = Vec3::new(ahead.x, s.feet().y, ahead.z);
    let id = spawn_test_puppet(&mut s, 1, ahead);

    for _ in 0..600 {
        s.update(&PlayInput::default(), DT);
        if s.gameplay().puppet(id).unwrap().ai.phase == AiPhase::Attack {
            break;
        }
    }
    let puppet = s.gameplay().puppet(id).expect("still alive");
    assert_eq!(
        puppet.ai.phase,
        AiPhase::Attack,
        "6 m at 8.5 m/s must be well within 600 ticks (10 s)"
    );
    let flat = |p: Vec3| Vec3::new(p.x, 0.0, p.z);
    let distance = (flat(puppet.position) - flat(s.camera().position)).length();
    let max_overshoot = s.ai_profile().chase_speed * DT + 0.05;
    assert!(
        (distance - s.ai_profile().attack_range).abs() < max_overshoot,
        "stopped at the attack range, not short or far overshooting into the player: {distance}"
    );
}

/// A puppet placed just behind the test room's own north wall (z = 10) never sees the player on
/// the other side of it, and stays idle at its spawn point.
#[test]
fn a_puppet_with_no_line_of_sight_stays_idle() {
    let mut s = session();
    let behind_the_wall = Vec3::new(0.0, 1.0, 15.0);
    let id = spawn_test_puppet(&mut s, 2, behind_the_wall);

    run(&mut s, &PlayInput::default(), 2.0);

    let puppet = s.gameplay().puppet(id).expect("still alive");
    assert_eq!(puppet.ai.phase, AiPhase::Idle);
    assert_eq!(
        puppet.position, behind_the_wall,
        "an idle puppet with no visible foe never moves"
    );
}

/// Two identical sessions, stepped the same way, must end with bit-identical puppet state: no
/// wall-clock time, no hashing order, same result every run.
#[test]
fn the_ai_tick_is_deterministic() {
    let build_and_run = || {
        let mut s = session();
        let cam = s.camera();
        let ahead = cam.position + cam.forward() * 6.0;
        let id = spawn_test_puppet(&mut s, 3, ahead);
        run(&mut s, &PlayInput::default(), 3.0);
        s.gameplay().puppet(id).expect("still alive").clone()
    };
    let a = build_and_run();
    let b = build_and_run();
    assert_eq!(a, b, "identical input must give an identical trace");
}

/// T09-083: a puppet the AI killed (an action's `Die`, the kamikaze's blast) leaves the roster in
/// the update that killed it, so its spawner and the level scripts hear of the death then, not
/// at the next explosion or shot.
#[test]
fn a_puppet_the_ai_killed_is_settled_in_the_same_update() {
    let mut s = session();
    let cam = s.camera();
    let near_by = spawn_test_puppet(&mut s, 3, cam.position + cam.forward() * 6.0);
    let other = spawn_test_puppet(&mut s, 4, cam.position + cam.forward() * 9.0);
    let before = s.gameplay().roster_serial();
    s.gameplay.puppet_mut(near_by).expect("alive").alive = false;
    run(&mut s, &PlayInput::default(), 0.05);
    assert!(
        s.gameplay().roster_serial() > before,
        "the dead puppet was removed from the roster"
    );
    assert!(s.gameplay().puppet(near_by).is_none());
    assert!(s.gameplay().puppet(other).is_some());
}

// ---- T09-006: player health/armour, death and respawn --------------------------------------

fn chapter_info_at(s: &mut PlaySession, id: u32, at: Vec3, start_health: i64, start_armor: i64) {
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(id, "CChapterInfoEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("Chapter001".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member(
        "CChapterInfoEntity",
        "en_slHealth",
        RecordValue::Int(start_health),
    )
    .member(
        "CChapterInfoEntity",
        "en_slArmor",
        RecordValue::Int(start_armor),
    );
    let report = s.gameplay.spawn_records(&[record]);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
}

/// T09-025b: a chapter info whose own `"4"` member (`en_strNextLevel`) names `next_level` — the
/// level's own exit.
fn chapter_info_with_exit_at(s: &mut PlaySession, id: u32, at: Vec3, next_level: &str) {
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(id, "CChapterInfoEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CChapterInfoEntity", "en_slHealth", RecordValue::Int(100))
    .member("CChapterInfoEntity", "en_slArmor", RecordValue::Int(0))
    .member(
        "CChapterInfoEntity",
        "4",
        RecordValue::Text(next_level.into()),
    );
    let report = s.gameplay.spawn_records(&[record]);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
}

/// A single-player mode exactly like the default (T09-002's own spec defaults) except for
/// `sgp_ctMaxLives` = 1 and that life already spent by a death, so the next death ends the game
/// (T09-571) — for the two tests of the "no lives left" rule below.
fn one_life_mode() -> crate::rules::SinglePlayerCampaign {
    use crate::rules::GameMode as _;
    let mut mode = crate::rules::SinglePlayerCampaign::new(crate::rules::GameRules::new(
        crate::difficulty::Difficulty::Normal,
        &DifficultyTable::PC,
        crate::rules::GameRuleToggles {
            max_lives: 1,
            ..crate::rules::GameRuleToggles::SINGLE_PLAYER
        },
    ));
    mode.on_player_death();
    mode
}

/// A puppet placed inside the shared AI profile's own attack range (module docs: no attack
/// pacing debt on a fresh [`crate::ai::AiState`]) fires on the very first tick
/// (`crate::ai::step`), and again only once the 1-second cooldown has fully elapsed — never in
/// between — applying the spec's own armour-absorption split
/// (`docs/re/puppet-damage.md`) to the player's health each time.
#[test]
fn enemy_attacks_reduce_player_health_at_the_attack_cadence() {
    let mut s = session();
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0; // well inside the 3 m attack range
    spawn_test_puppet(&mut s, 20, close);

    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    assert_eq!(s.armor(), 0.0);

    // First tick: the puppet is already in range and fires at once. 15 raw damage, Normal
    // difficulty (x1), 0 armour: armourShare = floor(15*2/3) = 10 > armour(0), so all 15 come off
    // health (`puppet-damage.md` section 2's "armour cannot cover its own share" branch).
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!((s.health(), s.armor()), (85.0, 0.0));

    // Well under the 1 s cooldown (50 of the ~60 ticks it takes): no second attack yet.
    for _ in 0..50 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(
        (s.health(), s.armor()),
        (85.0, 0.0),
        "the cooldown has not elapsed yet"
    );

    // The cooldown elapses within the next couple of dozen ticks (float rounding near exactly
    // 1 s means the exact tick is not worth pinning down).
    let mut fired_again = false;
    for _ in 0..20 {
        s.update(&PlayInput::default(), DT);
        if s.health() < 85.0 {
            fired_again = true;
            break;
        }
    }
    assert!(
        fired_again,
        "the second attack must fire once the cooldown elapses"
    );
    assert_eq!((s.health(), s.armor()), (70.0, 0.0));
    assert_eq!(s.deaths(), 0, "85 then 70 health: nowhere near dead");
}

/// T09-002: [`PlaySession::set_difficulty`] reaches the damage the player actually takes —
/// `dif_fPlayerDamageMultiplier` (`docs/re/player-rules.md`'s own difficulty table: Tourist 0.2,
/// Serious 2) — through [`PlaySession::difficulty`] and `crate::player::PlayerVitals::apply_damage`.
#[test]
fn set_difficulty_reaches_the_damage_the_player_takes() {
    let mut s = session();
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    spawn_test_puppet(&mut s, 25, close);
    s.set_ai_profile(crate::ai::AiProfile {
        attack_damage: 15.0,
        ..crate::ai::AiProfile::default()
    });

    s.set_difficulty(crate::difficulty::Difficulty::Serious);
    assert_eq!(
        s.difficulty().player_damage(),
        DifficultyTable::PC
            .get(crate::difficulty::Difficulty::Serious)
            .player_damage()
    );
    // 15 raw damage x2 (Serious) = 30, no armour: all 30 comes off health.
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!((s.health(), s.armor()), (70.0, 0.0));
}

/// A one-hit kill respawns the player at once, with the start health/armour of the
/// `CChapterInfoEntity` nearest the level's own start point (`docs/re/player-rules.md`).
#[test]
fn death_from_an_enemy_attack_respawns_with_the_chapters_start_values() {
    let mut s = session();
    let start = s.scene().start().position;
    chapter_info_at(&mut s, 30, start, 60, 20);

    s.set_ai_profile(crate::ai::AiProfile {
        attack_damage: 1.0e6,
        ..crate::ai::AiProfile::default()
    });
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    spawn_test_puppet(&mut s, 31, close);

    assert_eq!(s.deaths(), 0);
    assert!(!s.just_died());
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);

    assert_eq!(
        s.deaths(),
        1,
        "the massive hit must have killed and respawned the player"
    );
    assert!(s.vitals().is_alive(), "respawn makes them alive again");
    assert_eq!((s.health(), s.armor()), (60.0, 20.0));
    assert!(
        s.just_died(),
        "a cosmetic 'you died' state starts right away"
    );
    assert_eq!(s.feet(), start, "put back at the level's own start point");
    assert_eq!(
        s.take_boot(),
        Some(crate::chapter_start::PlayerBoot::Respawn)
    );
    assert_eq!(s.take_boot(), None, "taken once");
}

/// T09-002: with only one life, a fatal hit is a game over, not a respawn — the player stays dead
/// and put where they died (`crate::rules::SinglePlayerCampaign::on_player_death`,
/// `docs/re/chapter-restore-players.md` §2.2's "no lives left" reading) until
/// [`PlaySession::continue_after_game_over`] respawns at the chapter's start values with no life
/// given back and the statistics frozen (T09-802).
#[test]
fn running_out_of_lives_is_a_game_over_not_a_respawn_and_continuing_recovers() {
    let mut s = session();
    let start = s.scene().start().position;
    chapter_info_at(&mut s, 50, start, 60, 20);
    // No life left: the next death is the game over.
    *s.game_mode_mut() = one_life_mode();

    s.set_ai_profile(crate::ai::AiProfile {
        attack_damage: 1.0e6,
        ..crate::ai::AiProfile::default()
    });
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    spawn_test_puppet(&mut s, 51, close);

    assert!(!s.game_over());
    assert_eq!(s.game_mode().lives_left(), Some(0));
    let died_at = s.feet();
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);

    assert_eq!(s.deaths(), 1);
    assert!(
        s.game_over(),
        "no lives left: the level stops, not respawns"
    );
    assert_eq!(s.game_mode().lives_left(), Some(0));
    assert!(!s.vitals().is_alive(), "the player stays dead");
    assert_eq!(
        s.feet(),
        died_at,
        "no respawn happens while the game is over"
    );

    // Further ticks (and a further "death", harmless on an already-dead player) change nothing:
    // still game over, still at the same spot.
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    assert!(s.game_over());
    assert_eq!(s.feet(), died_at);

    assert_eq!(s.take_boot(), None, "no boot while the game is over");
    let before = s.level_statistics(0);
    s.continue_after_game_over();
    assert_eq!(
        s.take_boot(),
        Some(crate::chapter_start::PlayerBoot::Respawn)
    );
    assert!(!s.game_over());
    assert_eq!(s.game_mode().lives_left(), Some(0), "no life is given back");
    assert!(s.vitals().is_alive());
    assert_eq!((s.health(), s.armor()), (60.0, 20.0));
    assert_eq!(s.feet(), start);

    // T09-802: the score, the lives and the playing time stand still from here.
    s.game_mode_mut().add_score(crate::rules::EXTRA_LIFE_SCORE);
    s.game_mode_mut().grant_life(1);
    for _ in 0..120 {
        s.update(&PlayInput::default(), DT);
    }
    let after = s.level_statistics(0);
    assert_eq!(after.score, before.score);
    assert_eq!(after.lives, Some(0));
    assert_eq!(after.playing_seconds, before.playing_seconds);
    // And a death respawns although no life is left.
    use crate::rules::GameMode as _;
    let mut mode = *s.game_mode();
    assert_eq!(mode.on_player_death(), crate::rules::DeathOutcome::Respawn);
    assert!(!mode.is_game_over());
    // A saved game stays frozen.
    let state = s.save_state().unwrap();
    let mut loaded = session();
    loaded.load_state(&state).unwrap();
    assert_eq!(loaded.game_mode().frozen_at(), s.game_mode().frozen_at());
    assert!(loaded.game_mode().frozen_at().is_some());
}

/// T09-802: without a game over there is nothing to go on from: the statistics keep counting.
#[test]
fn continuing_without_a_game_over_freezes_nothing() {
    let mut s = session();
    s.continue_after_game_over();
    assert_eq!(s.game_mode().frozen_at(), None);
}

/// Two identical sessions run through the same lethal, lives-exhausting sequence must end in the
/// same game-over state, byte for byte (no wall-clock time, no hashing order).
#[test]
fn running_out_of_lives_is_deterministic() {
    let build_and_run = || {
        let mut s = session();
        let start = s.scene().start().position;
        chapter_info_at(&mut s, 60, start, 60, 20);
        *s.game_mode_mut() = one_life_mode();
        s.set_ai_profile(crate::ai::AiProfile {
            attack_damage: 1.0e6,
            ..crate::ai::AiProfile::default()
        });
        let cam = s.camera();
        let close = cam.position + cam.forward() * 1.0;
        spawn_test_puppet(&mut s, 61, close);
        s.update(&PlayInput::default(), DT);
        (
            s.game_over(),
            s.game_mode().lives_left(),
            s.feet(),
            s.vitals(),
        )
    };
    assert_eq!(build_and_run(), build_and_run());
}

/// A chapter info's own numbers never break the health/armour ceiling, even when the level data
/// says otherwise (`crate::player` module docs: [`crate::player::MAX_HEALTH`]/
/// [`crate::player::MAX_ARMOR`]).
#[test]
fn a_chapters_start_values_are_clamped_to_the_caps_on_respawn() {
    let mut s = session();
    let start = s.scene().start().position;
    chapter_info_at(&mut s, 40, start, 9_999, 9_999);
    s.respawn();
    assert_eq!(
        (s.health(), s.armor()),
        (crate::player::MAX_HEALTH, crate::player::MAX_ARMOR)
    );
}

// ---- T09-025b: the level-change exit trigger and carry-over floor -------------------------

/// T09-027a: a chapter that names a next level does nothing by where it is placed; the level
/// changes only when a script or a detector starts it (`activated_level_exit`).
#[test]
fn standing_on_the_chapter_that_names_the_next_level_does_not_end_the_level() {
    let mut s = session();
    let start = s.scene().start().position;
    chapter_info_with_exit_at(&mut s, 70, start, "next.wld");
    for _ in 0..10 {
        s.update(&PlayInput::default(), DT);
    }
    s.teleport(start + Vec3::new(50.0, 0.0, 0.0));
    s.update(&PlayInput::default(), DT);
    s.teleport(start);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.level_exit(), None);
}

#[test]
fn raise_vitals_floor_only_ever_raises_never_lowers() {
    let mut s = session();
    let start = s.scene().start().position;
    chapter_info_at(&mut s, 71, start, 40, 10);
    s.respawn(); // health 40, armor 10 (the chapter's own start values).
    s.raise_vitals_floor(80.0, 5.0);
    assert_eq!(
        (s.health(), s.armor()),
        (80.0, 10.0),
        "health raised, armor kept (already higher)"
    );
    s.raise_vitals_floor(10.0, 10.0);
    assert_eq!(
        (s.health(), s.armor()),
        (80.0, 10.0),
        "a lower floor changes nothing"
    );
}

/// Two identical sessions, stepped the same way through the same lethal attack, must end with
/// bit-identical player state (no wall-clock time, no hashing order).
#[test]
fn enemy_attacks_on_the_player_are_deterministic() {
    let build_and_run = || {
        let mut s = session();
        let cam = s.camera();
        let close = cam.position + cam.forward() * 1.0;
        spawn_test_puppet(&mut s, 50, close);
        run(&mut s, &PlayInput::default(), 3.0);
        (s.vitals(), s.deaths(), s.feet())
    };
    let a = build_and_run();
    let b = build_and_run();
    assert_eq!(a, b, "identical input must give an identical trace");
}

// ---- T09-048: per-enemy attack richness --------------------------------------------------------

use crate::enemy_attacks::{EnemyAttackProfile, ShootAttack};
use crate::projectile::{Pair, ProjectileClass};

/// A straight-flying, non-homing projectile class with only a direct-hit amount (module docs on
/// `crate::projectile`: not loaded from any real file here — a small, deliberately simple test
/// fixture).
pub(in crate::play) fn test_projectile(direct_damage: f32, flying_speed: f32) -> ProjectileClass {
    ProjectileClass {
        push: None,
        shot_down: Default::default(),
        piercing: Default::default(),
        body: crate::free_body::Surface::DEFAULT,
        source: crate::combat_fx::ProjectileSource::NONE,
        falls_under_gravity: false,
        mass: 0.0,
        homing: false,
        add_shooter_velocity: false,
        horizontal_launch: false,
        flying_speed,
        life_time: 5.0,
        // Long enough to cover this test's own short flight: otherwise the sweep test would
        // touch the shooting puppet's own collider (the launch position starts exactly there)
        // on the very first step, exploding harmlessly next to the shooter instead of ever
        // reaching the player.
        ignore_launcher_period: 1.0,
        dont_explode_period: 0.0,
        explodes_on_first_touch: true,
        explodes_on_puppets: true,
        direct_damage: Pair::flat(direct_damage),
        area_damage: Pair::flat(0.0),
        damage_hotspot: Pair::flat(0.0),
        damage_falloff: Pair::flat(0.0),
        damage_type: DamageType::Unset,
        range_damage_owner_multiplier: 1.0,
        direct_damage_owner_multiplier: 1.0,
        stop_seeking_distance: 0.0,
        seeking_angular_velocity_deg: 0.0,
        min_power_seeking_ratio: 0.0,
        seek: crate::projectile::SeekParams::default(),
    }
}

/// End to end (T09-048, priority slice item 2): a shoot-only enemy's own `AttackKind::Shoot`
/// spawns a real [`crate::projectile::ProjectileSpawn`] into [`PlaySession::projectiles`], which
/// then flies and, once it arrives at the player, damages them through T09-003's own
/// [`crate::player::PlayerVitals::receive`] path (`PlaySession::apply_damage_to_player`, shared
/// with a melee hit) — not a direct, same-tick damage application the way a melee hit is.
#[test]
fn a_ranged_enemy_launches_a_real_projectile_that_damages_the_player_on_arrival() {
    let mut s = session();
    let cam = s.camera();
    // 3 m straight ahead; flying at 180 m/s, one projectile step (1/60 s) covers exactly that
    // gap, so the hit is not a question of a lucky radius: it lands essentially on the player.
    let origin = cam.position + cam.forward() * 3.0;
    let id = spawn_test_puppet(&mut s, 80, origin);
    s.gameplay.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: None,
        shoot: Some(ShootAttack {
            start_distance: -1.0,
            wait_before: 0.0,
            aim_time: 0.0,
            wait_after: 0.0,
            blast_count: 1,
            projectile: Some(test_projectile(40.0, 180.0)),
            bullets: None,
        }),
        knockout: None,
    });

    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    assert_eq!(s.projectiles().len(), 0);

    // Tick 1: the shot fires (fresh `AiState`, the shoot's own gate is always open) and a real
    // projectile is launched — no damage yet, it has not flown anywhere.
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.projectiles().len(), 1, "a real projectile was launched");
    assert_eq!(
        s.health(),
        crate::player::NOMINAL_HEALTH,
        "still travelling"
    );

    // Tick 2: `ProjectileWorld::step` moves it the full 3 m gap in one step and
    // `PlaySession::update`'s own proximity check (`ProjectileWorld::detonate_on`) then finds
    // it within `ENEMY_SHOT_HIT_RADIUS` of the player and applies its damage.
    s.update(&PlayInput::default(), DT);
    assert_eq!(
        s.projectiles().len(),
        0,
        "it arrived and was consumed, not left flying"
    );
    assert_eq!(
        (s.health(), s.armor()),
        (crate::player::NOMINAL_HEALTH - 40.0, 0.0),
        "the full direct-damage amount, no armour to split it with"
    );
    assert_eq!(s.deaths(), 0);
}

fn bullet_shooter(s: &mut PlaySession, id: u32, bullets: u32, facing_the_player: bool) {
    let cam = s.camera();
    let at = cam.position + cam.forward() * 3.0;
    let who = spawn_test_puppet(s, id, at);
    let puppet = s.gameplay.puppet_mut(who).unwrap();
    if facing_the_player {
        puppet.model_transform *= ss2_core::math::Mat4::from_rotation_y(std::f32::consts::PI);
    }
    puppet.attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: None,
        shoot: Some(ShootAttack {
            start_distance: -1.0,
            wait_before: 0.0,
            aim_time: 0.0,
            wait_after: 0.0,
            blast_count: 1,
            projectile: None,
            bullets: Some(crate::enemy_bullets::BulletShot {
                count: bullets,
                damage: 7.0,
                damage_type: DamageType::Bullet,
                kind: crate::enemy_bullets::BulletKind::RayStaticTrail,
                velocity: 80.0,
                reach: 160.0,
            }),
        }),
        knockout: None,
    });
}

/// T09-112 end to end: a shooter whose blast has bullets (the stand-in series path) hurts the
/// player with a ray at once, one bullet's damage per bullet, as the original's hit-scan does.
#[test]
fn an_enemy_blast_of_bullets_hits_the_player_with_one_ray_per_bullet() {
    let mut s = session();
    bullet_shooter(&mut s, 90, 2, true);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.projectiles().len(), 0, "a ray bullet is no projectile");
    // Two bullets of 7 at the difficulty's player multiplier (1 at the default): 14 off.
    assert_eq!(
        (s.health(), s.armor()),
        (crate::player::NOMINAL_HEALTH - 14.0, 0.0),
        "two bullets of 7 landed"
    );
}

/// The barrel's decline: a puppet that looks away from the player cannot turn its gun round
/// further than 45 degrees, so its bullets miss.
#[test]
fn a_gun_cannot_fire_further_round_than_its_decline() {
    let mut s = session();
    bullet_shooter(&mut s, 91, 2, false);
    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    assert_eq!(s.armor(), 0.0);
}

/// A melee-capable enemy's own resolved record (not the shared `AiProfile`) sets the damage a
/// melee hit actually deals (`AttackKind::Melee`'s own path, still the direct, same-tick
/// application T09-041 already had).
#[test]
fn a_resolved_melee_record_s_own_damage_reaches_the_player() {
    let mut s = session();
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    let id = spawn_test_puppet(&mut s, 81, close);
    s.gameplay.puppet_mut(id).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: Some(crate::enemy_attacks::MeleeAttack {
            range: 3.0,
            damage: 42.0,
        }),
        shoot: None,
        knockout: None,
    });

    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    assert_eq!(
        (s.health(), s.armor()),
        (crate::player::NOMINAL_HEALTH - 42.0, 0.0),
        "the puppet's own resolved melee damage (42), not the shared profile's 15"
    );
}

// ---- T09-050: score and stats ------------------------------------------------------------------

/// A hitscan kill (the exact path `shooting_a_placed_enemy_reduces_its_health_and_kills_it`
/// above already proves end to end) credits the puppet's own resolved
/// [`crate::entities::PuppetRuntime::kill_score`] — set directly here, the same shortcut
/// `a_resolved_melee_record_s_own_damage_reaches_the_player` above takes for its own attack
/// record, since [`crate::entities::GameplayWorld::resolve_kill_scores`] itself is
/// [`crate::kill_score`]'s own job, already tested there against real `.ep` files — and counts
/// it in [`PlaySession::stats`].
#[test]
fn a_hitscan_kill_credits_its_own_kill_score_and_counts_it() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let mut s = session();
    let cam = s.camera();
    let ahead = cam.position + cam.forward() * 2.0;
    let record = Record {
        placement: Some(Transform::from_translation([ahead.x, ahead.y, ahead.z])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
    let report = s.gameplay.spawn_records(&[record]);
    let id = report.entities[0].1.expect("the puppet spawned");
    s.physics.set_dynamic(s.gameplay.colliders());
    s.gameplay.puppet_mut(id).unwrap().kill_score = 250;

    assert_eq!(s.game_mode().score(), 0);
    assert_eq!(s.stats().kills, 0);
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let outcome = s
        .fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
        .expect("the Colt is a real hitscan weapon");
    assert!(outcome.hitscan[0].killed, "one point of health dies");
    assert_eq!(s.game_mode().score(), 250, "the puppet's own kill score");
    let stats = s.stats();
    assert_eq!(stats.kills, 1);
    assert_eq!(stats.score, 250);
    assert_eq!(stats.secrets, None, "not modelled yet, module docs");
}

fn life_item_record(id: u32, position: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation([
            position.x, position.y, position.z,
        ])),
        ..Record::new(id, "SLifeItemEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("SLifeItemEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// A picked-up extra-life item (`item-classes-vitals.md` section 4): its own fixed score (1,000)
/// is credited through [`crate::rules::SinglePlayerCampaign::add_score`], *and* it grants one
/// life directly (`grant_life`) on top — two separate effects of the same pickup, module docs on
/// [`PlaySession::collect_pickups`].
#[test]
fn an_extra_life_pickup_adds_its_score_and_grants_a_life_directly() {
    let mut s = session();
    let at = s.camera().position;
    let report = s.gameplay.spawn_records(&[life_item_record(1, at)]);
    assert_eq!(report.unknown.len(), 0, "the item class is registered");
    assert_eq!(s.gameplay().item_count(), 1);

    let picked = s.collect_pickups(None);
    assert_eq!(picked.len(), 1);
    assert_eq!(picked[0].score, 1_000);
    assert_eq!(s.game_mode().score(), 1_000, "the pickup's own fixed score");
    assert_eq!(
        s.game_mode().lives_left(),
        Some(4),
        "3 default lives + 1 from the item itself"
    );
    assert_eq!(s.gameplay().item_count(), 0, "the item is gone for good");
}

/// A run of pickups that crosses the 10,000-point extra-life threshold (`rules::rules_tests`'s
/// own unit tests already check the arithmetic in isolation; this is the same rule reached
/// through `PlaySession::collect_pickups`, the real call site).
#[test]
fn pickup_score_also_crosses_the_extra_life_threshold() {
    let mut s = session();
    let at = s.camera().position;
    // Ten treasure-L items (5,000 each, `item-classes.md` section 4) sum to 50,000: five
    // thresholds, five extra lives, on top of the one `SLifeItemEntity` grants directly.
    let records: Vec<Record> = (1..=10)
        .map(|id| {
            Record {
                placement: Some(Transform::from_translation([at.x, at.y, at.z])),
                ..Record::new(id, "STreasureItemLEntity")
            }
            .member(
                "CEntityProperties",
                "4",
                RecordValue::Text("STreasureItemLEntity".into()),
            )
            .member("CEntity", "1", RecordValue::Int(id.into()))
        })
        .collect();
    let report = s.gameplay.spawn_records(&records);
    assert_eq!(report.unknown.len(), 0);

    let picked = s.collect_pickups(None);
    assert_eq!(picked.len(), 10);
    assert_eq!(s.game_mode().score(), 50_000);
    assert_eq!(s.game_mode().lives_left(), Some(3 + 5));
}

/// The same scoring sequence (a kill, two pickups) run twice from a fresh session gives exactly
/// the same score, kill count and lives left both times.
#[test]
fn score_and_stats_are_deterministic() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let run = || {
        let mut s = session();
        let cam = s.camera();
        let ahead = cam.position + cam.forward() * 2.0;
        let record = Record {
            placement: Some(Transform::from_translation([ahead.x, ahead.y, ahead.z])),
            ..Record::new(1, "SLeggedCharacterEntity")
        }
        .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
        .member("CEntity", "1", RecordValue::Int(1))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1))
        .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
        .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1));
        let report = s.gameplay.spawn_records(&[record]);
        let id = report.entities[0].1.expect("the puppet spawned");
        s.physics.set_dynamic(s.gameplay.colliders());
        s.gameplay.puppet_mut(id).unwrap().kill_score = 75;
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        s.fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
            .unwrap();

        let at = s.camera().position;
        let _ = s.gameplay.spawn_records(&[life_item_record(2, at)]);
        s.collect_pickups(None);
        (s.stats().kills, s.stats().score, s.game_mode().lives_left())
    };
    assert_eq!(run(), run());
}

// ---- T09-049: power-ups, end to end ------------------------------------------------------------

/// A power-up item record of `class` at `position` (`item-classes-vitals.md` section 5's own
/// class names, `crate::items::effect_for_class`'s own mapping — same shape as
/// [`life_item_record`]).
fn power_up_item_record(id: u32, class: &str, position: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation([
            position.x, position.y, position.z,
        ])),
        ..Record::new(id, class)
    }
    .member("CEntityProperties", "4", RecordValue::Text(class.into()))
    .member("CEntity", "1", RecordValue::Int(id.into()))
}

/// The deliverable the task names explicitly: a real pickup, through the real
/// [`PlaySession::collect_pickups`] call site, measurably speeds up the walker — not just the
/// `ss2-physics`-level unit test of `WalkInput::speed_multiplier` in isolation.
#[test]
fn picking_up_the_speed_power_up_speeds_up_the_walker() {
    let mut baseline = session();
    run(&mut baseline, &forward(), 0.6);
    let normal = forward_distance(&baseline);

    let mut s = session();
    let at = s.camera().position;
    let report =
        s.gameplay
            .spawn_records(&[power_up_item_record(1, "CSpeedPowerUpItemEntity", at)]);
    assert_eq!(report.unknown.len(), 0, "the class is registered");
    let picked = s.collect_pickups(None);
    assert_eq!(picked.len(), 1);
    assert!(s.is_power_up_active(PowerUpIndex::Speed));

    run(&mut s, &forward(), 0.6);
    let fast = forward_distance(&s);
    // Not quite the full ×2.0 over a short 0.6 s window (the acceleration ramp to the doubled
    // target speed itself takes longer in absolute terms — `WalkConfig::PROVISIONAL`'s own
    // `accel` is not scaled by the power-up) — clearly faster is enough to prove the wiring.
    assert!(
        fast > normal * 1.5,
        "fast {fast} vs normal {normal} (×{} expected at full speed)",
        power_ups::SPEED_MULTIPLIER
    );
}

/// Jump height at the session level (the physics-level `a_power_up_jump_multiplier_...` test in
/// `ss2_physics::controller` already covers the walker's own arithmetic in isolation; this is the
/// same effect reached through a real pickup).
#[test]
fn picking_up_the_jump_power_up_raises_the_jump_apex() {
    let mut normal = session();
    run(&mut normal, &PlayInput::default(), 0.2);
    normal.update(
        &PlayInput {
            jump: true,
            ..PlayInput::default()
        },
        DT,
    );
    let mut normal_apex: f32 = 0.0;
    for _ in 0..90 {
        normal.update(&PlayInput::default(), DT);
        normal_apex = normal_apex.max(normal.feet().y);
    }

    let mut s = session();
    let at = s.camera().position;
    let report = s
        .gameplay
        .spawn_records(&[power_up_item_record(1, "CSeriousJumpItemEntity", at)]);
    assert_eq!(report.unknown.len(), 0);
    s.collect_pickups(None);
    assert!(s.is_power_up_active(PowerUpIndex::Jump));

    run(&mut s, &PlayInput::default(), 0.2);
    s.update(
        &PlayInput {
            jump: true,
            ..PlayInput::default()
        },
        DT,
    );
    let mut boosted_apex: f32 = 0.0;
    for _ in 0..90 {
        s.update(&PlayInput::default(), DT);
        boosted_apex = boosted_apex.max(s.feet().y);
    }
    assert!(
        boosted_apex > normal_apex * 1.5,
        "boosted {boosted_apex} vs normal {normal_apex}"
    );
}

/// "Serious damage" (`crate::power_ups::damage_multiplier`): the exact same Colt shot, through the
/// exact same [`PlaySession::fire_weapon_shot`] call site, costs a puppet roughly four times the
/// health while the power-up is active (single player: `damage_multiplier(false) == 4.0`).
#[test]
fn a_serious_damage_pickup_multiplies_the_players_own_outgoing_damage() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let shoot_once = |powered: bool| {
        let mut s = session();
        let cam = s.camera();
        let ahead = cam.position + cam.forward() * 2.0;
        let id = spawn_test_puppet(&mut s, 1, ahead);
        s.gameplay.puppet_mut(id).unwrap().health = 1_000.0;
        if powered {
            let report = s.gameplay.spawn_records(&[power_up_item_record(
                2,
                "CSeriousDamageItemEntity",
                cam.position,
            )]);
            assert_eq!(report.unknown.len(), 0);
            s.collect_pickups(None);
            assert!(s.is_power_up_active(PowerUpIndex::Damage));
        }
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        s.fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
            .expect("the Colt is a real hitscan weapon");
        1_000.0 - s.gameplay.puppet(id).expect("still alive").health
    };

    let normal_loss = shoot_once(false);
    let powered_loss = shoot_once(true);
    assert!(normal_loss > 0.0, "the Colt must deal some damage at all");
    assert!(
        (powered_loss / normal_loss - 4.0).abs() < 0.5,
        "powered {powered_loss} vs normal {normal_loss} (×4 expected in single player)"
    );
}

/// T09-834: "serious score" multiplies what the player brain receives (kills), never a pickup's
/// score, which the original hands to the game info directly (`item-classes.md` section 5 rule 7).
#[test]
fn serious_score_does_not_multiply_a_pickup() {
    let mut s = session();
    let at = s.camera().position;
    let report =
        s.gameplay
            .spawn_records(&[power_up_item_record(1, "CSeriousScoreItemEntity", at)]);
    assert_eq!(report.unknown.len(), 0);
    let picked = s.collect_pickups(None);
    assert_eq!(picked.len(), 1);
    assert_eq!(
        s.game_mode().score(),
        50,
        "the power-up's own fixed pickup score (item-classes.md rule 7), unmultiplied"
    );
    assert!(s.is_power_up_active(PowerUpIndex::Score));

    assert_eq!(s.scored(100), 100 * power_ups::SCORE_MULTIPLIER, "a kill");

    let report = s.gameplay.spawn_records(&[Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(2, "STreasureItemSEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        RecordValue::Text("STreasureItemSEntity".into()),
    )
    .member("CEntity", "1", RecordValue::Int(2))]);
    assert_eq!(report.unknown.len(), 0);
    let picked = s.collect_pickups(None);
    assert_eq!(picked.len(), 1);
    assert_eq!(
        s.game_mode().score(),
        50 + 100,
        "the treasure's own 100 points, on top of the power-up's own 50"
    );
}

/// T10-003: a hit the player takes is kept for the HUD with the direction towards its source (the
/// reverse of the force direction), once, and taken out by `take_player_hits`; drowning, heat and cold
/// have no direction; an invulnerable player takes no hit and so records none.
#[test]
fn player_hits_are_kept_for_the_hud_and_taken_once() {
    let mut s = session();
    let hit = |direction: Vec3, damage_type: DamageType| Damage {
        amount: 20.0,
        damage_type,
        dealer: Dealer::World,
        direction,
        point: Vec3::ZERO,
    };
    assert!(s.take_player_hits().is_empty());
    // A blow that pushes the player towards -Z came from +Z.
    s.apply_damage_to_player(hit(Vec3::new(0.0, 0.0, -3.0), DamageType::Bullet));
    s.apply_damage_to_player(hit(Vec3::NEG_Z, DamageType::Heat));
    s.apply_damage_to_player(hit(Vec3::ZERO, DamageType::Bullet));
    let hits = s.take_player_hits();
    assert_eq!(hits.len(), 3);
    assert!(hits[0].amount > 0.0);
    let towards = hits[0].towards_source.expect("a direction");
    assert!(
        (towards - Vec3::Z).length() < 1e-5,
        "unit, reversed: {towards}"
    );
    assert_eq!(hits[1].towards_source, None, "heat has no direction");
    assert_eq!(hits[2].towards_source, None, "no force, no direction");
    assert!(s.take_player_hits().is_empty(), "taken once");

    s.power_ups
        .receive(PowerUpIndex::Invulnerability, s.stats().time, false);
    s.apply_damage_to_player(hit(Vec3::NEG_Z, DamageType::Bullet));
    assert!(
        s.take_player_hits().is_empty(),
        "invulnerable: nothing hurt"
    );
}

/// T10-003: a session nobody drains keeps a bounded number of hits.
#[test]
fn undrained_player_hits_do_not_grow_without_bound() {
    let mut s = session();
    for _ in 0..100 {
        s.apply_damage_to_player(Damage {
            amount: 0.5,
            damage_type: DamageType::Bullet,
            dealer: Dealer::World,
            direction: Vec3::NEG_Z,
            point: Vec3::ZERO,
        });
        if !s.vitals().is_alive() {
            s.respawn();
        }
    }
    assert!(s.take_player_hits().len() <= 16);
}

/// Invulnerability (`docs/re/players-session-classes.md` section 7.2's own `IsInvulnerable`):
/// while active, a hit that would otherwise be fatal changes nothing at all.
#[test]
fn invulnerability_blocks_even_a_fatal_hit() {
    let mut s = session();
    s.power_ups
        .receive(PowerUpIndex::Invulnerability, s.stats().time, false);
    assert!(s.is_power_up_active(PowerUpIndex::Invulnerability));
    let before = s.vitals();

    s.apply_damage_to_player(Damage {
        amount: 10_000.0,
        damage_type: DamageType::Unset,
        dealer: Dealer::World,
        direction: Vec3::NEG_Z,
        point: Vec3::ZERO,
    });

    assert_eq!(s.vitals(), before, "no health/armour change at all");
    assert!(s.vitals().is_alive());
    assert_eq!(s.deaths(), 0);
}

/// Invisibility (`crate::power_ups` module docs' own "inferred mechanism"): a puppet placed well
/// within both sight and attack range, which would otherwise attack on the very first tick
/// (`a_visible_puppet_chases_the_player_and_stops_at_attack_range`'s own baseline), never even
/// notices the player while the power-up is active.
#[test]
fn invisibility_hides_the_player_from_every_puppets_ai() {
    let mut s = session();
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    let id = spawn_test_puppet(&mut s, 1, close);
    s.power_ups
        .receive(PowerUpIndex::Invisibility, s.stats().time, false);
    assert!(s.is_power_up_active(PowerUpIndex::Invisibility));

    run(&mut s, &PlayInput::default(), 1.0);

    let puppet = s.gameplay().puppet(id).expect("still alive");
    assert_eq!(
        puppet.ai.phase,
        AiPhase::Idle,
        "a puppet this close would otherwise attack at once"
    );
    assert_eq!(
        s.health(),
        crate::player::NOMINAL_HEALTH,
        "never attacked, so never damaged"
    );
}

/// Strength (`crate::power_ups` module docs: "open — labelled, not guessed"): the timer still
/// starts and counts down like every other power-up, but no known gameplay effect is applied —
/// this test is the label, not a guess at what the effect should be.
#[test]
fn strength_starts_its_timer_but_has_no_modelled_gameplay_effect() {
    let mut s = session();
    let at = s.camera().position;
    let report = s
        .gameplay
        .spawn_records(&[power_up_item_record(1, "CPowerUpItemEntity", at)]);
    assert_eq!(report.unknown.len(), 0);
    s.collect_pickups(None);
    assert!(s.is_power_up_active(PowerUpIndex::Strength));
    let active = s.active_power_ups();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].0, PowerUpIndex::Strength);
    assert!((active[0].1 - 60.0).abs() < 0.1);

    // No speed/jump/damage-multiplier change: walking forward covers the plain, unboosted
    // distance, same as a fresh session with nothing picked up at all.
    let mut baseline = session();
    run(&mut baseline, &forward(), 0.6);
    run(&mut s, &forward(), 0.6);
    assert!(
        (forward_distance(&s) - forward_distance(&baseline)).abs() < 0.2,
        "{} vs {}",
        forward_distance(&s),
        forward_distance(&baseline)
    );
}

/// The "later end time wins" rule (`crate::power_ups` module docs), reached through the real
/// pickup call site rather than `power_ups::PowerUpTimers` directly: picking up the same power-up
/// again while it is already running extends the timer instead of restarting or shortening it.
#[test]
fn a_second_pickup_of_the_same_power_up_extends_rather_than_restarts() {
    let mut s = session();
    let at = s.camera().position;
    let report = s.gameplay.spawn_records(&[power_up_item_record(
        1,
        "CInvulnerabilityPowerUpItemEntity",
        at,
    )]);
    assert_eq!(report.unknown.len(), 0);
    s.collect_pickups(None);
    let first_left = s
        .active_power_ups()
        .into_iter()
        .find(|(i, _)| *i == PowerUpIndex::Invulnerability)
        .map(|(_, left)| left)
        .expect("active right after the pickup");
    assert!((first_left - 60.0).abs() < 0.1);

    // Run the clock forward, then pick up a second one of the same class.
    run(&mut s, &PlayInput::default(), 10.0);
    let report = s.gameplay.spawn_records(&[power_up_item_record(
        2,
        "CInvulnerabilityPowerUpItemEntity",
        at,
    )]);
    assert_eq!(report.unknown.len(), 0);
    s.collect_pickups(None);
    let second_left = s
        .active_power_ups()
        .into_iter()
        .find(|(i, _)| *i == PowerUpIndex::Invulnerability)
        .map(|(_, left)| left)
        .expect("still active");
    assert!(
        (second_left - 60.0).abs() < 0.2,
        "extended back to a fresh 60 s, not left at ~50 s: {second_left}"
    );
}

/// A timer actually expires: once its own duration has passed with no further pickup, the
/// power-up stops applying its effect (here: the walker's own speed drops back to normal).
#[test]
fn a_power_up_timer_expires_and_the_effect_stops() {
    let mut s = session();
    let at = s.camera().position;
    let report =
        s.gameplay
            .spawn_records(&[power_up_item_record(1, "CSpeedPowerUpItemEntity", at)]);
    assert_eq!(report.unknown.len(), 0);
    s.collect_pickups(None);
    assert!(s.is_power_up_active(PowerUpIndex::Speed));

    // Single player duration is 60 s (`crate::power_ups::duration_seconds`); run well past it.
    run(&mut s, &PlayInput::default(), 61.0);
    assert!(
        !s.is_power_up_active(PowerUpIndex::Speed),
        "expired after its own 60 s duration"
    );
    assert!(s.active_power_ups().is_empty());
}

/// The same pickup-and-play sequence (speed pickup, walk, jump, a Colt shot) run twice from a
/// fresh session gives exactly the same walker trace, health and power-up state both times.
#[test]
fn power_up_effects_are_deterministic() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let run_once = || {
        let mut s = session();
        let at = s.camera().position;
        let _ = s
            .gameplay
            .spawn_records(&[power_up_item_record(1, "CSpeedPowerUpItemEntity", at)]);
        s.collect_pickups(None);
        run(&mut s, &forward(), 0.3);
        s.update(
            &PlayInput {
                jump: true,
                ..PlayInput::default()
            },
            DT,
        );
        run(&mut s, &PlayInput::default(), 0.3);
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        let _ = s.fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets);
        (
            s.feet(),
            s.vitals(),
            s.active_power_ups(),
            s.game_mode().score(),
        )
    };
    assert_eq!(run_once(), run_once());
}

// ---- enemy sight: no damage through a wall ------------------------------------------------------

/// "Once some enemy saw me I start dying just by walking": a puppet that has hit the player and
/// then lost sight of them (they slipped behind the room's north wall) keeps standing where it
/// last saw them; its attack used to follow that last-seen point and hurt the player wherever
/// they were, once a second, for as long as it remembered them (60 s).
#[test]
fn a_puppet_cannot_hurt_a_player_who_is_behind_a_wall() {
    let mut s = session();
    let cam = s.camera();
    let close = cam.position + cam.forward() * 1.0;
    spawn_test_puppet(&mut s, 90, close);

    let_enemies_react(&mut s);
    s.update(&PlayInput::default(), DT);
    let after_first_hit = s.health();
    assert!(after_first_hit < crate::player::NOMINAL_HEALTH, "seen: hit");

    // Out through the north wall (z = 10), well away from the puppet.
    s.mode = Mode::Fly;
    s.camera.set_position(Vec3::new(0.0, 1.5, 15.0));
    run(&mut s, &PlayInput::default(), 5.0);
    assert_eq!(
        s.health(),
        after_first_hit,
        "no damage once the wall is between them"
    );
}

// ---- barrier fields (T09-081) ---------------------------------------------------------------

/// An enabled barrier field really stops the walking player, and a script's `Disable` really lets
/// them through (the whole path: the session's walker step, the field's own state, the macro
/// command).
#[test]
fn an_enabled_barrier_stops_the_player_and_a_disabled_one_lets_them_through() {
    use crate::macros::MacroValue;

    let mut s = session();
    let field = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 2.0])),
        ..Record::new(1, "SBarrierFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SBarrierFieldEntity", "en_bCustom", RecordValue::Int(0));
    let report = s.gameplay_mut().spawn_records(&[field]);
    let id = report.entities[0].1.unwrap();
    // A 40 m wide, 6 m tall wall in the plane of its placement (z = 2), across the player's way.
    let (a, b, c, d) = (
        Vec3::new(-20.0, -1.0, 0.0),
        Vec3::new(20.0, -1.0, 0.0),
        Vec3::new(20.0, 6.0, 0.0),
        Vec3::new(-20.0, 6.0, 0.0),
    );
    assert!(
        s.gameplay_mut()
            .set_barrier_triangles(id, vec![[a, b, c], [a, c, d]])
    );

    run(&mut s, &forward(), 2.5);
    assert!(
        s.feet().z > 2.3,
        "stopped in front of the wall at z = 2: {}",
        s.feet()
    );

    let outcome = s
        .gameplay_mut()
        .action_for_test(MacroValue::Entity(id), "Disable", &[]);
    assert!(matches!(outcome, crate::macros::ActionOutcome::Done));
    run(&mut s, &forward(), 1.5);
    assert!(
        s.feet().z < 1.8,
        "walked on through the disabled field: {}",
        s.feet()
    );
}

/// A closed door stops the player, as it stops a puppet; an open one lets the player through. Its
/// colliders were once on the puppets' layer only, so the player walked through a door drawn shut
/// (`1_1_jungle`'s `Door001`).
#[test]
fn a_closed_door_stops_the_player_and_an_open_one_lets_them_through() {
    use crate::macros::MacroValue;

    let mut s = session();
    let feet = s.feet();
    // A door with no model, 2 m wide and 6 m tall: its collider is the box round it.
    let door = Record {
        placement: Some(Transform::from_translation([feet.x, feet.y + 3.0, 2.0])),
        ..Record::new(1, "SDoorEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    // Locked, so that walking into it does not open it.
    .member("SDoorProperties", "13", RecordValue::Int(1))
    .member("SDoorProperties", "8", RecordValue::Float(1.0))
    .member("SDoorProperties", "9", RecordValue::Text("Open".into()));
    let report = s.gameplay_mut().spawn_records(&[door]);
    let id = report.entities[0].1.unwrap();
    s.gameplay_mut().set_door_collision(true);
    s.gameplay_mut()
        .set_door_collider_half_extents(id, Vec3::new(1.0, 3.0, 0.15));

    run(&mut s, &forward(), 2.5);
    assert!(
        s.feet().z > 2.3,
        "stopped in front of the closed door at z = 2: {}",
        s.feet()
    );

    for action in ["Unlock", "Open"] {
        let outcome = s
            .gameplay_mut()
            .action_for_test(MacroValue::Entity(id), action, &[]);
        assert!(
            matches!(outcome, crate::macros::ActionOutcome::Done),
            "{action}"
        );
    }
    run(&mut s, &PlayInput::default(), 1.5);
    assert!(
        !s.gameplay().door(id).unwrap().blocking(),
        "the door is open"
    );
    run(&mut s, &forward(), 1.5);
    assert!(
        s.feet().z < 1.8,
        "walked on through the open door: {}",
        s.feet()
    );
}

// ---- T09-087: death that hurts ------------------------------------------------------------------

/// Kamikaze's own numbers (`kamikaze.ep`: damage 30, hot spot 2.5, fall-off 6).
fn kamikaze_blast() -> crate::enemy_attacks::DeathExplosion {
    crate::enemy_attacks::DeathExplosion {
        threshold: 0,
        ignore_bullets: false,
        damage: 30.0,
        falloff: 6.0,
        hotspot: 2.5,
        impulse: 0.0,
        up_ratio: 0.0,
    }
}

/// A puppet `distance` metres ahead of the player's feet that explodes when it dies.
fn exploder(s: &mut PlaySession, id: u32, distance: f32) -> ss2_sim::EntityId {
    let mut at = s.feet() + s.camera().forward() * distance;
    at.y = s.feet().y;
    let puppet = passive_puppet(s, id, at);
    s.gameplay.puppet_mut(puppet).unwrap().death = Some(kamikaze_blast());
    puppet
}

/// A puppet that only stands there (no think loop), so nothing but the blast hurts anybody.
fn passive_puppet(s: &mut PlaySession, id: u32, at: Vec3) -> ss2_sim::EntityId {
    let puppet = spawn_test_puppet(s, id, at);
    s.gameplay.puppet_mut(puppet).unwrap().passive = true;
    puppet
}

fn kill(s: &mut PlaySession, id: ss2_sim::EntityId) {
    let hit = projectile::DamageHit {
        impulse: None,
        amount: 1000.0,
        damage_type: DamageType::Bullet,
        dealer: PLAYER_TARGET,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    assert!(s.gameplay.puppet_mut(id).unwrap().receive_damage(hit));
}

#[test]
fn a_puppet_that_explodes_when_it_dies_hurts_the_player_by_the_distance() {
    // Inside the hot spot: the full 30.
    let mut s = session();
    let id = exploder(&mut s, 90, 2.0);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH, "alive: no blast");
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH - 30.0);
    // Half way between the hot spot and the fall-off (4.25 m): about 15 (whole numbers).
    let mut s = session();
    let id = exploder(&mut s, 90, 4.25);
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    let lost = crate::player::NOMINAL_HEALTH - s.health();
    assert!((14.0..=15.0).contains(&lost), "{lost}");
    // Past the fall-off: nothing.
    let mut s = session();
    let id = exploder(&mut s, 90, 7.0);
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
}

#[test]
fn the_blast_is_once_and_only_for_a_puppet_whose_record_explodes() {
    let mut s = session();
    let id = exploder(&mut s, 90, 2.0);
    kill(&mut s, id);
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH - 30.0, "once");
    // No death record: it just dies.
    let mut s = session();
    let at = s.feet() + s.camera().forward() * 2.0;
    let id = passive_puppet(&mut s, 91, at);
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    // A threshold the damage taken does not reach: it dies without exploding.
    let mut s = session();
    let id = exploder(&mut s, 92, 2.0);
    s.gameplay
        .puppet_mut(id)
        .unwrap()
        .death
        .as_mut()
        .unwrap()
        .threshold = 5000;
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
}

/// T09-140: the original's range-damage ray meets the level and props, not characters.
#[test]
fn a_character_in_the_way_does_not_stop_the_blast() {
    let lost = |with_blocker: bool| {
        let mut s = session();
        let id = exploder(&mut s, 90, 4.0);
        // A second puppet next to the exploder, on the line from the blast to every point of the
        // player's body (the lines have hardly spread apart yet there).
        let mut at = s.feet() + s.camera().forward() * 3.2;
        at.y = s.feet().y + 0.3;
        let blocker = with_blocker.then(|| passive_puppet(&mut s, 93, at));
        if let Some(blocker) = blocker {
            s.gameplay.puppet_mut(blocker).unwrap().health = 1000.0;
        }
        kill(&mut s, id);
        s.update(&PlayInput::default(), DT);
        if let Some(blocker) = blocker {
            let health = s.gameplay.puppet(blocker).unwrap().health;
            assert!(health < 1000.0, "it is in range and hurt too");
        }
        crate::player::NOMINAL_HEALTH - s.health()
    };
    assert!(lost(false) > 0.0);
    assert_eq!(lost(true), lost(false));
}

#[test]
fn the_blast_hurts_the_neighbours_but_not_the_exploder() {
    let mut s = session();
    let id = exploder(&mut s, 90, 5.5);
    let mut at = s.feet() + s.camera().forward() * 5.5 + Vec3::X * 1.0;
    at.y = s.feet().y;
    let near = passive_puppet(&mut s, 94, at);
    s.gameplay.puppet_mut(near).unwrap().health = 1000.0;
    kill(&mut s, id);
    s.update(&PlayInput::default(), DT);
    let hurt = s.gameplay.puppet(near).map(|p| p.health);
    // Inside the hot spot, 30, and an enemy hurt by an enemy takes it six times over
    // (`gpp_bEnemiesCanFightEachother`, `ggp_fEnemyVSEnemyDamageMultiplier` 6).
    assert_eq!(hurt, Some(1000.0 - 180.0), "a neighbour takes 6 x 30");
}

// ---- T09-113: the geometry of an attack ----------------------------------------------------------

use crate::aim::{AimGraph, AimSpec, ShotAim};
use crate::model_attach::Placement;
use crate::projectile::ProjectileId;

/// A puppet 12 m ahead of the player, turned to face them, and the id of the first projectile a
/// shot from it makes.
fn shooter_facing_the_player(s: &mut PlaySession, id: u32) -> ss2_sim::EntityId {
    let cam = s.camera();
    let at = cam.position + cam.forward() * 12.0 - Vec3::Y * 1.6;
    let who = spawn_test_puppet(s, id, at);
    let puppet = s.gameplay.puppet_mut(who).unwrap();
    puppet.model_transform *= ss2_core::math::Mat4::from_rotation_y(std::f32::consts::PI);
    who
}

fn flat_class(speed: f32) -> ProjectileClass {
    test_projectile(5.0, speed)
}

#[test]
fn a_shot_leaves_from_its_attachment_taken_through_the_puppets_model() {
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 100);
    let model = s.gameplay.puppet(who).unwrap().model_transform;
    let place = Placement::new(Vec3::new(0.5, 1.7, -0.4), Quat::IDENTITY);
    let aim = ShotAim {
        origin: Some(place),
        ..ShotAim::STAND_IN
    };
    s.fire_enemy_shot(who, EnemyShot::Projectile(flat_class(40.0), 1), aim);
    let spawned = s
        .projectiles()
        .positions()
        .next()
        .expect("a projectile left");
    let want = model.transform_point3(place.position);
    assert!((spawned - want).length() < 1e-4, "{spawned:?} {want:?}");
    // With no attachment known it leaves from the puppet's eye.
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 101);
    s.fire_enemy_shot(
        who,
        EnemyShot::Projectile(flat_class(40.0), 1),
        ShotAim::STAND_IN,
    );
    let spawned = s.projectiles().positions().next().unwrap();
    let eye = s.gameplay.puppet(who).unwrap().position + Vec3::Y * s.ai_profile().eye_height;
    assert!((spawned - eye).length() < 1e-4);
}

/// T09-945: a muzzle that sticks through the floor (or a wall) has the projectile burst there.
#[test]
fn an_enemy_s_projectile_made_behind_something_bursts_on_it_at_once() {
    let left_after_a_step = |height: f32| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 100);
        let place = Placement::new(Vec3::new(0.0, height, -0.4), Quat::IDENTITY);
        let aim = ShotAim {
            origin: Some(place),
            ..ShotAim::STAND_IN
        };
        s.fire_enemy_shot(who, EnemyShot::Projectile(flat_class(10.0), 1), aim);
        assert_eq!(s.projectiles().len(), 1, "it leaves");
        s.update(&PlayInput::default(), DT);
        s.projectiles().len()
    };
    assert_eq!(left_after_a_step(1.7), 1, "a free muzzle");
    assert_eq!(left_after_a_step(-0.5), 0, "under the floor");
}

#[test]
fn a_projectile_is_aimed_at_the_player_and_leads_him_by_the_blasts_prediction() {
    let aim_for = |prediction: f32| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 102);
        // The player runs sideways at 6 m/s.
        s.walker.velocity = Vec3::new(6.0, 0.0, 0.0);
        let spec = AimSpec {
            prediction,
            ..AimSpec::STAND_IN
        };
        s.fire_enemy_shot(
            who,
            EnemyShot::Projectile(flat_class(40.0), 1),
            ShotAim {
                spec,
                ..ShotAim::STAND_IN
            },
        );
        let v = s.projectiles().velocity(ProjectileId(0)).unwrap();
        let at = s.projectiles().positions().next().unwrap();
        (v, s.shoot_target() - at)
    };
    let (v0, to_him) = aim_for(0.0);
    assert!((v0.length() - 40.0).abs() < 1e-3, "{}", v0.length());
    assert!(
        v0.normalize().dot(to_him.normalize()) > 0.9999,
        "straight at him"
    );
    let (v1, _) = aim_for(1.0);
    assert!(v1.x > v0.x + 1.0, "led to the side he runs: {v0:?} {v1:?}");
}

#[test]
fn a_shot_the_solver_cannot_place_fires_nothing() {
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 103);
    // He runs away at 50 m/s from a 40 m/s shot that leads him fully.
    s.walker.velocity = Vec3::new(0.0, 0.0, -50.0);
    let spec = AimSpec {
        prediction: 1.0,
        ..AimSpec::STAND_IN
    };
    s.fire_enemy_shot(
        who,
        EnemyShot::Projectile(flat_class(40.0), 1),
        ShotAim {
            spec,
            ..ShotAim::STAND_IN
        },
    );
    assert_eq!(s.projectiles().len(), 0);
}

#[test]
fn the_miss_graph_walks_a_burst_of_bullets_off_the_player() {
    // Ten metres, shooter facing the player: the first shot of the burst (ratio 0) misses by 3 m up
    // at the scatter distance (a rising angle), the last (ratio 1) is dead on.
    let hits = |ratio: f32| {
        let mut s = session();
        let cam = s.camera();
        let at = cam.position + cam.forward() * 10.0 - Vec3::Y * 1.6;
        let who = spawn_test_puppet(&mut s, 104, at);
        s.gameplay.puppet_mut(who).unwrap().model_transform *=
            ss2_core::math::Mat4::from_rotation_y(std::f32::consts::PI);
        let spec = AimSpec {
            up_down_graph: Some(AimGraph::linear(&[(0.0, 3.0), (1.0, 0.0)])),
            decline_pitch: 90.0,
            ..AimSpec::STAND_IN
        };
        let shot = crate::enemy_bullets::BulletShot {
            count: 1,
            damage: 7.0,
            damage_type: DamageType::Bullet,
            kind: crate::enemy_bullets::BulletKind::RayStaticTrail,
            velocity: 80.0,
            reach: 160.0,
        };
        s.fire_enemy_shot(
            who,
            EnemyShot::Bullets(shot),
            ShotAim {
                spec,
                ratio,
                origin: None,
                pitch: 0.0,
            },
        );
        s.health() < crate::player::NOMINAL_HEALTH
    };
    assert!(!hits(0.0), "the first shot of a burst misses");
    assert!(hits(1.0), "the last is on target");
}

#[test]
fn a_blow_hurts_as_a_punch_dealt_by_the_puppet_and_kicks_along_its_launch_direction() {
    use crate::enemy_attacks::Blow;
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 105);
    let blow = Blow {
        radius: 3.0,
        origin: None,
        damage_type: DamageType::Punch,
        kick_impulse: 2000.0,
        launch_heading: 0.0,
        launch_pitch: 0.0,
        environment_damage: None,
    };
    let before = s.walker.velocity;
    s.land_enemy_blow(who, 15.9, AttackGeometry::Blow(blow));
    assert_eq!(
        s.health(),
        crate::player::NOMINAL_HEALTH - 15.0,
        "truncated"
    );
    // The puppet faces +Z (towards the player): heading 0, pitch 0 pushes along its front.
    let push = s.walker.velocity - before;
    assert!(
        (push.z - 20.0).abs() < 1e-3 && push.x.abs() < 1e-3 && push.y.abs() < 1e-3,
        "{push:?}"
    );
    // A positive pitch lifts it.
    let lifted = Blow {
        launch_pitch: 45.0,
        ..blow
    };
    let before = s.walker.velocity;
    s.land_enemy_blow(who, 1.0, AttackGeometry::Blow(lifted));
    assert!((s.walker.velocity - before).y > 2.0);
}

/// T09-928: what cannot hurt an invulnerable player does not throw him either, a blow or a boss's kick.
#[test]
fn nothing_throws_an_invulnerable_player() {
    use crate::enemy_attacks::Blow;
    let thrown = |prepare: fn(&mut PlaySession)| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 105);
        prepare(&mut s);
        let before = s.walker.velocity;
        s.land_enemy_blow(
            who,
            1.0,
            AttackGeometry::Blow(Blow {
                radius: 3.0,
                kick_impulse: 2000.0,
                ..Blow::STAND_IN
            }),
        );
        let by_blow = (s.walker.velocity - before).length();
        let before = s.walker.velocity;
        s.gameplay.boss_kicks_player(0, 1.0, Vec3::X * 20.0);
        s.step_hazards(0.0);
        (by_blow, (s.walker.velocity - before).length())
    };
    let (blow, kick) = thrown(|_| {});
    assert!(blow > 10.0 && kick > 10.0, "{blow} {kick}");
    let shielded = thrown(|s| {
        let now = s.stats().time;
        s.power_ups
            .receive(PowerUpIndex::Invulnerability, now, false);
    });
    assert_eq!(shielded, (0.0, 0.0));
    assert_eq!(thrown(|s| s.cheat_god = true), (0.0, 0.0));
}

/// T09-880: a guided shot is not told whom it was fired at. It looks for him itself, a search period after
/// its launch, and finds him only once he is within its seeking distance.
#[test]
fn an_enemy_s_guided_shot_looks_for_the_player_itself() {
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 107);
    let mut class = flat_class(20.0);
    class.homing = true;
    class.seeking_angular_velocity_deg = 90.0;
    class.min_power_seeking_ratio = 1.0;
    class.seek.frequency = 0.1;
    class.seek.cone_deg = 30.0;
    class.seek.max_distance = 6.0;
    s.fire_enemy_shot(who, EnemyShot::Projectile(class, 1), ShotAim::STAND_IN);
    let id = s.projectiles().views().next().expect("it left").id;
    assert_eq!(s.projectiles().homing_target(id), None, "none is given");
    let mut found_at = None;
    for _ in 0..60 {
        let Some(at) = s.projectiles().position(id) else {
            break;
        };
        if s.projectiles().homing_target(id).is_some() {
            found_at = Some(at.distance(s.camera().position));
            break;
        }
        s.update(&PlayInput::default(), DT);
    }
    let found_at = found_at.expect("it finds him on its way");
    assert!((2.0..=6.0).contains(&found_at), "found at {found_at} m");
}

/// T09-884: a leap's touch lands on the one it touched, whoever that is, once, and on nobody else.
#[test]
fn a_leap_hurts_whom_it_touched_and_not_the_foe_it_was_meant_for() {
    use crate::enemy_attacks::Blow;
    use crate::foe::Foe;
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 105);
    let beside = s.gameplay.puppet(who).unwrap().position + Vec3::X * 1.2;
    let other = spawn_test_puppet(&mut s, 106, beside);
    s.gameplay.puppet_mut(who).unwrap().blackboard.foe = Some(Foe::Player(0));
    s.gameplay.puppet_mut(other).unwrap().max_health = 1000.0;
    s.gameplay.puppet_mut(other).unwrap().health = 1000.0;
    let two = PlayerSlot(1);
    assert!(s.seat_player(two, "Two"));
    s.step_seats(&[(two, crate::coop::NetInput::default())], 1.0 / 60.0);
    for _ in 0..200 {
        s.step_seats(&[], 1.0 / 60.0);
    }
    s.foe_slots = vec![PlayerSlot(0), two];
    let healths = |s: &mut PlaySession| {
        let mut of = |slot| s.as_player(slot, |s| s.health()).unwrap();
        let players = [of(PlayerSlot(0)), of(two)];
        (players, s.gameplay.puppet(other).unwrap().health)
    };
    let touch = |s: &mut PlaySession, by| {
        let geometry = AttackGeometry::Touch {
            by,
            blow: Blow::STAND_IN,
        };
        s.take_enemy_attack(&crate::ai::AttackEvent {
            attacker: who,
            kind: AttackKind::Melee { damage: 10.0 },
            geometry,
        });
    };
    let ([first, second], enemy) = healths(&mut s);
    touch(&mut s, Foe::Player(1));
    assert_eq!(healths(&mut s), ([first, second - 10.0], enemy));
    touch(&mut s, Foe::Puppet(other));
    // Six times as much between two evil characters, of which two players leave two thirds.
    assert_eq!(healths(&mut s), ([first, second - 10.0], enemy - 40.0));
    touch(&mut s, Foe::Player(0));
    assert_eq!(
        healths(&mut s),
        ([first - 10.0, second - 10.0], enemy - 40.0)
    );
}

/// T09-822: an enemy's own swing lands on whoever its sphere meets, not on its foe alone.
#[test]
fn an_enemys_blow_hits_the_other_enemy_beside_it_as_well_as_the_player() {
    use crate::enemy_attacks::Blow;
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 105);
    let beside = s.gameplay.puppet(who).unwrap().position + Vec3::X * 1.2;
    let other = spawn_test_puppet(&mut s, 106, beside);
    s.gameplay.puppet_mut(who).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(0));
    s.gameplay.puppet_mut(other).unwrap().max_health = 1000.0;
    s.gameplay.puppet_mut(other).unwrap().health = 1000.0;
    let reach = s.gameplay.puppet(who).unwrap().position.distance(s.feet()) + 1.0;
    let blow = Blow {
        radius: reach,
        origin: Some(crate::model_attach::Placement {
            position: Vec3::ZERO,
            rotation: ss2_core::math::Quat::IDENTITY,
        }),
        ..Blow::STAND_IN
    };
    let before = s.health();
    s.land_enemy_blow(who, 10.0, AttackGeometry::Blow(blow));
    assert_eq!(s.health(), before - 10.0, "the player, once");
    // Six times as much between two evil characters.
    assert_eq!(s.gameplay.puppet(other).unwrap().health, 940.0);
}

/// T09-822: one blast is taken by every player inside it, once each.
#[test]
fn an_enemys_blow_hits_every_player_in_its_reach() {
    use crate::enemy_attacks::Blow;
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 105);
    let two = PlayerSlot(1);
    assert!(s.seat_player(two, "Two"));
    s.step_seats(&[(two, crate::coop::NetInput::default())], 1.0 / 60.0);
    for _ in 0..200 {
        s.step_seats(&[], 1.0 / 60.0);
    }
    s.gameplay.puppet_mut(who).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(0));
    let health = |s: &mut PlaySession, slot| s.as_player(slot, |s| s.health()).unwrap();
    let before = [health(&mut s, PlayerSlot(0)), health(&mut s, two)];
    let blow = Blow {
        radius: 100.0,
        origin: Some(crate::model_attach::Placement {
            position: Vec3::ZERO,
            rotation: ss2_core::math::Quat::IDENTITY,
        }),
        ..Blow::STAND_IN
    };
    s.land_enemy_blow(who, 10.0, AttackGeometry::Blow(blow));
    let after = [health(&mut s, PlayerSlot(0)), health(&mut s, two)];
    assert_eq!(after, [before[0] - 10.0, before[1] - 10.0]);
}

/// A session whose player stands, or crouches down.
fn session_posed(crouch: bool) -> PlaySession {
    let mut s = session();
    let input = PlayInput {
        crouch,
        ..PlayInput::default()
    };
    run(&mut s, &input, 0.5);
    let low = s.player_hull().height < crate::player_hull::PLAYER_HULL_HEIGHT;
    assert_eq!(low, crouch);
    s
}

/// T09-885: an enemy aims as high over the feet of a crouched player as of a standing one, so that crouching gets him
/// out of the way of most of a shot.
#[test]
fn an_enemy_s_shot_goes_as_high_over_a_crouched_player_as_over_a_standing_one() {
    use crate::player_hull::{PLAYER_HULL_CROUCH_HEIGHT, PLAYER_SHOOT_TARGET};
    for crouch in [false, true] {
        let mut s = session_posed(crouch);
        let who = shooter_facing_the_player(&mut s, 100);
        s.fire_enemy_shot(
            who,
            EnemyShot::Projectile(flat_class(40.0), 1),
            ShotAim::STAND_IN,
        );
        let shot = s.projectiles().views().next().expect("a shot");
        let to = s.feet() - shot.position;
        let time = to.x.hypot(to.z) / shot.velocity.x.hypot(shot.velocity.z);
        let height = (shot.position + shot.velocity * time).y - s.feet().y;
        assert!((height - PLAYER_SHOOT_TARGET).abs() < 0.01, "{height}");
        // No lower than the top of a crouched player.
        assert!(height > PLAYER_HULL_CROUCH_HEIGHT - 0.01, "{height}");
    }
}

/// T09-885: what the enemies look at to see a player stays up when he ducks: nothing low hides him.
#[test]
fn a_crouched_player_is_looked_for_where_a_standing_one_would_be() {
    for crouch in [false, true] {
        let mut s = session_posed(crouch);
        let hunted = s.huntable_players();
        let height = hunted[0].1.y - s.feet().y;
        assert!((height - 1.755).abs() < 0.01, "{height}");
    }
}

/// T09-868: a character that shoots while its body is turned away (a tank driving round the player) hits him: the
/// shot may bend from where the barrel points on the turned upper body, not from where the body faces.
#[test]
fn a_shot_bends_from_where_its_barrel_points() {
    // How far from the player the shot of a shooter goes that stands `aside` degrees off him with its barrel turned
    // `back` of them.
    let off = |aside: f32, back: f32| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 100);
        let target = s.shoot_target();
        let puppet = s.gameplay.puppet_mut(who).unwrap();
        puppet.model_transform *= ss2_core::math::Mat4::from_rotation_y(aside.to_radians());
        let aim = ShotAim {
            spec: crate::aim::AimSpec {
                decline_heading: 45.0,
                decline_pitch: 45.0,
                ..crate::aim::AimSpec::STAND_IN
            },
            origin: Some(Placement::new(
                Vec3::new(0.0, 1.6, 0.0),
                Quat::from_rotation_y(-back.to_radians()),
            )),
            ..ShotAim::STAND_IN
        };
        s.fire_enemy_shot(who, EnemyShot::Projectile(flat_class(40.0), 1), aim);
        let view = s.projectiles().views().next().expect("shot");
        view.velocity
            .angle_between(target - view.position)
            .to_degrees()
    };
    assert!(off(90.0, 60.0) < 1.0, "{}", off(90.0, 60.0));
    // A barrel that stays with the body does not get there.
    assert!(off(90.0, 0.0) > 40.0);
    assert!(off(170.0, 60.0) > 50.0);
}

/// T09-868: a character's look follows its foe as it turns, and with it the angle its upper body takes; a rider's and a
/// dead one's do not.
#[test]
fn a_character_looks_at_its_foe_while_its_body_is_turned_away() {
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 100);
    let hull = s.hit_hull();
    s.gameplay.set_player_hull(0, hull);
    let limits = crate::spine_look::LookLimits {
        max_heading: 1.0,
        max_pitch: 0.5,
        speed: std::f32::consts::FRAC_PI_2,
    };
    let puppet = s.gameplay.puppet_mut(who).unwrap();
    puppet.model_transform *= ss2_core::math::Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_2);
    puppet.blackboard.foe = Some(crate::foe::Foe::Player(0));
    puppet.body = Some(crate::puppet_body::PuppetBody {
        health_bar: Default::default(),
        stretch: 1.0,
        view_origin: Vec3::Y * 1.6,
        view_sitting: None,
        pose_heights: None,
        shoot_target: Vec3::Y,
        max_health: None,
        healing: None,
        kick: None,
        forces_piercing_to_explode: false,
        piercing_resilience: 1.0,
        bones_move_hulls: false,
        look: Some(limits),
    });
    let mut bends = Vec::new();
    for tick in 0..=60 {
        s.gameplay.turn_looks(tick as f32 / 30.0);
        let puppet = s.gameplay.puppet(who).unwrap();
        let (_, rotation, _) = puppet.model_transform.to_scale_rotation_translation();
        let body = crate::facing::heading_of(rotation * Vec3::NEG_Z);
        bends.push(puppet.look.unwrap().aiming(&limits, body).bend.0);
    }
    assert_eq!(bends[0], 0.0, "ahead at first");
    assert!((bends[6] - 0.2 * limits.speed).abs() < 0.02, "{}", bends[6]);
    assert!((bends[60] - 1.0).abs() < 1e-5, "no farther than its limit");
    s.gameplay.puppet_mut(who).unwrap().fixed_mount = true;
    s.gameplay.turn_looks(2.1);
    assert_eq!(s.gameplay.puppet(who).unwrap().look, None);
}

/// T09-868: an enemy that its own shot kills, or another enemy's, gives nobody a score. It is one of the level's kills
/// all the same, and a dead friend is not (T09-941).
#[test]
fn an_enemy_killed_by_an_enemys_blast_gives_the_player_no_score() {
    let score = |by_player: bool, alignment| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 100);
        let puppet = s.gameplay.puppet_mut(who).unwrap();
        puppet.kill_score = 50;
        puppet.health = 10.0;
        puppet.alignment = alignment;
        let (own, at) = (puppet.target_id(), puppet.position + Vec3::Y);
        s.projectiles.spawn(ProjectileSpawn {
            class: splash_class(400.0, 1.0, 0.03),
            position: at,
            direction: Vec3::Y,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: if by_player { PLAYER_TARGET } else { own },
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        for _ in 0..5 {
            s.update(&PlayInput::default(), DT);
        }
        assert!(s.gameplay.puppet(who).is_none_or(|p| !p.alive), "killed");
        (s.game_mode().score() > 0, s.stats().kills)
    };
    assert_eq!(score(true, crate::entities::Alignment::Evil), (true, 1));
    assert_eq!(score(false, crate::entities::Alignment::Evil), (false, 1));
    assert_eq!(score(false, crate::entities::Alignment::Good).1, 0);
}

/// T09-943: one of its own kind does not hurt an enemy with a hit, but with the blast around it.
#[test]
fn the_blast_of_its_own_kind_hurts_an_enemy() {
    let lost = |direct: f32, area: f32| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 100);
        let puppet = s.gameplay.puppet_mut(who).unwrap();
        puppet.health = 1000.0;
        let brother = crate::projectile::TargetId(500);
        puppet.kin = std::sync::Arc::new([brother].into());
        let (target, position) = (puppet.target_id(), puppet.position);
        let explosion = Explosion {
            push: None,
            position,
            owner: brother,
            direct_hit: Some(crate::projectile::DirectHit { target }),
            direct_damage: direct,
            area_damage: area,
            damage_hotspot: 4.0,
            damage_falloff: 10.0,
            damage_type: DamageType::Impact,
            range_damage_owner_multiplier: 1.0,
            direct_damage_owner_multiplier: 1.0,
            shooter: 0,
        };
        let mut targets = s.gameplay.damage_targets_mut();
        crate::projectile::apply_explosion(&explosion, &s.physics, &mut targets);
        drop(targets);
        1000.0 - s.gameplay.puppet(who).unwrap().health
    };
    assert_eq!(lost(50.0, 0.0), 0.0);
    assert!(lost(0.0, 50.0) > 0.0);
    assert_eq!(lost(50.0, 50.0), lost(0.0, 50.0));
}

/// T09-944: a grenade that comes back bursts on the player who fired it, once it has flown for the
/// half second in which it ignores him, and hurts who stands beside him.
#[test]
fn a_grenade_that_comes_back_bursts_on_its_owner() {
    let burst_after = |ignored: f32| {
        let mut s = session();
        s.update(&PlayInput::default(), DT);
        s.spawn_protection = 0.0;
        let chest = s.feet() + Vec3::Y;
        let other = spawn_test_puppet(&mut s, 30, chest + Vec3::X * 3.5);
        s.gameplay.puppet_mut(other).unwrap().health = 1000.0;
        s.projectiles.spawn(ProjectileSpawn {
            class: ProjectileClass {
                ignore_launcher_period: ignored,
                explodes_on_first_touch: false,
                explodes_on_puppets: true,
                direct_damage: Pair::flat(50.0),
                direct_damage_owner_multiplier: 0.2,
                ..splash_class(100.0, 0.1, 5.0)
            },
            // Slowly back to him.
            position: chest - Vec3::Z * 2.0,
            direction: Vec3::Z,
            launch_velocity: Some(5.0),
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: PLAYER_TARGET,
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 100,
        });
        let _ = s.take_player_hits();
        for _ in 0..30 {
            s.update(&PlayInput::default(), DT);
        }
        let hurt = s.gameplay.puppet(other).unwrap().health < 1000.0;
        // What came from where the grenade did; the other one strikes back.
        let hits = s.take_player_hits().into_iter();
        let of_grenade = hits.filter(|h| h.towards_source.is_some_and(|d| d.z < -0.9));
        (of_grenade.map(|h| h.amount).sum::<f32>(), hurt)
    };
    // 50 x 0.2 for the touch and 100 x 0.1 for the blast.
    assert_eq!(burst_after(0.1), (20.0, true));
    assert_eq!(burst_after(2.0), (0.0, false), "still ignored");
}

// ---- T09-015: weapons ----------------------------------------------------------------------

/// A player-owned shell that blows up where it is after `life` seconds: `area` splash at the blast
/// centre with the rocket's own hot spot 4 and fall-off 10, and `owner_multiplier` on the
/// splash that reaches the owner.
fn splash_class(area: f32, owner_multiplier: f32, life: f32) -> ProjectileClass {
    ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        life_time: life,
        ignore_launcher_period: 0.0,
        area_damage: Pair::flat(area),
        damage_hotspot: Pair::flat(4.0),
        damage_falloff: Pair::flat(10.0),
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: owner_multiplier,
        ..test_projectile(0.0, 1.0)
    }
}

fn launch_from_player(s: &mut PlaySession, class: ProjectileClass, ahead: f32) {
    let cam = s.camera();
    s.projectiles.spawn(ProjectileSpawn {
        class,
        position: cam.position + cam.forward() * ahead,
        direction: cam.forward(),
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: PLAYER_TARGET,
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
}

/// The player's own splash reaches the player, scaled by the file's own owner multiplier: a rocket
/// (0.5) bursting 3 m away, inside the 4 m hot spot, costs half of its 80 area damage; the same
/// burst 20 m away, beyond the fall-off radius (10 m), costs nothing.
#[test]
fn a_rocket_bursting_next_to_the_player_hurts_by_half_and_far_away_not_at_all() {
    let mut s = session();
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    launch_from_player(&mut s, splash_class(80.0, 0.5, 0.03), 3.0);
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.projectiles().len(), 0, "burst");
    assert_eq!(
        (s.health(), s.armor()),
        (crate::player::NOMINAL_HEALTH - 40.0, 0.0),
        "0.5 x 80 at the centre of the hot spot"
    );

    let mut far = session();
    launch_from_player(&mut far, splash_class(80.0, 0.5, 0.03), 20.0);
    for _ in 0..5 {
        far.update(&PlayInput::default(), DT);
    }
    assert_eq!(far.projectiles().len(), 0, "burst");
    assert_eq!(far.health(), crate::player::NOMINAL_HEALTH, "out of reach");
}

/// A burst at the edge of the fall-off hurts in proportion: 9 m away is 5 m past the hot spot, half
/// way through the 10 m fall-off, so half of 80, then half again for the owner.
#[test]
fn the_player_s_splash_damage_falls_off_with_distance_like_anyone_s() {
    let mut s = session();
    launch_from_player(&mut s, splash_class(80.0, 0.5, 0.03), 7.0);
    for _ in 0..5 {
        s.update(&PlayInput::default(), DT);
    }
    let lost = crate::player::NOMINAL_HEALTH - s.health();
    assert!((lost - 20.0).abs() < 1.5, "lost {lost}, expected about 20");
}

/// T09-015: the Serious Bomb kills every living puppet in one go, and each kill is scored.
#[test]
fn the_serious_bomb_kills_every_living_puppet_and_scores_each() {
    let mut s = session();
    let cam = s.camera();
    for (i, off) in [2.0f32, 4.0, 6.0].iter().enumerate() {
        spawn_test_puppet(&mut s, 10 + i as u32, cam.position + cam.forward() * *off);
    }
    assert_eq!(s.gameplay.puppet_count(), 3);
    assert_eq!(s.stats().kills, 0);
    assert_eq!(s.explode_serious_bomb(), 3);
    assert_eq!(s.gameplay.puppet_count(), 0);
    assert_eq!(s.stats().kills, 3);
    assert_eq!(s.explode_serious_bomb(), 0, "nothing left to kill");
    // T09-326: every bomb set off is counted, and the count is saved with the game.
    assert_eq!(s.serious_bombs_used(), 2);
    let bytes = s.save_state().expect("encodes");
    let mut loaded = session();
    loaded.load_state(&bytes).expect("loads");
    assert_eq!(loaded.serious_bombs_used(), 2);
}

/// T09-015: a flame that hits a puppet leaves it burning: the 6 heat damage of the hit, then 5 more
/// every second for as long as a flame lasts (4 s), then it goes out.
#[test]
fn a_flame_that_touches_a_puppet_leaves_it_burning_for_five_a_second() {
    let mut s = session();
    let cam = s.camera();
    let id = spawn_test_puppet(&mut s, 30, cam.position + cam.forward() * 4.0);
    let flame = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        damage_type: DamageType::Heat,
        ..test_projectile(6.0, 60.0)
    };
    launch_from_player(&mut s, flame, 0.5);
    let health = |s: &PlaySession| s.gameplay.puppet(id).unwrap().health;
    let start = health(&s);
    for _ in 0..6 {
        s.update(&PlayInput::default(), DT);
    }
    // T09-328: it flew on through the puppet and burst nowhere.
    assert_eq!(s.projectiles().len(), 1, "the flame flew on");
    assert_eq!(start - health(&s), 6.0, "the hit itself");
    assert!(
        s.flames
            .is_burning(s.gameplay.puppet(id).unwrap().target_id())
    );
    // Two and a half seconds on: the increments at 1 s and 2 s have landed (5 each).
    for _ in 0..(2.5 / DT) as usize {
        s.update(&PlayInput::default(), DT);
    }
    let lost = start - health(&s);
    assert!((lost - 16.0).abs() < 0.1, "6 + 2 x 5, got {lost}");
    // After the flame's 4 s it is out, and the total stops growing (the entity itself lives on
    // until 15 s, T09-015l).
    for _ in 0..(8.0 / DT) as usize {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(
        s.flames
            .flame_count(s.gameplay.puppet(id).unwrap().target_id()),
        0
    );
    let total = start - health(&s);
    assert!(
        (6.0 + 5.0 * 3.0..=6.0 + 5.0 * 4.0).contains(&total),
        "total {total}"
    );
}

/// T07-065: a flame that touches water goes out (no burst, no damage); one fired in the dry flies on.
#[test]
fn a_flame_goes_out_on_touching_water() {
    let flame = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        damage_type: DamageType::Heat,
        ..test_projectile(6.0, 60.0)
    };
    // Fired from under the surface (the camera at 1.7 m, the water 4 m deep).
    let mut s = flooded(4.0);
    let cam = s.camera();
    let id = spawn_test_puppet(&mut s, 30, cam.position + cam.forward() * 4.0);
    let start = s.gameplay.puppet(id).unwrap().health;
    launch_from_player(&mut s, flame, 0.5);
    assert_eq!(s.projectiles().len(), 1);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.projectiles().len(), 0, "put out");
    assert!(
        !s.take_combat_fx()
            .iter()
            .any(|e| matches!(e, CombatFx::Burst(_))),
        "no explosion"
    );
    for _ in 0..10 {
        s.update(&PlayInput::default(), DT);
    }
    assert_eq!(s.gameplay.puppet(id).unwrap().health, start);
    // Over the water it flies on until it lands.
    let mut s = flooded(0.2);
    launch_from_player(&mut s, flame, 0.5);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.projectiles().len(), 1, "still burning");
}

/// T07-065: a puppet standing in water knows how deep it is in it.
#[test]
fn a_puppet_in_water_knows_its_depth() {
    let mut s = flooded(0.8);
    let id = spawn_test_puppet(&mut s, 31, Vec3::new(3.0, 0.0, 3.0));
    let wading = s.gameplay.puppet_wading(id).expect("in the water");
    assert_eq!(wading.surface, 0.8);
    assert!(wading.ratio > 0.1 && wading.ratio < 0.9, "{}", wading.ratio);
    let high = spawn_test_puppet(&mut s, 32, Vec3::new(3.0, 5.0, 3.0));
    assert!(s.gameplay.puppet_wading(high).is_none(), "high and dry");
    let mut dry = session();
    let id = spawn_test_puppet(&mut dry, 33, Vec3::new(3.0, 0.0, 3.0));
    assert!(dry.gameplay.puppet_wading(id).is_none());
}

/// T09-015: a zoomed sniper bullet does four times the damage of an unzoomed one in single player
/// (300 against 75), through the same shot path; other weapons ignore the zoom; the zoom narrows
/// the rendered view by its multiplier.
#[test]
fn a_zoomed_sniper_bullet_hits_four_times_as_hard_and_the_view_narrows() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let lost = |zoomed: bool, weapon: u16| {
        let mut s = session();
        let cam = s.camera();
        let id = spawn_test_puppet(&mut s, 5, cam.position + cam.forward() * 3.0);
        s.gameplay.puppet_mut(id).unwrap().health = 5000.0;
        let before = s.gameplay.puppet(id).unwrap().health;
        if zoomed {
            s.set_sniper_zoom(0.25, 4.0);
        }
        let mut none: [&mut dyn DamageTarget; 0] = [];
        s.fire_weapon_shot(weapon, 0.0, 1, false, &vfs, &mut none)
            .unwrap();
        before - s.gameplay.puppet(id).map_or(before, |p| p.health)
    };
    let plain = lost(false, 13);
    let zoomed = lost(true, 13);
    assert!(plain > 0.0, "the bullet hit");
    assert_eq!(zoomed, plain * 4.0, "{plain} -> {zoomed}");
    assert_eq!(lost(true, 12), lost(false, 12), "the Colt ignores the zoom");

    let mut s = session();
    let fov = |s: &PlaySession| match s.rendered_camera(16.0 / 9.0).projection {
        Projection::Perspective { fov_y, .. } => fov_y,
        other => panic!("{other:?}"),
    };
    let full = fov(&s);
    s.set_sniper_zoom(0.25, 4.0);
    assert!((fov(&s) - full * 0.25).abs() < 1e-5);
    s.set_sniper_zoom(f32::NAN, 0.0);
    assert_eq!(fov(&s), full, "garbage is read as not zoomed");
}

// ---- what touches the player's hull ---------------------------------------------------------

/// A projectile of a puppet flying level past the player at `height` above its feet.
fn shot_past(s: &mut PlaySession, height: f32) {
    let cam = s.camera();
    let at = s.feet() + Vec3::Y * height;
    s.projectiles.spawn(ProjectileSpawn {
        class: test_projectile(30.0, 12.0),
        position: at + cam.forward() * 2.0,
        direction: -cam.forward(),
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(777),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
    for _ in 0..30 {
        s.update(&PlayInput::default(), DT);
    }
}

/// An enemy's shot hits the player's body, not only what passes by its eye: at the shins and the
/// waist, and not over the head.
#[test]
fn an_enemy_projectile_hits_the_player_s_body_from_the_shins_to_the_head() {
    for (height, hit) in [(0.3, true), (1.0, true), (2.1, true), (2.8, false)] {
        let mut s = session();
        run(&mut s, &PlayInput::default(), 0.5);
        shot_past(&mut s, height);
        assert_eq!(
            s.health() < crate::player::NOMINAL_HEALTH,
            hit,
            "at {height} m: health {}",
            s.health()
        );
    }
}

/// A burst of `owner` at `position`: 80 area damage, hot spot 4, fall-off 10, half for the owner.
fn burst(owner: TargetId, position: Vec3) -> Explosion {
    Explosion {
        push: None,
        position,
        owner,
        direct_hit: None,
        direct_damage: 0.0,
        area_damage: 80.0,
        damage_hotspot: 4.0,
        damage_falloff: 10.0,
        damage_type: DamageType::Impact,
        range_damage_owner_multiplier: 0.5,
        direct_damage_owner_multiplier: 1.0,
        shooter: 0,
    }
}

/// The player's own blast is measured to the nearest point of its hull: 7 m over the head (hot
/// spot 4, fall-off 10) is half way down the fall-off, and the owner takes its share of that.
#[test]
fn the_player_s_own_blast_is_measured_to_the_nearest_point_of_its_hull() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let head = s.feet() + Vec3::Y * crate::player_hull::PLAYER_HULL_HEIGHT;
    s.last_explosions = vec![burst(PLAYER_TARGET, head + Vec3::Y * 7.0)];
    s.hurt_player_with_explosions();
    let lost = crate::player::NOMINAL_HEALTH - s.health();
    assert!((lost - 20.0).abs() < 0.5, "lost {lost}");
}

/// T09-142: an enemy's burst reaches the player in full, and no burst reaches through the floor.
#[test]
fn an_enemy_s_burst_splashes_the_player_but_not_through_the_floor() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let feet = s.feet();
    s.last_explosions = vec![burst(TargetId(777), feet - Vec3::Y * 3.0)];
    s.hurt_player_with_explosions();
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH, "under the floor");
    s.last_explosions = vec![burst(TargetId(777), feet + Vec3::new(3.0, 0.5, 0.0))];
    s.hurt_player_with_explosions();
    let lost = crate::player::NOMINAL_HEALTH - s.health();
    assert!((lost - 80.0).abs() < 0.5, "lost {lost}");
}

/// T09-142: an enemy projectile that bursts on the level beside the player hurts it, through the
/// session's own tick.
#[test]
fn an_enemy_projectile_bursting_on_the_level_hurts_a_player_beside_it() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    // Into the floor three metres to the side: it never comes near the player's hull.
    let from = s.feet() + Vec3::new(3.0, 2.0, 0.0);
    let class = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::NONE,
        area_damage: Pair::flat(25.0),
        damage_hotspot: Pair::flat(5.0),
        damage_falloff: Pair::flat(5.0),
        ..test_projectile(0.0, 12.0)
    };
    s.projectiles.spawn(ProjectileSpawn {
        class,
        position: from,
        direction: Vec3::NEG_Y,
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: TargetId(777),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
    run(&mut s, &PlayInput::default(), 0.5);
    assert!(
        s.health() < crate::player::NOMINAL_HEALTH,
        "health {}",
        s.health()
    );
}

/// The puppets keep out of the player's body where it stands, also one shorter than the player's
/// eye is high.
#[test]
fn a_short_puppet_is_kept_out_of_the_player_s_body() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let beside = s.feet() + Vec3::new(0.2, 0.0, 0.0);
    let id = spawn_test_puppet(&mut s, 90, beside);
    s.gameplay.puppet_mut(id).unwrap().hull = crate::hull::Hull {
        radius: 0.45,
        bottom: 0.0,
        top: 1.5,
        reach: 0.45,
    };
    run(&mut s, &PlayInput::default(), 2.0);
    let at = s.gameplay().puppet(id).unwrap().position - s.feet();
    assert!(at.x.hypot(at.z) > 0.7, "still inside the player: {at}");
}

/// T09-142: through the session's tick a lethal killer round the player kills it, and a freezing
/// box it stands in freezes it.
#[test]
fn the_session_runs_the_killers_and_the_freezing_zones() {
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    s.gameplay.insert_zone(crate::hazards::Zone {
        min: Vec3::splat(-500.0),
        max: Vec3::splat(500.0),
        to_local: ss2_core::math::Mat4::IDENTITY,
        healing: false,
    });
    run(&mut s, &PlayInput::default(), 6.0);
    assert!(
        (s.freezing_ratio() - 0.1).abs() < 0.01,
        "{}",
        s.freezing_ratio()
    );
    let at = s.feet();
    let report = s.gameplay.spawn_records(&[ss2_sim::Record {
        placement: Some(ss2_sim::Transform::from_translation(at.to_array())),
        ..ss2_sim::Record::new(991, "SKillerEntity")
    }
    .member(
        "CEntityProperties",
        "4",
        ss2_sim::RecordValue::Text("K".into()),
    )
    .member("CEntity", "1", ss2_sim::RecordValue::Int(991))]);
    s.gameplay.insert_killer(
        report.entities[0].1.expect("spawned"),
        crate::hazards::Killer::new(0, [4.0, 0.0, 0.0]),
    );
    let deaths = s.deaths();
    s.update(&PlayInput::default(), DT);
    assert!(s.deaths() > deaths, "killed");
    assert_eq!(s.freezing_ratio(), 0.0, "a respawn thaws");
}

/// A synthetic evil puppet of `health` points `at`.
fn target_record(at: Vec3, health: i64) -> Record {
    Record {
        placement: Some(Transform::from_translation([at.x, at.y, at.z])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(health))
    .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
    .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
}

/// T09-015g end to end on the retail weapon files: the held trigger drives the saw's own machine
/// ([`PlayerWeapons`]), every firing is a cut through [`PlaySession::fire_weapon_shot`], and a
/// puppet in front loses ten points a ray a cut until it dies; the contacts and the shake follow.
#[test]
fn a_held_saw_cuts_the_enemy_in_front_until_it_dies() {
    use crate::weapon_data::WeaponDataCache;
    use crate::weapon_state::WeaponEvent;
    use crate::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons, starting_weapons};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let eye = s.camera().position;
    let report = s
        .gameplay
        .spawn_records(&[target_record(eye + s.camera().forward() * 2.0, 600)]);
    let id = report.entities[0].1.expect("the puppet spawned");
    s.physics.set_dynamic(s.gameplay.colliders());
    // Its parameter file says what it is made of: only then has the touch a surface.
    s.gameplay.puppet_mut(id).unwrap().params_path = Some("p/target.ep".into());
    let health = |s: &PlaySession| s.gameplay.puppet(id).map(|p| p.health);

    let mut cache = WeaponDataCache::new(false);
    let mut weapons = PlayerWeapons::new(
        starting_weapons(false),
        AutoChangeWeapon::Off,
        0,
        &mut cache,
        &vfs,
    );
    let mut cuts = Vec::new();
    let mut first_cut_at = None;
    let mut shaken = false;
    for step in 0..600u32 {
        // The AI must not walk the target away: nothing but the weapon is stepped.
        s.saw_shake.advance(DT);
        for event in weapons.step(DT, true, &mut cache, &vfs) {
            if let InventoryEvent::Weapon {
                weapon,
                event: WeaponEvent::Fired { count, fire_power },
            } = event
            {
                first_cut_at.get_or_insert(step);
                let before = health(&s);
                let outcome = s
                    .fire_weapon_shot(weapon, fire_power, count, false, &vfs, &mut [])
                    .expect("the saw cuts");
                assert_eq!(outcome.cuts.len(), count as usize);
                let rays = outcome.cuts[0]
                    .hits
                    .iter()
                    .filter(|h| h.target.is_some())
                    .count();
                assert!(rays >= 1, "the target is in front: {:?}", outcome.cuts);
                if let (Some(before), Some(after)) = (before, health(&s)) {
                    assert_eq!(before - after, 10.0 * rays as f32, "ten a ray");
                }
                cuts.push(rays);
                shaken |= s.rendered_camera(1.0).position != s.camera().position;
            }
        }
        if health(&s).is_none() {
            break;
        }
    }
    let first = first_cut_at.expect("it cut") as f32 * DT;
    assert!((0.55..=0.65).contains(&first), "first cut after {first} s");
    assert_eq!(health(&s), None, "dead after {} cuts", cuts.len());
    assert_eq!(s.stats().kills, 1);
    assert!(shaken);
    let contacts = s.take_weapon_contacts();
    assert!(contacts.len() >= cuts.len() - 1, "{}", contacts.len());
    assert_eq!(contacts[0].event, "ChainSaw");
    assert!(s.take_weapon_contacts().is_empty(), "taken once");
    let touches = s
        .take_combat_fx()
        .into_iter()
        .filter(|fx| matches!(fx, crate::combat_fx::CombatFx::Touch { .. }))
        .count();
    assert_eq!(touches, contacts.len(), "the particles get the same");
}

// ---- T04-054: what a fight looks like, as events ------------------------------------------------

/// A class read from a file, as the presentation can look it up.
fn sourced_class(name: &str) -> ProjectileClass {
    ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        source: crate::combat_fx::ProjectileSource::of(name),
        ..test_projectile(6.0, 30.0)
    }
}

#[test]
fn a_projectile_is_seen_while_it_flies_and_its_burst_is_queued_once() {
    use crate::combat_fx::{CombatFx, ProjectileSource};

    let mut s = session();
    launch_from_player(&mut s, sourced_class("a/rocket.ep"), 0.5);
    s.update(&PlayInput::default(), DT);
    let views: Vec<_> = s.projectiles().views().collect();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].source, ProjectileSource::of("A/Rocket.EP"));
    assert!((views[0].velocity.length() - 30.0).abs() < 1e-3);
    assert!(s.take_combat_fx().is_empty(), "nothing burst yet");
    // Into the room's wall.
    run(&mut s, &PlayInput::default(), 2.0);
    assert_eq!(
        s.projectiles().views().count(),
        0,
        "the trail has nothing left to follow"
    );
    let fx = s.take_combat_fx();
    let [CombatFx::Burst(burst)] = fx.as_slice() else {
        panic!("one burst: {fx:?}");
    };
    assert_eq!(burst.id, views[0].id);
    let contact = burst.contact.expect("it touched the wall");
    assert!(contact.collider.is_none(), "the static level");
    assert!(
        contact.normal.dot(burst.direction) < 0.0,
        "the wall faces the shot"
    );
    assert!(s.take_combat_fx().is_empty(), "once");
}

#[test]
fn a_death_that_explodes_is_queued_once_and_a_quiet_death_not_at_all() {
    use crate::combat_fx::CombatFx;

    let mut s = session();
    let loud = exploder(&mut s, 90, 6.0);
    let at = s.feet() + s.camera().forward() * 3.0;
    let quiet = passive_puppet(&mut s, 91, at);
    for id in [loud, quiet] {
        s.gameplay.puppet_mut(id).unwrap().params_path = Some("p/kleer.ep".into());
    }
    kill(&mut s, loud);
    kill(&mut s, quiet);
    run(&mut s, &PlayInput::default(), 0.2);
    let deaths: Vec<_> = s
        .take_combat_fx()
        .into_iter()
        .filter_map(|e| match e {
            CombatFx::Death(d) => Some(d),
            _ => None,
        })
        .collect();
    assert_eq!(deaths.len(), 1, "{deaths:?}");
    assert_eq!(deaths[0].entity, loud);
    assert_eq!(deaths[0].params_path, "p/kleer.ep");
    run(&mut s, &PlayInput::default(), 0.2);
    assert!(s.take_combat_fx().is_empty(), "once");
}

#[test]
fn a_flame_taking_hold_is_queued_and_the_puppet_burns_until_the_flame_is_out() {
    use crate::combat_fx::CombatFx;

    let mut s = session();
    let cam = s.camera();
    let id = spawn_test_puppet(&mut s, 30, cam.position + cam.forward() * 4.0);
    assert!(s.burning_puppets().is_empty());
    let flame = ProjectileClass {
        shot_down: Default::default(),
        piercing: Default::default(),
        damage_type: DamageType::Heat,
        ..test_projectile(6.0, 60.0)
    };
    launch_from_player(&mut s, flame, 0.5);
    for _ in 0..6 {
        s.update(&PlayInput::default(), DT);
    }
    let ignited = s
        .take_combat_fx()
        .into_iter()
        .filter(|e| matches!(e, CombatFx::Ignite { entity, .. } if *entity == id))
        .count();
    assert_eq!(ignited, 1);
    let burning = s.burning_puppets();
    assert_eq!(burning.len(), 1);
    assert_eq!((burning[0].entity, burning[0].flames), (id, 1));
    run(&mut s, &PlayInput::default(), 8.0);
    let burning = s.burning_puppets();
    assert_eq!(burning.len(), 1, "the entity outlives its flame");
    assert_eq!(burning[0].flames, 0, "the flame went out");
    run(&mut s, &PlayInput::default(), 8.0);
    assert!(s.burning_puppets().is_empty(), "the entity is over");
}

/// T09-942: who dies burning burns on as it lies there, and no longer than it does.
#[test]
fn a_body_burns_on_until_it_is_gone() {
    let mut s = session();
    let cam = s.camera();
    let id = spawn_test_puppet(&mut s, 30, cam.position + cam.forward() * 4.0);
    let puppet = s.gameplay.puppet_mut(id).unwrap();
    puppet.health = 1.0;
    let (target, stood) = (puppet.target_id(), puppet.world_from_model().w_axis);
    s.flames.ignite(target, Vec3::Y);
    run(&mut s, &PlayInput::default(), 1.1);
    assert!(s.gameplay.puppet(id).is_none(), "the fire killed it");
    assert_eq!(s.stats().kills, 1);
    let burning = s.burning_puppets();
    assert_eq!(burning.len(), 1);
    assert_eq!((burning[0].entity, burning[0].flames), (id, 1));
    let off = burning[0].transform.w_axis - stood;
    assert!(off.length() < 2.5, "under where it was put: {off}");
    for _ in 0..600 {
        s.update(&PlayInput::default(), DT);
        s.gameplay.tick_corpses(DT);
    }
    assert!(s.burning_puppets().is_empty(), "the body is gone");
    assert!(s.flames.is_empty());
}

#[test]
fn taking_the_effects_or_not_leaves_the_game_the_same() {
    let play = |take: bool| {
        let mut s = session();
        let cam = s.camera();
        let id = spawn_test_puppet(&mut s, 30, cam.position + cam.forward() * 5.0);
        launch_from_player(&mut s, sourced_class("a/rocket.ep"), 0.5);
        let mut trace = Vec::new();
        for _ in 0..90 {
            s.update(&PlayInput::default(), DT);
            if take {
                let _ = s.take_combat_fx();
                let _ = s.burning_puppets();
            }
            trace.push((
                s.health().to_bits(),
                s.gameplay.puppet(id).map(|p| p.health.to_bits()),
                s.projectiles().len(),
                s.feet().to_array().map(f32::to_bits),
            ));
        }
        trace
    };
    assert_eq!(play(true), play(false));
}

#[test]
fn a_session_nobody_watches_does_not_grow() {
    use crate::combat_fx::MAX_QUEUED;

    let mut s = session();
    for _ in 0..MAX_QUEUED + 40 {
        launch_from_player(&mut s, test_projectile(1.0, 30.0), 0.5);
    }
    run(&mut s, &PlayInput::default(), 3.0);
    assert_eq!(s.projectiles().len(), 0);
    assert_eq!(s.take_combat_fx().len(), MAX_QUEUED);
}

/// T09-015h end to end on the retail weapon files: the held trigger drives the beam gun's own
/// machine ([`PlayerWeapons`]), every damage tick goes through [`PlaySession::fire_weapon_shot`]:
/// a puppet ahead loses fourteen points a tick, plasma drains ten a second and once more on
/// release, and a beam into the open queues its miss effect.
#[test]
fn a_held_beam_gun_burns_the_enemy_ahead_and_spends_plasma() {
    use crate::weapon_data::{AmmoKind, WeaponDataCache};
    use crate::weapon_state::WeaponEvent;
    use crate::weapon_switch::{AutoChangeWeapon, InventoryEvent, PlayerWeapons, starting_weapons};

    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");

    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let eye = s.camera().position;
    let report = s
        .gameplay
        .spawn_records(&[target_record(eye + s.camera().forward() * 4.0, 1000)]);
    let id = report.entities[0].1.expect("the puppet spawned");
    s.physics.set_dynamic(s.gameplay.colliders());
    s.gameplay.puppet_mut(id).unwrap().params_path = Some("p/target.ep".into());
    let health = |s: &PlaySession| s.gameplay.puppet(id).map_or(0.0, |p| p.health);

    let mut cache = WeaponDataCache::new(false);
    let mut weapons = PlayerWeapons::new(
        starting_weapons(false),
        AutoChangeWeapon::Off,
        15,
        &mut cache,
        &vfs,
    );
    weapons.ammo_mut().add(AmmoKind::Plasma, 100);
    let mut events = Vec::new();
    let mut hold = |s: &mut PlaySession, weapons: &mut PlayerWeapons, seconds: f32, held: bool| {
        let mut ticks = 0u32;
        for _ in 0..(seconds / DT).round() as u32 {
            for event in weapons.step(DT, held, &mut cache, &vfs) {
                if let InventoryEvent::Weapon { weapon, event } = event {
                    if let WeaponEvent::Fired { count, fire_power } = event {
                        let before = health(s);
                        s.fire_weapon_shot(weapon, fire_power, count, false, &vfs, &mut [])
                            .expect("the beam ticks");
                        if before > 0.0 && health(s) > 0.0 {
                            assert_eq!(before - health(s), 14.0 * count as f32);
                        }
                        ticks += count;
                    }
                    events.push(event);
                }
            }
        }
        ticks
    };

    // 0.25 s of spin-up, then about a second of beam.
    assert_eq!(hold(&mut s, &mut weapons, 0.2, true), 0, "spinning up");
    assert_eq!(health(&s), 1000.0);
    let ticks = hold(&mut s, &mut weapons, 1.05, true);
    assert!((14..=21).contains(&ticks), "{ticks} ticks in a second");
    assert_eq!(health(&s), 1000.0 - 14.0 * ticks as f32);
    let spent = 100 - weapons.ammo().count(AmmoKind::Plasma);
    assert!((7..=10).contains(&spent), "{spent} plasma in a second");
    // Each tick meets the target and, through it, the room's wall.
    let touches = s.take_weapon_contacts();
    let on_target = touches
        .iter()
        .filter(|t| matches!(t.impact.surface, crate::combat_fx::Surface::Puppet(_)))
        .count();
    assert_eq!(on_target, ticks as usize);
    assert_eq!(touches.len(), 2 * ticks as usize);
    assert!(touches.iter().all(|t| t.event == "BeamHit"));
    assert!(
        s.gameplay.take_effect_events().is_empty(),
        "no miss effect on a hit"
    );

    let before = weapons.ammo().count(AmmoKind::Plasma);
    assert_eq!(hold(&mut s, &mut weapons, 0.5, false), 0);
    assert_eq!(weapons.ammo().count(AmmoKind::Plasma), before - 1);
    assert!(events.contains(&WeaponEvent::BeamStarted));
    assert!(events.contains(&WeaponEvent::BeamStopped { released: true }));

    // Straight up out of the open room: nothing to meet, the effect plays at the range.
    s.look_at(s.camera().position + Vec3::new(0.0, 1.0, -0.001));
    let outcome = s
        .fire_weapon_shot(15, 0.0, 1, false, &vfs, &mut [])
        .expect("the beam ticks");
    let tick = &outcome.beams[0];
    assert!(tick.hits.is_empty(), "{tick:?}");
    assert_eq!(tick.length, 100.0);
    let effects = s.gameplay.take_effect_events();
    assert_eq!(effects.len(), 1);
    assert!(effects[0].effect.ends_with("Beam_NoHit.pfx"));
    let end = s.camera().position + s.camera().forward() * 100.0;
    assert!((effects[0].position - end).length() < 0.01, "{end}");
}

// ---- T09-198: the blow of a swing a level script orders ------------------------------------

/// A puppet with one melee attack, `Melee`: 3 m, 20 damage, landing half a second into the clip.
fn arm_with_a_swing(s: &mut PlaySession, id: ss2_sim::EntityId) {
    use crate::enemy_attacks::{AttackTables, MeleeBlast, MeleeSwing};
    use crate::model_clips::{BlastEvent, BlastKind, ClipAlternative, ClipTable};

    let swing = MeleeSwing {
        animation: "Hit".into(),
        blasts: vec![MeleeBlast::new("Blow", 3.0, 20.0)],
    };
    let table = ClipTable::from_resolved([(
        "Hit".to_string(),
        vec![ClipAlternative {
            weight: 1,
            clip: "Smash".into(),
            seconds: Some(1.2),
            blasts: vec![BlastEvent {
                first_pass_only: false,
                kind: BlastKind::Melee,
                id: "Blow".into(),
                seconds: 0.5,
                period: 0.0,
                places: Vec::new(),
            }],
        }],
    )]);
    let p = s.gameplay.puppet_mut(id).unwrap();
    p.senses.sensitivity = crate::senses::Sensitivity::DeadHorse;
    p.brain = Some(crate::brain::PuppetBrain {
        def: Arc::new(
            crate::behavior::CompiledBehavior::compile(&crate::behavior::tests::sample_behavior())
                .unwrap(),
        ),
        attacks: AttackTables {
            swings: vec![("Melee".into(), swing)],
            ..AttackTables::default()
        },
    });
    p.actions.set_clips(Some(Arc::new(table)));
}

/// What the swinger, the character beside it and the player lose to one scripted swing.
/// What the swinger, the other puppet and the player lose, and how far the other one is moved.
fn scripted_swing_losses(with_foe: bool, look_at_other: bool) -> (f32, f32, f32, f32) {
    use crate::macros::MacroValue;

    let mut s = session();
    let cam = s.camera();
    let ahead = cam.position + cam.forward() * 1.5;
    let ahead = Vec3::new(ahead.x, s.feet().y, ahead.z);
    let swinger = spawn_test_puppet(&mut s, 1, ahead);
    let other = spawn_test_puppet(&mut s, 2, ahead + Vec3::X * 1.2);
    arm_with_a_swing(&mut s, swinger);
    // What a house would take instead of the 20 damage; no character takes it.
    s.gameplay
        .puppet_mut(swinger)
        .unwrap()
        .brain
        .as_mut()
        .unwrap()
        .attacks
        .swings[0]
        .1
        .blasts[0]
        .environment_damage = Some(500.0);
    s.gameplay.puppet_mut(other).unwrap().senses.sensitivity =
        crate::senses::Sensitivity::DeadHorse;
    s.gameplay
        .puppet_mut(swinger)
        .unwrap()
        .brain
        .as_mut()
        .unwrap()
        .attacks
        .swings[0]
        .1
        .blasts[0]
        .kick_impulse = 1000.0;
    run(&mut s, &PlayInput::default(), 0.5);
    let health = |s: &PlaySession, id| s.gameplay.puppet(id).map_or(0.0, |p| p.health);
    let before = (health(&s, swinger), 1000.0, s.vitals().health());
    // Room for the six times an evil character takes of another puppet's blow.
    s.gameplay.puppet_mut(other).unwrap().max_health = 1000.0;
    s.gameplay.puppet_mut(other).unwrap().health = 1000.0;
    if with_foe {
        s.gameplay.puppet_mut(swinger).unwrap().blackboard.foe = Some(crate::foe::Foe::Player(0));
    }
    if look_at_other {
        s.gameplay.action_for_test(
            MacroValue::Entity(swinger),
            "macSetLookTarget",
            &[MacroValue::Entity(other)],
        );
    }
    let stood = s.gameplay.puppet(other).unwrap().position;
    s.gameplay.action_for_test(
        MacroValue::Entity(swinger),
        "AttackMelee",
        &[MacroValue::Str("Melee".into())],
    );
    run(&mut s, &PlayInput::default(), 0.7);
    let moved = s.gameplay.puppet(other).map_or(0.0, |p| {
        Vec3::new(p.position.x - stood.x, 0.0, p.position.z - stood.z).length()
    });
    (
        before.0 - health(&s, swinger),
        before.1 - health(&s, other),
        before.2 - s.vitals().health(),
        moved,
    )
}

#[test]
fn a_scripted_swing_without_a_foe_hurts_nothing() {
    assert_eq!(scripted_swing_losses(false, false), (0.0, 0.0, 0.0, 0.0));
}

#[test]
fn a_scripted_swing_with_a_foe_hurts_everything_in_reach_but_the_swinger() {
    let (swinger, other, player, moved) = scripted_swing_losses(true, false);
    assert_eq!(swinger, 0.0);
    assert!(other > 0.0, "the character beside it");
    assert!(moved > 0.5, "its body is kicked: {moved}");
    assert!(player > 0.0, "the player");
}

/// T09-267: a blow needs a look target, which a script may name for a puppet with no foe (the
/// Transformer, his AI off, told to look at a house); characters do not take the environment's
/// damage.
#[test]
fn a_scripted_swing_lands_on_what_the_script_has_the_puppet_look_at() {
    let (swinger, other, player, _) = scripted_swing_losses(false, true);
    assert_eq!(swinger, 0.0);
    // 20 from the blow: six times that to the evil character, not the environment's 500.
    assert_eq!((other, player), (120.0, 20.0));
}

// --- T07-018: water ------------------------------------------------------------------------------

/// The test room flooded from its floor (y = 0) up to `surface`.
fn flooded(surface: f32) -> PlaySession {
    let mut s = session();
    s.gameplay.insert_fluid(
        ss2_sim::EntityId::new(9_000, 0),
        crate::fluids::Fluid {
            min: Vec3::new(-100.0, -5.0, -100.0),
            max: Vec3::new(100.0, surface, 100.0),
            density: 1000.0,
            damping: 0.85,
        },
    );
    s
}

/// T04-193: "Reduce motion" held the level's shakers still, and neither the sway in the water nor the shake of the saw.
#[test]
fn reduced_motion_holds_the_view_still_in_the_water_and_at_the_saw() {
    let mut s = flooded(4.0);
    run(&mut s, &PlayInput::default(), 2.0);
    let straight = s.camera().rotation;
    let turned = |s: &PlaySession| s.rendered_camera(1.0).rotation.angle_between(straight);
    assert!(turned(&s) > 1e-3, "the water sways the view");
    s.set_shake_strength(0.0);
    assert!(turned(&s) < 1e-3, "{}", turned(&s));

    let mut s = session();
    run(&mut s, &PlayInput::default(), 1.03);
    let still = s.rendered_camera(1.0).position;
    s.saw_shake.note(&crate::circular_saw::SawCut::default());
    assert_ne!(s.rendered_camera(1.0).position, still, "the saw shakes it");
    s.set_shake_strength(0.0);
    assert_eq!(s.rendered_camera(1.0).position, still);
}

/// T06-092: the diving loop does not go on over the view of a player who died under water.
#[test]
fn a_death_under_water_ends_the_diving_loop() {
    let mut s = flooded(4.0);
    run(&mut s, &PlayInput::default(), 0.5);
    s.gameplay_mut().take_world_sounds();
    s.apply_damage_to_player(Damage {
        amount: 1000.0,
        damage_type: DamageType::Drowning,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
    assert!(!s.vitals().is_alive());
    run(&mut s, &PlayInput::default(), 0.5);
    let heard = s.gameplay_mut().take_world_sounds();
    let off = |w: &&WorldSound| **w == WorldSound::PlayerDiving { on: false };
    assert_eq!(heard.iter().filter(off).count(), 1, "{heard:?}");
}

#[test]
fn under_water_the_player_dives_and_drowns_once_the_breath_is_used_up() {
    let mut s = flooded(4.0);
    run(&mut s, &PlayInput::default(), 0.5);
    let heard = s.gameplay_mut().take_world_sounds();
    assert!(heard.contains(&WorldSound::Player { event: "DiveIn" }));
    assert!(heard.contains(&WorldSound::PlayerDiving { on: true }));
    // The eye is under the surface, at the diving height.
    assert!(s.camera().position.y < 4.0, "{}", s.camera().position);
    run(&mut s, &PlayInput::default(), 59.0);
    assert_eq!(s.health(), crate::player::NOMINAL_HEALTH);
    run(&mut s, &PlayInput::default(), 2.0);
    let health = s.health();
    assert!(
        (crate::player::NOMINAL_HEALTH - 20.0..crate::player::NOMINAL_HEALTH).contains(&health),
        "{health}"
    );
    let heard = s.gameplay_mut().take_world_sounds();
    assert!(heard.contains(&WorldSound::Player { event: "Drown" }));
    // T06-048: under water a wound has one cry.
    assert!(heard.contains(&WorldSound::Player {
        event: "WoundWater"
    }));
    assert!(heard.contains(&WorldSound::Player {
        event: "UnderWaterBubbles"
    }));
    // T07-063: the bubbles are drawn at the eye, once for each time they are heard.
    let eye = s.camera().position;
    let bubbles: Vec<Vec3> = s
        .take_combat_fx()
        .into_iter()
        .filter_map(|e| match e {
            CombatFx::Bubbles { position, .. } => Some(position),
            _ => None,
        })
        .collect();
    let times = heard
        .iter()
        .filter(|e| {
            matches!(
                e,
                WorldSound::Player {
                    event: "UnderWaterBubbles"
                }
            )
        })
        .count();
    assert!(bubbles.len() >= times, "{} {times}", bubbles.len());
    assert!(
        bubbles.last().unwrap().distance(eye) < 0.1,
        "{bubbles:?} {eye}"
    );
}

#[test]
fn wading_steps_splash_at_the_surface_and_swimmers_float() {
    let mut s = flooded(0.8);
    run(&mut s, &forward(), 1.0);
    let heard = s.gameplay_mut().take_world_sounds();
    assert!(heard.iter().any(
        |e| matches!(e, WorldSound::WaterStep { position } if (position.y - 0.8).abs() < 1e-3)
    ));
    assert!(!heard.iter().any(|e| matches!(e, WorldSound::Step { .. })));
    assert!(s.grounded());
    // T07-063: each of those steps splashes where it is heard.
    let splashes: Vec<Vec3> = s
        .take_combat_fx()
        .into_iter()
        .filter_map(|e| match e {
            CombatFx::Wade { point, .. } => Some(point),
            _ => None,
        })
        .collect();
    let steps: Vec<Vec3> = heard
        .iter()
        .filter_map(|e| match e {
            WorldSound::WaterStep { position } => Some(*position),
            _ => None,
        })
        .collect();
    assert_eq!(splashes, steps);

    // Water up to the chin: the body floats off the floor, its eyes over the surface.
    let mut deep = flooded(1.8);
    run(&mut deep, &PlayInput::default(), 3.0);
    assert!(!deep.grounded());
    assert!(deep.feet().y > 0.5, "{}", deep.feet());
    assert!(deep.camera().position.y > 2.0, "{}", deep.camera().position);
    // Over the head, standing on the floor is diving: the diver stays down.
    let mut under = flooded(3.0);
    run(&mut under, &PlayInput::default(), 3.0);
    assert!(
        under.camera().position.y < 3.0,
        "{}",
        under.camera().position
    );
}

/// T06-048: a swimmer's jump is silent, unlike one on land.
#[test]
fn a_jump_out_of_the_water_has_no_cry() {
    let mut s = flooded(1.8);
    run(&mut s, &PlayInput::default(), 3.0);
    let _ = s.gameplay_mut().take_world_sounds();
    let up = PlayInput {
        jump: true,
        ..PlayInput::default()
    };
    let mut jumped = false;
    for _ in 0..60 {
        s.update(&up, DT);
        jumped |= s.walker.jumped_from_water();
    }
    assert!(jumped, "it did jump out of the water: {}", s.feet());
    let heard = s.gameplay_mut().take_world_sounds();
    assert!(!heard.contains(&WorldSound::Player { event: "Jump" }));
}

/// T06-048: any fall lands aloud, even a short one; walking never does, and nor does the fall of
/// a body just born.
#[test]
fn a_short_drop_lands_aloud_but_not_right_after_a_respawn() {
    let land = WorldSound::Player { event: "Land" };
    let mut s = session();
    run(&mut s, &PlayInput::default(), 1.0);
    let _ = s.gameplay_mut().take_world_sounds();
    run(&mut s, &forward(), 3.0);
    assert!(!s.gameplay_mut().take_world_sounds().contains(&land));

    let drop = |s: &mut PlaySession| {
        s.teleport(s.feet() + Vec3::Y * 0.6);
        run(s, &PlayInput::default(), 0.3);
        assert!(s.grounded());
        s.gameplay_mut().take_world_sounds()
    };
    assert!(drop(&mut s).contains(&land));
    s.respawn();
    assert!(!drop(&mut s).contains(&land));
}

// ---- T09-236: the player's auto-aim -------------------------------------------------------

/// An evil puppet with plenty of health, `ahead` metres in front of the eye and `right` metres to
/// its right, its placement at the height of the eye.
fn spawn_auto_aim_foe(s: &mut PlaySession, ahead: f32, right: f32) -> ss2_sim::EntityId {
    let cam = s.camera();
    let at = cam.position + cam.forward() * ahead + cam.rotation * Vec3::X * right;
    let record = Record {
        placement: Some(Transform::from_translation([at.x, at.y - 0.5, at.z])),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Target".into()))
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(1000))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(1000));
    let id = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.puppet_mut(id).unwrap().alignment = crate::entities::Alignment::Evil;
    s.physics.set_dynamic(s.gameplay.colliders());
    id
}

#[test]
fn auto_aim_picks_an_evil_puppet_the_view_passes_close_to_and_only_with_a_weapon_that_allows_it() {
    let mut s = session();
    let id = spawn_auto_aim_foe(&mut s, 8.0, 0.9);
    assert_eq!(s.auto_aimed(), None, "nothing in the hands supports it yet");
    s.set_auto_aim_hands(true);
    let aimed = s
        .auto_aimed()
        .expect("0.45 m outside the box at 8 m is within the margin");
    assert_eq!(aimed.entity, id);
    assert!(aimed.marked);
    // Too far to the side for the margin.
    let mut wide = session();
    spawn_auto_aim_foe(&mut wide, 8.0, 3.0);
    wide.set_auto_aim_hands(true);
    assert_eq!(wide.auto_aimed(), None);
    // The player's own option.
    s.set_auto_aiming(false);
    assert_eq!(s.auto_aimed(), None);
    s.set_auto_aiming(true);
    // Not a puppet that is on the player's side.
    s.gameplay.puppet_mut(id).unwrap().alignment = crate::entities::Alignment::Good;
    assert_eq!(s.auto_aimed(), None);
}

/// T09-140: the line to the chosen puppet passes other characters, and stops at the level.
#[test]
fn another_character_does_not_hide_a_puppet_from_the_auto_aim() {
    let mut s = session();
    let id = spawn_auto_aim_foe(&mut s, 8.0, 0.9);
    s.set_auto_aim_hands(true);
    assert_eq!(s.auto_aimed().map(|a| a.entity), Some(id));
    // One of the player's side stands on the line to it.
    let friend = spawn_auto_aim_foe(&mut s, 5.0, 0.55);
    s.gameplay.puppet_mut(friend).unwrap().alignment = crate::entities::Alignment::Good;
    s.physics.set_dynamic(s.gameplay.colliders());
    assert_eq!(s.auto_aimed().map(|a| a.entity), Some(id));
}

#[test]
fn the_difficulty_widens_and_narrows_the_cone() {
    // 8 m ahead and 1.1 m to the side: 0.65 m outside the box. The margin there is 0.68 m on
    // Normal, 0.85 m on Tourist and 0.54 m on Serious.
    let aimed_on = |difficulty| {
        let mut s = session();
        s.set_difficulty(difficulty);
        spawn_auto_aim_foe(&mut s, 8.0, 1.1);
        s.set_auto_aim_hands(true);
        s.auto_aimed().is_some()
    };
    assert!(aimed_on(Difficulty::Tourist));
    assert!(aimed_on(Difficulty::Normal));
    assert!(!aimed_on(Difficulty::Serious));
}

#[test]
fn a_shot_bends_towards_the_chosen_puppet_and_a_straight_one_misses() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let hit = |hands: bool| {
        let mut s = session();
        // Out of reach of the pellet's own thickness against bodies (T09-295), within the margin.
        spawn_auto_aim_foe(&mut s, 8.0, 1.1);
        s.set_auto_aim_hands(hands);
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        let shot = s
            .fire_weapon_shot(12, 0.0, 1, false, &vfs, &mut no_targets)
            .expect("the Colt fires");
        shot.hitscan[0].target.is_some()
    };
    assert!(
        !hit(false),
        "straight ahead, the pellet misses the puppet to the side"
    );
    assert!(hit(true), "auto-aimed, it hits");
}

#[test]
fn a_projectile_leaves_towards_the_chosen_puppet() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let mut s = session();
    let id = spawn_auto_aim_foe(&mut s, 8.0, 0.9);
    s.set_auto_aim_hands(true);
    let mut no_targets: [&mut dyn DamageTarget; 0] = [];
    let shot = s
        .fire_weapon_shot(6, 0.0, 1, false, &vfs, &mut no_targets)
        .expect("the rocket launcher fires");
    assert_eq!(shot.spawned.len(), 1);
    let aim = s.gameplay.puppet(id).unwrap().shoot_target();
    let start = s.projectiles().position(shot.spawned[0]).expect("flying");
    let flying = s.projectiles().velocity(shot.spawned[0]).expect("flying");
    let way = (aim - start).normalize();
    assert!(
        (flying.normalize() - way).length() < 1e-3,
        "{} against {way}",
        flying.normalize()
    );
}

#[test]
fn a_deathmatch_shot_and_one_with_nothing_that_supports_it_are_not_bent() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    for (weapon, deathmatch, hands) in [(12, false, false), (12, true, true)] {
        let mut s = session();
        // Out of reach of the pellet's own thickness against bodies (T09-295), within the margin.
        spawn_auto_aim_foe(&mut s, 8.0, 1.1);
        s.set_auto_aim_hands(hands);
        let mut no_targets: [&mut dyn DamageTarget; 0] = [];
        let shot = s
            .fire_weapon_shot(weapon, 0.0, 1, deathmatch, &vfs, &mut no_targets)
            .expect("fires");
        assert!(shot.hitscan[0].target.is_none(), "weapon {weapon}");
    }
}

#[test]
fn a_launch_pad_under_the_player_throws_it_into_the_air() {
    // T09-166: the pad's volume is 4 m wide and 1 m high on the spawn.
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    assert!(s.grounded());
    let spawn = s.feet();
    let pad = Record {
        placement: Some(Transform::from_translation(spawn.to_array())),
        ..Record::new(1, "CBouncerEntity")
    }
    .member("CEntityProperties", "4", RecordValue::Text("Pad".into()))
    .member("CEntity", "1", RecordValue::Int(1));
    let report = s.gameplay_mut().spawn_records(&[pad]);
    let id = report.entities[0].1.expect("spawned");
    s.gameplay_mut().insert_bouncer(
        id,
        crate::bouncers::Bouncer::new(
            1,
            [2.0, 0.5, 2.0],
            ss2_core::math::Mat4::IDENTITY,
            Vec3::Y,
            20.0,
        ),
    );
    run(&mut s, &PlayInput::default(), 0.3);
    assert!(!s.grounded(), "off the floor");
    assert!(s.feet().y > spawn.y + 1.0, "{}", s.feet());
}

#[test]
fn a_scripts_added_score_reaches_the_game_mode_without_the_kill_multiplier() {
    // T09-172: the arena's `WorldInfo.macAddScore(5000)` when its boss dies.
    let mut s = session();
    let before = s.game_mode().score();
    s.gameplay_mut().add_script_score_for_test(5000);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.game_mode().score(), before + 5000);
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.game_mode().score(), before + 5000, "given once");
}

#[test]
fn a_character_throws_the_item_it_picked_up_at_its_target() {
    // T09-175: `macPickTool` then `macThrowPickedToolAtTargetEntity`.
    use crate::macros::{ActionOutcome, MacroValue};
    let mut s = session();
    let puppet = |id: u32, at: [f32; 3]| {
        Record {
            placement: Some(Transform::from_translation(at)),
            ..Record::new(id, "SLeggedCharacterEntity")
        }
        .member("CEntity", "1", RecordValue::Int(id.into()))
        .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
        .member("SPuppetEntity", "en_slArmor", RecordValue::Int(0))
        .member("SPuppetEntity", "en_slArmorMax", RecordValue::Int(0))
        .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(0))
    };
    let report = s
        .gameplay
        .spawn_records(&[puppet(1, [0.0, 0.0, 0.0]), puppet(2, [8.0, 0.0, 0.0])]);
    let (giver, target) = (report.entities[0].1.unwrap(), report.entities[1].1.unwrap());
    let item = s
        .gameplay_mut()
        .throw_item(
            "SHealthItemMEntity",
            None,
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::ZERO,
        )
        .unwrap();
    let g = s.gameplay_mut();
    let pick = [MacroValue::Entity(item), MacroValue::Bool(true)];
    assert_eq!(
        g.action_for_test(MacroValue::Entity(giver), "macPickTool", &pick),
        ActionOutcome::Done
    );
    let throw = [
        MacroValue::Str("ThrowExact".into()),
        MacroValue::Entity(target),
    ];
    assert_eq!(
        g.action_for_test(
            MacroValue::Entity(giver),
            "macThrowPickedToolAtTargetEntity",
            &throw
        ),
        ActionOutcome::Done
    );
    s.update(&PlayInput::default(), DT);
    assert!(!s.gameplay().is_item_held(item), "it left the hand");
    let flying = s
        .gameplay()
        .alive_items()
        .find(|i| i.entity == item)
        .unwrap();
    assert!(
        flying.body.velocity().x > 1.0,
        "toward the target: {:?}",
        flying.body.velocity()
    );
}

/// T09-144: an invulnerable player still dies to a killer's or an abyss's lethal hit, not to the
/// kill-all cheat's or the Serious Bomb's.
#[test]
fn invulnerability_blocks_every_hit_but_a_killer_and_an_abyss() {
    let mut s = session();
    s.power_ups
        .receive(PowerUpIndex::Invulnerability, s.stats().time, false);
    let lethal = |damage_type| Damage {
        amount: crate::entities::KILL_SENTINEL,
        damage_type,
        dealer: Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    };
    s.apply_damage_to_player(lethal(DamageType::SeriousBomb));
    s.apply_damage_to_player(lethal(DamageType::KillAllCheat));
    assert!(s.vitals.is_alive(), "the bomb and the cheat respect it");
    s.apply_damage_to_player(lethal(DamageType::Abyss));
    assert!(!s.vitals.is_alive() || s.deaths() > 0, "the abyss does not");
}

/// A static model with usage switched on, placed at `at`.
fn usable_at(s: &mut PlaySession, id: u32, at: Vec3) -> ss2_sim::EntityId {
    let record = Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(id, "CStaticModelEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()));
    let report = s.gameplay.spawn_records(&[record]);
    let entity = report.entities[0].1.expect("spawned");
    s.gameplay.action_for_test(
        crate::macros::MacroValue::Entity(entity),
        "EnableUsage",
        &[],
    );
    entity
}

/// Walk forward until the wall ahead is about 2.4 m from the eye.
fn at_the_far_wall(s: &mut PlaySession) {
    for _ in 0..600 {
        if s.view_ray_distance(&s.camera()).is_some_and(|d| d < 2.5) {
            return;
        }
        s.update(&forward(), DT);
    }
    panic!("never reached the wall");
}

#[test]
fn a_switch_in_view_is_used_and_prompted_but_not_through_a_wall() {
    // T09-167: the use key and its prompt need the thing to be the first the view rests on.
    let mut s = session();
    at_the_far_wall(&mut s);
    let z = s.camera().position.z;
    let near = usable_at(&mut s, 1, Vec3::new(0.0, 0.0, z - 1.5));
    assert!(s.usable_in_view(), "a switch two metres ahead is prompted");
    assert_eq!(s.use_prompt(), Some(UsePrompt::Use));
    // T09-883: its box is looked for once, however often the prompt asks.
    assert!(s.usable_in_view());
    assert_eq!(s.usage_boxes.borrow().keys().collect::<Vec<_>>(), [&near]);
    assert_eq!(s.use_object(), Some(near));

    // Another one behind the wall, within the usage distance, is neither prompted nor used.
    let mut s = session();
    at_the_far_wall(&mut s);
    let z = s.camera().position.z;
    usable_at(&mut s, 2, Vec3::new(0.0, 0.0, z - 4.0 - 0.5));
    assert!(
        s.view_ray_distance(&s.camera()).is_some_and(|d| d < 3.0),
        "a wall in between"
    );
    assert!(!s.usable_in_view(), "no prompt through the wall");
    assert_eq!(s.use_object(), None, "and nothing is used through it");
}

#[test]
fn nothing_is_prompted_while_usage_is_off_or_the_thing_is_out_of_reach() {
    let mut s = session();
    assert!(!s.usable_in_view());
    let id = usable_at(&mut s, 1, Vec3::new(0.0, 0.0, -9.0));
    // Beyond the 4 m reach.
    assert!(!s.usable_in_view());
    s.gameplay
        .action_for_test(crate::macros::MacroValue::Entity(id), "DisableUsage", &[]);
    assert!(!s.usable_in_view());
}

/// T09-855: a shot that flies past the player's middle and on to a wall in one step meets him.
#[test]
fn a_fast_shot_that_ends_behind_the_player_still_meets_him() {
    let mut s = session();
    s.update(&PlayInput::default(), DT);
    s.spawn_protection = 0.0;
    let chest = s.feet() + Vec3::Y;
    s.projectiles.spawn(crate::projectile::ProjectileSpawn {
        // Sixty metres a step: far past him and into the room's wall.
        class: test_projectile(40.0, 3600.0),
        position: chest - Vec3::Z * 3.0,
        direction: Vec3::Z,
        launch_velocity: None,
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner: crate::projectile::TargetId(99),
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    });
    let before = s.health() + s.armor();
    s.update(&PlayInput::default(), DT);
    assert_eq!(s.health() + s.armor(), before - 40.0);
    assert_eq!(s.projectiles().len(), 0);
}

/// T09-940: an enemy's cannon ball is as wide as it looks, and the hit tells where it came from.
#[test]
fn a_shot_meets_the_player_with_its_whole_body() {
    let hit_by = |radius: f32| {
        let mut s = session();
        s.update(&PlayInput::default(), DT);
        s.spawn_protection = 0.0;
        let _ = s.take_player_hits();
        let mut class = test_projectile(40.0, 30.0);
        class.shot_down.hull.radius = radius;
        s.projectiles.spawn(crate::projectile::ProjectileSpawn {
            class,
            // Its middle passes 1.2 m beside him.
            position: s.feet() + Vec3::new(1.2, 1.0, -2.0),
            direction: Vec3::Z,
            launch_velocity: None,
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: crate::projectile::TargetId(99),
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        let before = s.health() + s.armor();
        for _ in 0..8 {
            s.update(&PlayInput::default(), DT);
        }
        let hits = s.take_player_hits();
        (before - s.health() - s.armor(), hits)
    };
    assert_eq!(hit_by(0.2).0, 0.0, "a small one flies past");
    let (lost, hits) = hit_by(0.9);
    assert_eq!(lost, 40.0);
    let towards = hits[0].towards_source.expect("a direction");
    assert!((towards + Vec3::Z).length() < 1e-3, "{towards}");
}

/// T09-855: the prompt is there for a player whose teammate has his hands full.
#[test]
fn a_teammates_prop_does_not_hide_the_use_prompt() {
    let mut s = session();
    at_the_far_wall(&mut s);
    let z = s.camera().position.z;
    let near = usable_at(&mut s, 1, Vec3::new(0.0, 0.0, z - 1.5));
    let record = Record {
        placement: Some(Transform::from_translation([30.0, 1.0, 30.0])),
        ..Record::new(9, "SPropEntity")
    }
    .member(
        "SPropEntity",
        "200",
        RecordValue::File("Models/Box.mdl".into()),
    );
    let prop = s.gameplay.spawn_records(&[record]).entities[0].1.unwrap();
    s.gameplay.set_carrier_slot(1);
    assert!(s.gameplay.take_prop(prop));
    assert!(s.usable_in_view());
    assert_eq!(s.use_object(), Some(near));
}

// ---- T08-035: several players in one session ----------------------------------------------

use crate::coop::{CoopHost, NetInput, PlayerSlot, held};

fn forward_input(yaw: f32) -> NetInput {
    NetInput {
        movement: [0, 0, 127],
        yaw,
        ..NetInput::default()
    }
}

#[test]
fn two_players_walk_independently_and_one_seat_matches_the_old_update() {
    // One seat through `step` walks as `update` does with the same view.
    let mut old = session();
    let mut new = session();
    let input = NetInput {
        movement: [0, 0, 127],
        ..NetInput::default()
    };
    for _ in 0..60 {
        old.update(
            &PlayInput {
                movement: Vec3::new(0.0, 0.0, 1.0),
                ..PlayInput::default()
            },
            DT,
        );
        new.step(&[(PlayerSlot::HOST, input)], DT);
    }
    assert!(
        (old.feet() - new.feet()).length() < 1e-3,
        "one seat is the old session"
    );

    // Two seats: the second one stands still while the first walks.
    let mut s = session();
    assert!(s.add_player(PlayerSlot(1), "Second"));
    assert!(!s.add_player(PlayerSlot(1), "Again"), "the seat is taken");
    let start = s.player_info(PlayerSlot(1)).unwrap().feet;
    let host_start = s.feet();
    for _ in 0..60 {
        s.step(
            &[
                (PlayerSlot::HOST, forward_input(0.0)),
                (PlayerSlot(1), NetInput::default()),
            ],
            DT,
        );
    }
    assert!((s.feet() - host_start).length() > 1.0, "the host walked");
    let second = s.player_info(PlayerSlot(1)).unwrap();
    assert!(
        (second.feet - start).length() < 0.2,
        "the second player stayed: {second:?}"
    );
    assert_eq!(s.local_player(), PlayerSlot::HOST);
    s.remove_player(PlayerSlot(1));
    assert!(s.player_info(PlayerSlot(1)).is_none());
}

#[test]
fn an_enemy_hunts_a_living_player_and_its_blow_lands_on_that_seat() {
    let mut s = session();
    s.set_respawn_on_fire(true);
    assert!(s.add_player(PlayerSlot(1), "Second"));
    let near = s.feet();
    let second_at = near + Vec3::new(0.8, 0.0, 1.0);
    s.as_player(PlayerSlot(1), |p| p.teleport(second_at));
    // The host lies dead where he stands.
    s.apply_damage_to_player(crate::damage::Damage {
        amount: 1.0e6,
        damage_type: crate::projectile::DamageType::Unset,
        dealer: crate::damage::Dealer::World,
        direction: Vec3::ZERO,
        point: Vec3::ZERO,
    });
    let at = second_at + Vec3::new(0.0, 0.0, -1.2);
    let id = spawn_test_puppet(&mut s, 1, Vec3::new(at.x, near.y, at.z));
    let eyes: Vec<Vec3> = s.huntable_players().iter().map(|(_, e)| *e).collect();
    assert_eq!(eyes.len(), 1, "the dead are not hunted in a team");
    s.gameplay
        .wait_out_reaction_delay(&s.physics, &eyes, &s.ai_profile);
    let before = s
        .player_info(PlayerSlot(1))
        .map(|i| i.health + i.armor)
        .unwrap();
    let mut foe = None;
    for _ in 0..300 {
        s.step(
            &[
                (PlayerSlot::HOST, NetInput::default()),
                (PlayerSlot(1), NetInput::default()),
            ],
            DT,
        );
        foe = s
            .gameplay()
            .attack_foe_player(id)
            .and_then(|i| s.foe_slots.get(i).copied());
    }
    assert_eq!(foe, Some(PlayerSlot(1)), "the living player is the foe");
    let after = s
        .player_info(PlayerSlot(1))
        .map(|i| i.health + i.armor)
        .unwrap();
    assert!(
        after < before,
        "its blows hurt the second player: {before} -> {after}"
    );
    assert!(!s.player_info(PlayerSlot::HOST).unwrap().alive || s.vitals().is_alive());
}

#[test]
fn a_pickup_goes_to_the_player_who_touches_it() {
    let mut s = session();
    assert!(s.add_player(PlayerSlot(1), "Second"));
    let there = s.feet() + Vec3::new(0.0, 0.0, -3.0);
    s.as_player(PlayerSlot(1), |p| p.teleport(there));
    let report = s.gameplay.spawn_records(&[life_item_record(1, there)]);
    assert_eq!(report.unknown.len(), 0);
    s.step(
        &[
            (PlayerSlot::HOST, NetInput::default()),
            (PlayerSlot(1), NetInput::default()),
        ],
        DT,
    );
    assert_eq!(s.gameplay().item_count(), 0, "taken");
    let lives_host = s.pickups().lives();
    let lives_second = s.as_player(PlayerSlot(1), |p| p.pickups().lives()).unwrap();
    assert_eq!(
        lives_second,
        lives_host + 1,
        "the second player got the life"
    );
    let _ = held::FIRE;
}

/// T09-785: an enemy's projectile `ahead` metres before the player's eye, hanging there, with
/// `health` hit points.
fn enemy_missile(s: &mut PlaySession, owner: TargetId, ahead: f32, health: f32) -> ProjectileId {
    missile_of_radius(s, owner, ahead, health, 0.3)
}

/// [`enemy_missile`] with a body of `radius` (0: not solid).
fn missile_of_radius(
    s: &mut PlaySession,
    owner: TargetId,
    ahead: f32,
    health: f32,
    radius: f32,
) -> ProjectileId {
    let camera = s.aim_camera();
    let class = ProjectileClass {
        source: crate::combat_fx::ProjectileSource::NONE,
        shot_down: crate::shot_down::ShotDown {
            health,
            radius,
            ..Default::default()
        },
        life_time: 1000.0,
        ..test_projectile(0.0, 0.0)
    };
    s.projectiles.spawn(ProjectileSpawn {
        class,
        position: camera.position + camera.forward() * ahead,
        direction: camera.forward(),
        launch_velocity: Some(0.0),
        shooter_velocity: Vec3::ZERO,
        fire_power: 0.0,
        owner,
        damage_multiplier: 1.0,
        homing_target: None,
        max_bounces: 0,
    })
}

/// T09-785: the player's bullets wear an enemy's rocket down, and it bursts where it is.
#[test]
fn a_bullet_shoots_an_enemy_s_projectile_out_of_the_air() {
    use crate::projectile::DamageTarget as _;
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let enemy = TargetId(777);
    let weak = enemy_missile(&mut s, enemy, 6.0, 5.0);
    let own = enemy_missile(&mut s, PLAYER_TARGET, 4.0, 5.0);
    let magic = enemy_missile(&mut s, enemy, 5.0, 0.0);
    // Only the enemy's solid one is a target at all.
    let mut missiles = s.projectiles.shootable(PLAYER_TARGET);
    assert_eq!(missiles.iter().map(|m| m.id).collect::<Vec<_>>(), [weak]);
    // The straight ray meets it, and not the world behind it.
    let camera = s.aim_camera();
    let ray = Ray::new(camera.position, camera.forward()).unwrap();
    let hit = crate::shot_down::WithMissiles::new(&s.physics, &missiles)
        .raycast(&ray, 100.0, &QueryFilter::default())
        .expect("the missile");
    assert_eq!(hit.collider, Some(missiles[0].collider_id()));
    assert!((hit.distance - 5.7).abs() < 1.0e-3, "{}", hit.distance);
    let bullet = |amount: f32| DamageHit {
        impulse: None,
        amount,
        damage_type: DamageType::Unset,
        dealer: PLAYER_TARGET,
        direction: camera.forward(),
        point: hit.point,
    };
    // Two of its five points: it flies on.
    assert!(!missiles[0].receive_damage(bullet(2.0)), "never a kill");
    s.projectiles.wound(&missiles);
    run(&mut s, &PlayInput::default(), 0.05);
    assert!(s.projectiles.is_alive(weak));
    // The other three: it bursts where it is, and is nobody's kill.
    let mut missiles = s.projectiles.shootable(PLAYER_TARGET);
    missiles[0].receive_damage(bullet(3.0));
    let (at, kills) = (s.projectiles.position(weak).unwrap(), s.kills);
    s.projectiles.wound(&missiles);
    s.update(&PlayInput::default(), 1.0 / 60.0);
    assert!(!s.projectiles.is_alive(weak));
    assert!(s.last_explosions().iter().any(|e| e.position == at));
    assert_eq!(s.kills, kills);
    assert!(s.projectiles.is_alive(own) && s.projectiles.is_alive(magic));
}

/// T09-785: a blast of the player's wears down the projectiles around it; an enemy's does not.
#[test]
fn a_blast_of_the_player_s_takes_the_enemies_projectiles_with_it() {
    for (owner, gone) in [(PLAYER_TARGET, true), (TargetId(778), false)] {
        let mut s = session();
        run(&mut s, &PlayInput::default(), 0.5);
        let missile = enemy_missile(&mut s, TargetId(777), 40.0, 20.0);
        let at = s.projectiles.position(missile).unwrap();
        let blast = ProjectileClass {
            source: crate::combat_fx::ProjectileSource::NONE,
            area_damage: Pair::flat(50.0),
            damage_hotspot: Pair::flat(4.0),
            damage_falloff: Pair::flat(6.0),
            ..test_projectile(0.0, 0.0)
        };
        let shot = s.projectiles.spawn(ProjectileSpawn {
            class: blast,
            position: at + Vec3::Y,
            direction: Vec3::Y,
            launch_velocity: Some(0.0),
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner,
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        s.projectiles.hit_at_once(shot);
        run(&mut s, &PlayInput::default(), 0.1);
        assert_eq!(s.projectiles.is_alive(missile), !gone);
    }
}

/// T09-787: the player's cannon ball kills an enemy with less left than its power, for its score
/// and as a kill, and rolls on; an invulnerable one stops it.
#[test]
fn a_piercing_ball_kills_an_enemy_and_flies_on() {
    for invulnerable in [false, true] {
        let mut s = session();
        run(&mut s, &PlayInput::default(), 0.5);
        let at = s.feet() + Vec3::new(0.0, 0.0, -8.0);
        let id = spawn_test_puppet(&mut s, 90, at);
        let foe = s.gameplay.puppet_mut(id).unwrap();
        foe.health = 300.0;
        foe.armor = 40.0;
        foe.invulnerable = invulnerable;
        let middle = at + Vec3::Y * 1.05;
        s.physics.set_dynamic(s.gameplay.colliders());
        let ball = s.projectiles.spawn(ProjectileSpawn {
            class: ProjectileClass {
                source: crate::combat_fx::ProjectileSource::NONE,
                piercing: Pair::flat(350.0),
                life_time: 1000.0,
                ..test_projectile(10.0, 20.0)
            },
            position: middle + Vec3::Z * 3.0,
            direction: Vec3::NEG_Z,
            launch_velocity: Some(20.0),
            shooter_velocity: Vec3::ZERO,
            fire_power: 0.0,
            owner: PLAYER_TARGET,
            damage_multiplier: 1.0,
            homing_target: None,
            max_bounces: 0,
        });
        run(&mut s, &PlayInput::default(), 0.25);
        assert_eq!(s.kills, u32::from(!invulnerable));
        assert_eq!(s.projectiles.is_alive(ball), !invulnerable);
        if let Some(p) = s.projectiles.position(ball) {
            assert!(p.z < middle.z - 1.0, "it flew on: {p}");
        }
    }
}

/// T09-240: the box is the one round the body's hulls, turned with the body, not the upright
/// capsule of the movement hull.
#[test]
fn auto_aim_grows_its_margin_round_the_body_s_own_box() {
    let long_body: std::sync::Arc<[crate::hull::Primitive]> = [crate::hull::Primitive {
        kind: 1,
        centre: Vec3::new(0.0, 0.5, 0.0),
        axes: [Vec3::X, Vec3::Y, Vec3::Z],
        size: [1.0, 1.0, 6.0],
        part: 0,
    }]
    .into();
    // 2.5 m to the side of the ray: a body 6 m long reaches it when it lies across the view.
    let chosen = |yaw: f32| {
        let mut s = session();
        let id = spawn_auto_aim_foe(&mut s, 8.0, 2.5);
        s.set_auto_aim_hands(true);
        let across = Quat::from_rotation_arc(Vec3::Z, s.camera().rotation * Vec3::X);
        let puppet = s.gameplay.puppet_mut(id).unwrap();
        puppet.solids = long_body.clone();
        puppet.model_transform = ss2_core::math::Mat4::from_rotation_translation(
            Quat::from_rotation_y(yaw) * across,
            puppet.position,
        );
        s.auto_aimed().is_some()
    };
    assert!(chosen(0.0), "its length reaches the ray");
    assert!(
        !chosen(std::f32::consts::FRAC_PI_2),
        "its narrow side does not"
    );
}

/// T09-240: an evil puppet's solid projectile under the view ray is chosen, hit points or none;
/// one the ray only passes, a magic one and one of nobody evil are not.
#[test]
fn auto_aim_chooses_an_enemy_s_solid_projectile_under_the_view_ray_only() {
    use crate::projectile::DamageTarget as _;
    let mut s = session();
    run(&mut s, &PlayInput::default(), 0.5);
    let enemy = spawn_auto_aim_foe(&mut s, 30.0, 20.0);
    let owner = s.gameplay.puppet(enemy).unwrap().target_id();
    s.set_auto_aim_hands(true);
    assert_eq!(s.auto_aimed(), None);
    enemy_missile(&mut s, owner, 6.0, 0.0);
    let at = s.projectiles.positions().next().unwrap();
    let aimed = s.auto_aimed().unwrap();
    assert_eq!((aimed.shoot_point, aimed.entity), (at, enemy));
    s.gameplay.puppet_mut(enemy).unwrap().alignment = crate::entities::Alignment::Good;
    assert_eq!(s.auto_aimed(), None, "its owner is not an enemy");

    // A dead shooter's projectile is still an enemy's.
    let puppet = s.gameplay.puppet_mut(enemy).unwrap();
    (puppet.alignment, puppet.alive) = (crate::entities::Alignment::Evil, false);
    assert_eq!(s.auto_aimed().map(|a| a.shoot_point), Some(at));

    // One ray: whichever of the projectile and the puppet it meets first.
    for (ahead, first) in [(6.0, true), (20.0, false)] {
        let mut s = session();
        run(&mut s, &PlayInput::default(), 0.5);
        let enemy = spawn_auto_aim_foe(&mut s, 12.0, 0.0);
        let puppet = s.gameplay.puppet(enemy).unwrap();
        let (owner, body) = (puppet.target_id(), puppet.shoot_target());
        s.set_auto_aim_hands(true);
        enemy_missile(&mut s, owner, ahead, 5.0);
        let at = s.projectiles.positions().next().unwrap();
        let aimed = s.auto_aimed().unwrap();
        assert_eq!(aimed.shoot_point, if first { at } else { body });
    }

    // A magic one has no body to aim at.
    let mut magic = session();
    run(&mut magic, &PlayInput::default(), 0.5);
    let enemy = spawn_auto_aim_foe(&mut magic, 30.0, 20.0);
    let owner = magic.gameplay.puppet(enemy).unwrap().target_id();
    magic.set_auto_aim_hands(true);
    missile_of_radius(&mut magic, owner, 6.0, 0.0, 0.0);
    assert_eq!(magic.auto_aimed(), None);

    // No margin: the ray has to meet the body itself (0.3 m).
    let mut wide = session();
    run(&mut wide, &PlayInput::default(), 0.5);
    let enemy = spawn_auto_aim_foe(&mut wide, 30.0, 20.0);
    let owner = wide.gameplay.puppet(enemy).unwrap().target_id();
    wide.set_auto_aim_hands(true);
    enemy_missile(&mut wide, owner, 6.0, 5.0);
    let camera = wide.camera();
    wide.look_at(camera.position + camera.forward() * 6.0 + camera.rotation * Vec3::X);
    assert_eq!(wide.auto_aimed(), None);
}

// ---- T10-134: what the console's cheat commands do to a session -----------------------------

fn bullet(amount: f32) -> Damage {
    Damage {
        amount,
        damage_type: DamageType::Bullet,
        dealer: Dealer::World,
        direction: Vec3::NEG_Z,
        point: Vec3::ZERO,
    }
}

fn bare_weapons() -> crate::weapon_switch::PlayerWeapons {
    crate::weapon_switch::PlayerWeapons::new(
        crate::weapon_switch::OwnedWeapons::EMPTY,
        crate::weapon_switch::AutoChangeWeapon::Off,
        12,
        &mut crate::weapon_data::WeaponDataCache::new(false),
        &ss2_vfs::MemoryVfs::new(),
    )
}

#[test]
fn god_mode_takes_no_hit_until_it_is_off_and_marks_the_level_cheated() {
    let mut s = session();
    s.set_cheats(false, false);
    assert!(
        !s.level_statistics(0).cheated,
        "nothing on, nothing cheated"
    );
    s.set_cheats(true, false);
    assert!(s.level_statistics(0).cheated);
    let health = s.health();
    s.apply_damage_to_player(bullet(20.0));
    assert_eq!(s.health(), health);
    // T09-807: the lethal amount too.
    s.apply_damage_to_player(bullet(crate::entities::INSTAKILL_DAMAGE));
    assert_eq!(s.health(), health);
    s.set_cheats(false, false);
    s.apply_damage_to_player(bullet(20.0));
    assert!(s.health() < health);
    assert!(s.level_statistics(0).cheated, "it stays cheated");
}

#[test]
fn notarget_hides_the_player_from_the_enemies() {
    let mut s = session();
    assert_eq!(s.huntable_players().len(), 1);
    s.set_cheats(false, true);
    assert!(s.huntable_players().is_empty());
    assert!(s.level_statistics(0).cheated);
}

#[test]
fn noclip_flies_and_lands_again_and_marks_the_level_cheated() {
    let mut s = session();
    assert!(s.cheat_flying(false));
    assert!(!s.level_statistics(0).cheated, "walking is no cheat");
    assert!(s.cheat_flying(true));
    assert_eq!(s.mode(), Mode::Fly);
    assert!(s.level_statistics(0).cheated);
    assert!(s.cheat_flying(false));
    assert_eq!(s.mode(), Mode::Walk);
    // The dead take no fly key, and no noclip either.
    s.set_respawn_on_fire(true);
    s.apply_damage_to_player(bullet(100_000.0));
    assert!(!s.cheat_flying(true));
    assert_eq!(s.mode(), Mode::Walk);
}

#[test]
fn kill_all_kills_every_puppet_and_marks_the_level_cheated() {
    let mut s = session();
    let cam = s.camera();
    for (i, off) in [2.0f32, 4.0].iter().enumerate() {
        spawn_test_puppet(&mut s, 10 + i as u32, cam.position + cam.forward() * *off);
    }
    assert_eq!(s.cheat_kill_all(), 2);
    assert_eq!(s.gameplay.puppet_count(), 0);
    assert!(s.level_statistics(0).cheated);
}

#[test]
fn spawn_puts_copies_in_front_of_the_player_and_marks_the_level_cheated() {
    let mut s = session();
    assert!(
        s.cheat_spawn("kleer", 1)
            .unwrap_err()
            .contains("no characters")
    );
    assert!(!s.level_statistics(0).cheated);
    let cam = s.camera();
    let id = spawn_test_puppet(&mut s, 10, cam.position + cam.forward() * 3.0);
    s.gameplay.puppet_mut(id).unwrap().params_path = Some("x/Kleer.ep".into());
    assert_eq!(s.cheat_spawn("kleer", 2).unwrap(), "spawned 2 x kleer");
    assert_eq!(s.gameplay.puppet_count(), 3);
    assert!(s.level_statistics(0).cheated);
    let feet = s.feet();
    for p in s.gameplay.alive_puppets().filter(|p| p.entity != id) {
        let to = p.position - feet;
        assert!(to.dot(cam.forward()) > 1.0, "{to}");
    }
}

#[test]
fn skip_ends_a_level_that_names_a_next_one() {
    let mut s = session();
    assert!(!s.cheat_skip_level(), "the test room has none");
    assert!(!s.level_statistics(0).cheated);
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 0.0])),
        ..Record::new(1, "CChapterInfoEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member(
        "CChapterInfoEntity",
        "4",
        RecordValue::Text("Levels/1_2_Next/1_2_Next.wld".into()),
    );
    s.gameplay.spawn_records(&[record]);
    assert_eq!(s.level_exit(), None);
    assert!(s.cheat_skip_level());
    assert_eq!(s.level_exit(), Some("Levels/1_2_Next/1_2_Next.wld"));
    assert!(s.level_statistics(0).cheated);
}

#[test]
fn give_hands_out_health_armour_weapons_and_ammunition() {
    use crate::weapon_data::AmmoKind;
    let mut s = session();
    s.set_vitals(10.0, 0.0);
    s.cheat_give(None, "health", 25).unwrap();
    s.cheat_give(None, "Armor", 30).unwrap();
    assert_eq!((s.health(), s.vitals().armor()), (35.0, 30.0));
    assert!(s.level_statistics(0).cheated);

    let mut w = bare_weapons();
    s.cheat_give(Some(&mut w), "rocketlauncher", 1).unwrap();
    assert!(w.owned().contains(6));
    s.cheat_give(Some(&mut w), "cannonballs", 3).unwrap();
    assert_eq!(w.ammo().count(AmmoKind::CannonBalls), 3);
    s.cheat_give(Some(&mut w), "all", 1).unwrap();
    for index in crate::weapon_data::player_weapon_indices() {
        assert!(w.owned().contains(index), "weapon {index}");
    }
    for kind in AmmoKind::ALL {
        assert_eq!(w.ammo().count(kind), w.ammo().most(kind), "{kind:?}");
    }
}

#[test]
fn give_refuses_what_it_cannot_hand_out_and_then_cheats_nothing() {
    let mut s = session();
    let mut w = bare_weapons();
    assert!(s.cheat_give(Some(&mut w), "banana", 1).is_err());
    assert!(s.cheat_give(None, "uzi", 1).is_err(), "no weapons here");
    assert!(s.cheat_give(None, "all", 1).is_err());
    assert!(!s.level_statistics(0).cheated);
    s.set_respawn_on_fire(true);
    s.apply_damage_to_player(bullet(100_000.0));
    assert!(!s.vitals().is_alive());
    assert!(
        s.cheat_give(None, "health", 100).is_err(),
        "the dead get nothing"
    );
}

#[test]
fn a_blow_on_a_puppet_kicks_its_body_and_puts_the_impulse_in_the_record() {
    use crate::enemy_attacks::{Blow, EnemyAttackProfile, KnockOutParams};
    let mut s = session();
    let cam = s.camera();
    let at = cam.position + cam.forward() * 12.0 - Vec3::Y * 1.6;
    let swinger = spawn_test_puppet(&mut s, 1, at);
    let other = spawn_test_puppet(&mut s, 2, at + Vec3::X * 2.0);
    let victim = s.gameplay.puppet_mut(other).unwrap();
    victim.senses.sensitivity = crate::senses::Sensitivity::DeadHorse;
    (victim.health, victim.max_health) = (1000.0, 1000.0);
    s.gameplay.puppet_mut(swinger).unwrap().blackboard.foe = Some(crate::foe::Foe::Puppet(other));
    run(&mut s, &PlayInput::default(), 0.2);
    let blow = Blow {
        radius: 3.0,
        origin: None,
        damage_type: DamageType::Punch,
        kick_impulse: 1000.0,
        launch_heading: 0.0,
        launch_pitch: 0.0,
        environment_damage: None,
    };
    let z = |s: &PlaySession| s.gameplay.puppet(other).unwrap().position.z;
    let before = z(&s);
    s.land_enemy_blow(swinger, 1.0, AttackGeometry::Blow(blow));
    run(&mut s, &PlayInput::default(), 0.5);
    // The swinger's front is -Z.
    assert!(before - z(&s) > 1.0, "{before} -> {}", z(&s));
    // Its knock-out goes by the blast's kick impulse, not by the one point of damage.
    s.gameplay.puppet_mut(other).unwrap().attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: None,
        shoot: None,
        knockout: Some(KnockOutParams {
            kick_impulse: 500.0,
            sleep: 2.0,
        }),
    });
    run(&mut s, &PlayInput::default(), 0.5);
    s.gameplay.puppet_mut(swinger).unwrap().blackboard.foe = Some(crate::foe::Foe::Puppet(other));
    s.land_enemy_blow(swinger, 1.0, AttackGeometry::Blow(blow));
    assert!(matches!(
        s.gameplay.puppet(other).unwrap().ko,
        crate::entities::KnockOutState::Down { .. }
    ));
}

#[test]
fn the_damage_of_a_blast_does_not_push_the_player() {
    let mut s = session();
    let before = s.walker.velocity;
    s.apply_damage_to_player(Damage {
        amount: 50.0,
        damage_type: DamageType::Explosion,
        dealer: Dealer::World,
        direction: Vec3::X,
        point: s.camera().position,
    });
    assert!(s.health() < crate::player::NOMINAL_HEALTH);
    assert_eq!(s.walker.velocity, before);
}

/// T09-801: the data's commonest blow (1,000 at 15 degrees up) throws the player at 10 m/s, and the
/// ground and the fall bring him to rest a few metres on.
#[test]
fn a_usual_blow_throws_the_player_a_few_metres() {
    use crate::enemy_attacks::Blow;
    let mut s = session();
    let who = shooter_facing_the_player(&mut s, 106);
    run(&mut s, &PlayInput::default(), 0.5);
    let blow = Blow {
        radius: 3.0,
        origin: None,
        damage_type: DamageType::Punch,
        kick_impulse: 1000.0,
        launch_heading: 0.0,
        launch_pitch: 15.0,
        environment_damage: None,
    };
    let (start, before) = (s.walker.position, s.walker.velocity);
    s.land_enemy_blow(who, 1.0, AttackGeometry::Blow(blow));
    let push = s.walker.velocity - before;
    assert!((push.length() - 10.0).abs() < 1e-3, "{push:?}");
    assert!(push.y > 2.0 && !s.walker.grounded, "lifted: {push:?}");
    s.gameplay.puppet_mut(who).unwrap().alive = false;
    run(&mut s, &PlayInput::default(), 3.0);
    let way = s.walker.position - start;
    let along = Vec3::new(way.x, 0.0, way.z).length();
    println!("thrown {along} m");
    assert!(along > 0.8 && along < 6.0, "{along}");
}

#[test]
fn the_floor_material_slows_the_walk() {
    // The same walk on a plain floor and on one of speed 0.5 (`docs/re/mat.md`).
    let walked = |multiplier: f32| {
        let mut room = LevelScene::test_room();
        for model in &mut room.models {
            if let Some(c) = &mut model.collision {
                c.surfaces.materials = vec!["Content/Test/Mud.mat".into()];
                c.surfaces.triangles = vec![1; c.indices.len() / 3];
            }
        }
        let room = Arc::new(room);
        let physics = build_static(&room).unwrap();
        let mut s = PlaySession::new(room, physics);
        s.gameplay.surfaces =
            crate::free_body::SurfaceTable::new(vec![crate::free_body::Surface::DEFAULT])
                .with_speeds(vec![crate::free_body::MaterialSpeed {
                    multiplier,
                    players_only: true,
                }]);
        run(&mut s, &PlayInput::default(), 0.5);
        let from = s.feet();
        run(&mut s, &forward(), 0.5);
        (s.feet() - from).length()
    };
    let (plain, slowed) = (walked(1.0), walked(0.5));
    assert!(
        slowed < plain * 0.6 && slowed > plain * 0.3,
        "{slowed} of {plain}"
    );
}

/// T09-823: the throw's pitch raises the window the barrel may turn in: a high lob leaves as aimed, not cut to the
/// level window.
#[test]
fn a_lob_leaves_through_the_raised_barrel_window() {
    let climb = |pitch: f32| {
        let mut s = session();
        let who = shooter_facing_the_player(&mut s, 100);
        let spec = crate::aim::AimSpec {
            decline_pitch: 10.0,
            ..crate::aim::AimSpec::STAND_IN
        };
        let lob = ProjectileClass {
            falls_under_gravity: true,
            ..flat_class(40.0)
        };
        let aim = ShotAim {
            spec,
            pitch,
            ..ShotAim::STAND_IN
        };
        s.fire_enemy_shot(who, EnemyShot::Projectile(lob, 1), aim);
        let velocity = s.projectiles().views().next().expect("lobbed").velocity;
        (velocity.y / velocity.length()).asin().to_degrees()
    };
    assert!(climb(0.0) < 11.0, "{}", climb(0.0));
    let raised = climb(std::f32::consts::FRAC_PI_4);
    assert!(raised > 35.0, "{raised}");
}

/// T04-146: the friction of the floor reaches the player's walk. Hardwood, the floor the walker's
/// rates were measured on, gives exactly those; ice starts and stops far slower.
#[test]
fn the_floor_s_friction_reaches_the_player_s_walk() {
    // The speed a fifth of a second after the push, in a room of friction `friction`.
    let started = |friction: Option<f32>| {
        let mut room = LevelScene::test_room();
        for model in &mut room.models {
            if let Some(c) = &mut model.collision {
                c.surfaces.materials = vec!["Content/Test/Floor.mat".into()];
                c.surfaces.triangles = vec![1; c.indices.len() / 3];
            }
        }
        let room = Arc::new(room);
        let physics = build_static(&room).unwrap();
        let mut s = PlaySession::new(room, physics);
        if let Some(friction) = friction {
            s.gameplay.surfaces =
                crate::free_body::SurfaceTable::new(vec![crate::free_body::Surface {
                    friction,
                    ..crate::free_body::Surface::DEFAULT
                }]);
        }
        run(&mut s, &PlayInput::default(), 0.5);
        run(&mut s, &forward(), 0.1);
        let from = s.feet();
        run(&mut s, &forward(), 0.05);
        (s.feet() - from).length()
    };
    let unread = started(None);
    let hardwood = started(Some(0.447_21));
    assert_eq!(unread, hardwood);
    let ice = started(Some(0.173));
    assert!(ice < hardwood * 0.6, "{ice} of {hardwood}");
    assert_eq!(started(Some(0.775)), hardwood, "stone stays as it was");
}

/// T08-146: the grab and the throw play on the body of the player on this screen. A guest's, run here by the host for him, were
/// kept in his parked seat and taken by nobody: a server (which never draws) kept sixteen bytes for each of them for good.
#[test]
fn only_the_body_on_this_screen_is_told_to_grab_and_throw() {
    let mut s = session();
    let guest = crate::coop::PlayerSlot(1);
    assert!(s.seat_player(guest, "Guest"));
    for _ in 0..500 {
        s.as_seat(guest, |s| {
            s.player_sound("ObjectGrab");
            s.player_sound("ObjectThrowPrepare");
            s.player_sound("ObjectThrow");
        });
    }
    let waiting = |s: &PlaySession| {
        s.sizes()
            .into_iter()
            .find(|(name, _)| *name == "body terms")
            .map(|(_, n)| n)
    };
    assert_eq!(waiting(&s), Some(0), "the guest's are not kept");
    let parked = s.parked[guest.index()].as_ref().expect("parked");
    assert!(parked.body_terms.is_empty());
    // The player of this screen has his, taken once.
    s.player_sound("ObjectGrab");
    s.player_sound("Whatever");
    assert_eq!(s.take_body_terms(), vec!["ObjectGrab"]);
    assert!(s.take_body_terms().is_empty());
}
