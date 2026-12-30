//! The swing of `1_6_inside_temple` in a play session on the procedural test room (T09-915): a plank
//! on a hinge of the level, the player on it.

use std::sync::Arc;

use super::*;
use ss2_core::math::Mat4;
use ss2_physics::geometry::Ray;
use ss2_physics::query::{ColliderId, QueryFilter, SpatialQuery};
use ss2_sim::EntityId;
use ss2_world::collision::build_static;
use ss2_world::scene::LevelScene;

const DT: f32 = 1.0 / 60.0;
/// Where the plank's top is, over the floor of the room.
const TOP: f32 = 2.15;

fn session() -> PlaySession {
    let room = Arc::new(LevelScene::test_room());
    let physics = build_static(&room).unwrap();
    PlaySession::new(room, physics)
}

/// A plank 4 m by 4 m, 625 kilograms, whose middle is 2 m over the floor, on a hinge along X 12 m above
/// it, 30 degrees to each side.
fn with_swing() -> (PlaySession, EntityId) {
    let mut s = session();
    let plank = s.gameplay.test_hang_box_prop(
        900,
        Vec3::new(0.0, 2.0, 0.0),
        Vec3::new(2.0, 0.15, 2.0),
        625.0,
        Vec3::new(0.0, 14.0, 0.0),
    );
    assert!(s.gameplay.prop(plank).unwrap().swing().is_none());
    assert!(s.gameplay.prop(plank).unwrap().hung().is_some());
    s.gameplay.place_colliders(&mut s.physics);
    (s, plank)
}

fn angle(s: &PlaySession, plank: EntityId) -> f32 {
    s.gameplay
        .prop(plank)
        .unwrap()
        .hung()
        .expect("it hangs")
        .angle()
}

/// Whether the feet stand on the plank's top, within a few centimetres, and on nothing else.
fn on_the_plank(s: &PlaySession, plank: EntityId) -> bool {
    let feet = s.walker.position;
    let ray = Ray::new(feet + Vec3::Y * 1.0, Vec3::NEG_Y).unwrap();
    let hit = s.physics.raycast(&ray, 3.0, &QueryFilter::default());
    s.walker.grounded
        && s.walker.ground_collider() == Some(ColliderId(plank.to_u64()))
        && hit.is_some_and(|h| {
            h.collider == Some(ColliderId(plank.to_u64())) && (h.distance - 1.0).abs() < 0.05
        })
}

fn run(s: &mut PlaySession, input: &PlayInput, ticks: usize) {
    for _ in 0..ticks {
        s.update(input, DT);
    }
}

#[test]
fn a_player_who_jumps_on_the_swing_sets_it_swinging_and_stays_on_it_over_hundreds_of_ticks() {
    let (mut s, plank) = with_swing();
    // He drops from 1.85 m over it, a little off its middle line.
    s.teleport(Vec3::new(0.2, TOP + 1.85, 1.5));
    let mut moved = 0.0f32;
    let mut landed_at = None;
    for tick in 0..900 {
        s.update(&PlayInput::default(), DT);
        if landed_at.is_none() && s.walker.grounded {
            landed_at = Some(tick);
        }
        if landed_at.is_some() {
            assert!(
                on_the_plank(&s, plank),
                "tick {tick}: {:?}",
                s.walker.position
            );
            moved = moved.max(angle(&s, plank).abs());
        }
    }
    assert!(landed_at.is_some(), "he came down");
    assert!(
        moved > 0.01,
        "the landing and his weight turned it: {moved}"
    );
    assert!(moved < std::f32::consts::FRAC_PI_6, "inside its hinge");
    // He went with it: his feet are where the plank's top is, not where he landed.
    let a = angle(&s, plank);
    assert!(a.abs() > 0.001, "still turned at the end: {a}");

    // A blast sets the whole swing going, far past what a landing does: he is carried along its arc, not left
    // behind, not thrown off, at every tick over several swings.
    s.gameplay_mut()
        .test_shove_hung(plank, Vec3::new(0.0, 2.0, 0.0), Vec3::Z * -8000.0);
    let mut reach = (f32::MAX, f32::MIN);
    for tick in 0..600 {
        s.update(&PlayInput::default(), DT);
        assert!(
            on_the_plank(&s, plank),
            "tick {tick}: {:?}",
            s.walker.position
        );
        reach = (
            reach.0.min(s.walker.position.z),
            reach.1.max(s.walker.position.z),
        );
    }
    assert!(reach.1 - reach.0 > 4.0, "he swung with it: {reach:?}");
}

#[test]
fn he_is_not_launched_or_left_behind_by_the_swing_and_walks_off_either_side() {
    for direction in [1.0f32, -1.0] {
        let (mut s, plank) = with_swing();
        s.teleport(Vec3::new(0.0, TOP + 0.5, 0.0));
        run(&mut s, &PlayInput::default(), 120);
        assert!(on_the_plank(&s, plank));
        // Not launched: stood still a whole second, he has not left the plank nor risen over it.
        let rest = s.walker.position;
        run(&mut s, &PlayInput::default(), 60);
        assert!(on_the_plank(&s, plank));
        assert!(
            (s.walker.position.y - rest.y).abs() < 0.5,
            "{:?}",
            s.walker.position
        );
        // He walks to the edge and off it, and falls to the floor.
        let walk = PlayInput {
            movement: Vec3::new(0.0, 0.0, direction),
            ..PlayInput::default()
        };
        let mut was_on = false;
        for _ in 0..240 {
            s.update(&walk, DT);
            was_on |= on_the_plank(&s, plank);
        }
        assert!(was_on, "he walked on it first");
        assert!(
            !on_the_plank(&s, plank),
            "{direction}: {:?}",
            s.walker.position
        );
        run(&mut s, &PlayInput::default(), 60);
        assert!(
            s.walker.grounded && s.walker.position.y < 0.5,
            "{direction}: he fell to the floor: {:?}",
            s.walker.position
        );
    }
}

/// The wire does not change, and a 0.1.4 guest cannot carry its own walker: so in a team's session the swing
/// hangs as it did in 0.1.4, still.
#[test]
fn in_a_team_s_session_the_swing_hangs_still() {
    let (mut s, plank) = with_swing();
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
    assert!(s.is_coop());
    s.teleport(Vec3::new(0.2, TOP + 1.85, 1.5));
    for tick in 0..300 {
        s.update(&PlayInput::default(), DT);
        assert_eq!(angle(&s, plank), 0.0, "tick {tick}");
    }
    assert!(on_the_plank(&s, plank), "{:?}", s.walker.position);
    // He walks off all the same.
    let walk = PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    };
    run(&mut s, &walk, 240);
    assert_eq!(angle(&s, plank), 0.0);
}

/// A guest who joins a game that is swinging puts it back where 0.1.4 has it.
#[test]
fn a_guest_who_joins_a_swinging_game_has_the_swing_put_back_to_rest() {
    let (mut s, plank) = with_swing();
    s.teleport(Vec3::new(0.2, TOP + 1.85, 1.5));
    run(&mut s, &PlayInput::default(), 120);
    assert!(angle(&s, plank).abs() > 0.001);
    let revision = s.gameplay.props_revision();
    let level = Mat4::from_translation(Vec3::new(0.0, 2.0, 0.0));
    assert!(s.seat_player(crate::coop::PlayerSlot(1), "Two"));
    run(&mut s, &PlayInput::default(), 2);
    assert_eq!(angle(&s, plank), 0.0);
    assert!(s.gameplay.props_revision() > revision, "told to the guest");
    let prop = s.gameplay.prop(plank).unwrap();
    assert!(
        prop.model_transform.abs_diff_eq(level, 1e-4),
        "{:?}",
        prop.model_transform
    );
}
