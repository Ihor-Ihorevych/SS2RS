use std::f32::consts::{FRAC_PI_2, PI};

use ss2_core::math::Vec3;
use ss2_format_cb::MoverKind as CbMover;
use ss2_physics::query::QueryWorld;
use ss2_sim::EntityId;

use super::*;
use crate::ai::AiProfile;
use crate::entities::GameplayWorld;
use crate::motion::tests::{cb_band, walked, walker, world_with};
use crate::motion::{MA_CAN_MOVE_BACKWARD, MA_CAN_STRAFE_H, MA_WALK, Motion};
use crate::puppet_anim::AnimIntent;

const DT: f32 = 1.0 / 60.0;

fn deg(d: f32) -> f32 {
    d.to_radians()
}

fn input(yaw: f32, want: Option<f32>, look: Look, abilities: u32) -> TurnInput {
    TurnInput {
        yaw,
        dt: DT,
        want,
        look,
        moving_rate: deg(360.0),
        standing_rate: deg(90.0),
        allowed_angle: 45.0,
        abilities,
        cone: deg(90.0),
    }
}

#[test]
fn headings_follow_the_engine_s_convention() {
    // 0 faces -Z; a positive heading turns towards -X.
    assert!((direction_of(0.0) - Vec3::NEG_Z).length() < 1e-6);
    assert!((direction_of(FRAC_PI_2) - Vec3::NEG_X).length() < 1e-6);
    assert!((direction_of(-FRAC_PI_2) - Vec3::X).length() < 1e-6);
    for h in [-3.0, -1.0, 0.0, 0.3, 2.0, 3.1] {
        assert!((heading_of(direction_of(h)) - h).abs() < 1e-5, "{h}");
    }
    assert!((wrap(3.0 * PI / 2.0) + FRAC_PI_2).abs() < 1e-5);
    assert!((wrap(-3.5 * PI) - FRAC_PI_2).abs() < 1e-4);
    assert!((wrap(PI) + PI).abs() < 1e-5, "[-pi, pi)");
}

#[test]
fn only_a_puppet_that_cannot_strafe_needs_to_face_its_way_to_walk() {
    // Facing -Z, wanting to go 30 degrees to the left: inside 45, outside 20.
    let want = deg(30.0);
    assert!(can_thrust(0.0, want, MA_WALK, 45.0));
    assert!(!can_thrust(0.0, want, MA_WALK, 20.0));
    // Straight behind: no, unless it can walk backward (either end of the axis counts).
    assert!(!can_thrust(0.0, PI, MA_WALK, 45.0));
    assert!(can_thrust(0.0, PI, MA_WALK | MA_CAN_MOVE_BACKWARD, 45.0));
    // A strafer always walks; 180 degrees allows everything but the exact opposite.
    assert!(can_thrust(0.0, PI, MA_WALK | MA_CAN_STRAFE_H, 10.0));
    assert!(can_thrust(0.0, deg(170.0), MA_WALK, 180.0));
}

#[test]
fn the_quadrant_follows_the_abilities_and_cuts_at_60_and_120_degrees() {
    let all = MA_WALK | MA_CAN_STRAFE_H | MA_CAN_MOVE_BACKWARD;
    for (relative, walk_only, strafer, full) in [
        (0.0, 0, 0, 0),
        (deg(59.0), 0, 0, 0),
        (deg(61.0), 0, 1, 1),
        (deg(-61.0), 0, -1, -1),
        (deg(119.0), 0, 1, 1),
        (deg(121.0), 0, 0, 2),
        (deg(-179.0), 0, 0, 2),
    ] {
        assert_eq!(quadrant(relative, MA_WALK), walk_only, "{relative}");
        assert_eq!(quadrant(relative, MA_WALK | MA_CAN_STRAFE_H), strafer);
        assert_eq!(quadrant(relative, all), full, "{relative}");
    }
}

#[test]
fn a_puppet_told_to_chase_a_foe_behind_it_turns_at_the_standing_rate_and_walks_once_facing() {
    // Cannot strafe, may walk within 45 degrees; the foe is straight behind (+Z).
    let want = heading_of(Vec3::Z);
    let mut turning = Turning::default();
    let mut yaw = 0.0;
    let mut walking_from = None;
    let mut turned_before_walking = 0.0;
    for tick in 0..240 {
        let out = turning.step(&input(yaw, Some(want), Look::At(want), MA_WALK));
        if out.thrust && walking_from.is_none() {
            walking_from = Some(tick);
        }
        if walking_from.is_none() {
            // 90 degrees a second while it stands: 1.5 degrees a step, no more.
            assert!(out.turned.abs() <= deg(90.0) * DT + 1e-6, "{}", out.turned);
            turned_before_walking += out.turned.abs();
        }
        yaw = out.yaw;
    }
    let tick = walking_from.expect("it ends up facing its way");
    // 180 degrees round to within 45 of it: 135 degrees at 90 per second is 1.5 s (90 steps).
    assert!((88..=92).contains(&tick), "walks from step {tick}");
    assert!((turned_before_walking - deg(135.0)).abs() < deg(3.0));
    assert!(wrap(yaw - want).abs() < 1e-4, "and keeps facing it");
}

#[test]
fn once_walking_the_moving_rate_applies() {
    let mut turning = Turning::default();
    // Facing 20 degrees off its way, inside the walking angle, the moving rate (360/s) turns it.
    let out = turning.step(&input(0.0, Some(deg(20.0)), Look::Ahead, MA_WALK));
    assert!(out.thrust);
    assert!((out.turned - deg(6.0)).abs() < 1e-5, "{}", out.turned);
}

#[test]
fn a_look_at_foe_mover_faces_the_foe_while_a_strafer_walks_sideways() {
    let all = MA_WALK | MA_CAN_STRAFE_H | MA_CAN_MOVE_BACKWARD;
    // Walking east (-90 degrees), the foe to the north (-Z, heading 0): the body faces the foe.
    let walk = heading_of(Vec3::X);
    let mut turning = Turning::default();
    let mut yaw = walk;
    for _ in 0..120 {
        let out = turning.step(&input(yaw, Some(walk), Look::At(0.0), all));
        assert!(out.thrust);
        yaw = out.yaw;
    }
    assert!(yaw.abs() < 1e-4, "faces the foe: {yaw}");
    // Backing away from the foe it faces the foe too.
    let walk = heading_of(Vec3::Z);
    let mut turning = Turning::default();
    let mut yaw = walk;
    for _ in 0..120 {
        yaw = turning
            .step(&input(yaw, Some(walk), Look::At(0.0), all))
            .yaw;
    }
    assert!(wrap(yaw).abs() < 1e-4, "{yaw}");
    // A puppet that cannot strafe faces where it goes, whatever it looks at.
    let mut turning = Turning::default();
    let walk = heading_of(Vec3::X);
    let mut yaw = 0.0;
    for _ in 0..120 {
        yaw = turning
            .step(&input(yaw, Some(walk), Look::At(0.0), MA_WALK))
            .yaw;
    }
    assert!((yaw - walk).abs() < 1e-4, "{yaw}");
    // Look-ahead means the same for a strafer.
    let mut turning = Turning::default();
    let mut yaw = 0.0;
    for _ in 0..120 {
        yaw = turning.step(&input(yaw, Some(walk), Look::Ahead, all)).yaw;
    }
    assert!((yaw - walk).abs() < 1e-4, "{yaw}");
}

#[test]
fn a_quadrant_change_needs_ten_degrees_of_hysteresis() {
    let all = MA_WALK | MA_CAN_STRAFE_H;
    let mut turning = Turning::default();
    // Look 62 degrees to the left of the walking direction: the left quadrant.
    turning.step(&input(0.0, Some(0.0), Look::At(deg(62.0)), all));
    assert_eq!(turning.quadrant, 1);
    // Back to 55 (inside 60, but within 10 of 62): it stays.
    turning.step(&input(0.0, Some(0.0), Look::At(deg(55.0)), all));
    assert_eq!(turning.quadrant, 1);
    // 40 degrees: 22 away from where the quadrant was chosen: forward again.
    turning.step(&input(0.0, Some(0.0), Look::At(deg(40.0)), all));
    assert_eq!(turning.quadrant, 0);
}

#[test]
fn a_standing_puppet_turns_only_beyond_its_look_cone_and_then_keeps_turning() {
    let mut turning = Turning::default();
    let mut yaw = 0.0;
    // The foe 60 degrees off, cone 90: nothing happens.
    for _ in 0..30 {
        let out = turning.step(&input(yaw, None, Look::At(deg(60.0)), MA_WALK));
        assert_eq!(out.turned, 0.0);
        assert!(!out.thrust);
        yaw = out.yaw;
    }
    // The foe moves to 100 degrees: the body turns to it at the standing rate and, once it has
    // started, goes all the way although it is soon inside the cone.
    let mut first = None;
    for tick in 0..120 {
        let out = turning.step(&input(yaw, None, Look::At(deg(100.0)), MA_WALK));
        if first.is_none() && out.turned != 0.0 {
            first = Some(tick);
            assert!((out.turned - deg(1.5)).abs() < 1e-5, "{}", out.turned);
        }
        yaw = out.yaw;
    }
    assert_eq!(first, Some(0));
    assert!((yaw - deg(100.0)).abs() < 1e-4, "{yaw}");
    // Under look-ahead (cone 0) a standing puppet keeps its heading.
    let mut turning = Turning::default();
    let mut look_ahead = input(0.5, None, Look::Ahead, MA_WALK);
    look_ahead.cone = 0.0;
    assert_eq!(turning.step(&look_ahead).turned, 0.0);
}

#[test]
fn a_puppet_with_a_goal_point_snaps_within_a_twentieth_of_a_second_of_turning() {
    let mut turning = Turning::default();
    let fast = input(0.0, Some(deg(10.0)), Look::Ahead, MA_WALK | MA_CAN_STRAFE_H);
    // 10 degrees at 360 per second is within 0.05 s of turning (18 degrees): one step lands it,
    // although a step may turn only 6.
    let out = turning.step(&fast);
    assert!((out.yaw - deg(10.0)).abs() < 1e-5);
    // Without a goal point the window is one step: 6 degrees.
    let mut standing = input(0.0, None, Look::At(deg(10.0)), MA_WALK);
    standing.standing_rate = deg(360.0);
    standing.cone = 0.0;
    let out = Turning::default().step(&standing);
    assert!((out.turned - deg(6.0)).abs() < 1e-5, "{}", out.turned);
    // No limit (3e38 degrees a second in four records) and no rate at all are both safe.
    let mut unlimited = input(0.0, None, Look::At(1.0), MA_WALK);
    unlimited.standing_rate = f32::MAX;
    unlimited.cone = 0.0;
    assert!((Turning::default().step(&unlimited).yaw - 1.0).abs() < 1e-5);
    unlimited.standing_rate = 0.0;
    assert_eq!(Turning::default().step(&unlimited).turned, 0.0);
}

// ---- `think_ai` -----------------------------------------------------------------------------------

fn walker_with(abilities: u32, allowed: f32, standing: f32, moving: f32) -> Motion {
    let mut m = walker();
    m.abilities = abilities;
    m.allowed_angle = allowed;
    m.look_cone = 60.0;
    for e in m.environments.iter_mut().flatten() {
        e.standing_rotation = crate::motion::Range {
            min: standing,
            max: standing,
        };
        e.moving_rotation = crate::motion::Range {
            min: moving,
            max: moving,
        };
    }
    m
}

fn tick(world: &mut GameplayWorld, foe: Vec3) {
    let physics = QueryWorld::new();
    world.think_ai(&physics, &[foe], &AiProfile::default(), DT);
}

/// The puppets see `foe` and wait out their reaction delay: the next tick takes it as the foe.
fn react(world: &mut GameplayWorld, foe: Vec3) {
    world.wait_out_reaction_delay(&QueryWorld::new(), &[foe], &AiProfile::default());
}

fn heading_of_puppet(world: &GameplayWorld, id: EntityId) -> f32 {
    let (_, rotation, _) = world
        .puppet(id)
        .unwrap()
        .model_transform
        .to_scale_rotation_translation();
    let forward = rotation * Vec3::NEG_Z;
    heading_of(Vec3::new(forward.x, 0.0, forward.z))
}

#[test]
fn a_walking_enemy_turns_to_a_foe_behind_it_and_only_then_walks() {
    // Facing -Z with the foe 50 m behind (+Z); it cannot strafe and must face within 10 degrees.
    let motion = walker_with(MA_WALK, 10.0, 90.0, 360.0);
    let (mut w, id) = world_with(
        vec![cb_band("Far", 500.0, 1.0, 1.0)],
        vec![],
        1,
        Some(motion),
    );
    let foe = Vec3::new(0.0, 0.0, 50.0);
    react(&mut w, foe);
    let mut still_for = 0;
    let mut previous = heading_of_puppet(&w, id);
    for _ in 0..240 {
        tick(&mut w, foe);
        let p = w.puppet(id).unwrap();
        let now = heading_of_puppet(&w, id);
        if p.position.z < 0.01 {
            // Not walking yet: turning on the spot by at most the standing rate.
            still_for += 1;
            assert!(wrap(now - previous).abs() <= deg(90.0) * DT + 1e-4);
            assert!(
                matches!(p.anim, AnimIntent::TurnLeft | AnimIntent::TurnRight),
                "the turn animation: {:?}",
                p.anim
            );
        }
        previous = now;
    }
    // 170 degrees at 90 per second, minus the snap window: about 1.8 s.
    assert!((100..=115).contains(&still_for), "stood {still_for} steps");
    let p = w.puppet(id).unwrap();
    assert!(p.position.z > 5.0, "then it walked: {}", p.position.z);
    assert!(wrap(heading_of_puppet(&w, id) - heading_of(Vec3::Z)).abs() < deg(5.0));
}

#[test]
fn a_strafer_that_looks_at_the_foe_circles_with_its_body_facing_it() {
    let mut band = cb_band("Near", 40.0, 1.0, 1.0);
    let mover = band.mover.as_mut().unwrap();
    mover.kind = CbMover::CircleAroundFoe {
        inner_range: 8.0,
        outer_range: 16.0,
        change_direction_time_min: 0.0,
        change_direction_time_max: 0.0,
        initial_direction: 1,
    };
    mover.look_at_foe = true;
    let motion = walker_with(MA_WALK | MA_CAN_STRAFE_H, 45.0, 360.0, 360.0);
    let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
    let foe = Vec3::new(0.0, 0.0, -25.0);
    let mut worst: f32 = 0.0;
    let mut moved_sideways = 0.0;
    for t in 0..600 {
        tick(&mut w, foe);
        if t > 120 {
            let p = w.puppet(id).unwrap();
            let to_foe = Vec3::new(foe.x - p.position.x, 0.0, foe.z - p.position.z);
            let off = wrap(heading_of(to_foe) - heading_of_puppet(&w, id)).abs();
            worst = worst.max(off);
            moved_sideways = p.position.x;
        }
    }
    assert!(moved_sideways.abs() > 5.0, "it circled: {moved_sideways}");
    // The body stays within the quadrant's 45 degrees (plus the hysteresis) of the foe.
    assert!(
        worst < deg(60.0),
        "worst angle to the foe {}",
        worst.to_degrees()
    );
}

#[test]
fn a_mover_that_does_not_look_at_the_foe_faces_where_it_walks() {
    let mut band = cb_band("Far", 500.0, 1.0, 1.0);
    band.mover.as_mut().unwrap().look_at_foe = false;
    let motion = walker_with(MA_WALK | MA_CAN_STRAFE_H, 45.0, 360.0, 360.0);
    let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
    // The foe to the east: the puppet walks east and faces east.
    let foe = Vec3::new(60.0, 0.0, 0.0);
    for _ in 0..120 {
        tick(&mut w, foe);
    }
    assert!(wrap(heading_of_puppet(&w, id) - heading_of(Vec3::X)).abs() < deg(2.0));
    assert!(w.puppet(id).unwrap().position.x > 5.0);
}

#[test]
fn a_standing_puppet_faces_a_foe_outside_its_cone_and_ignores_one_inside() {
    // `DontMove` band, look at foe: it stands and turns to the foe at the standing rate.
    let mut band = cb_band("Far", 500.0, 1.0, 1.0);
    band.mover.as_mut().unwrap().kind = CbMover::DontMove;
    let motion = walker_with(MA_WALK, 45.0, 90.0, 360.0);
    let (mut w, id) = world_with(vec![band.clone()], vec![], 1, Some(motion));
    // 30 degrees to one side: inside the 60 degree cone, no turn at all.
    let near = Vec3::new(-30.0 * deg(30.0).tan(), 0.0, -30.0);
    for _ in 0..60 {
        tick(&mut w, near);
    }
    assert!(heading_of_puppet(&w, id).abs() < 1e-4);
    assert_eq!(w.puppet(id).unwrap().position, Vec3::ZERO);
    // Directly behind: it turns all the way round, standing still.
    let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
    let behind = Vec3::new(0.0, 0.0, 30.0);
    for _ in 0..240 {
        tick(&mut w, behind);
    }
    assert!(wrap(heading_of_puppet(&w, id) - PI).abs() < deg(2.0));
    assert_eq!(w.puppet(id).unwrap().position, Vec3::ZERO);
}

/// `CBAVTFoeAngle` and `SBALocalMove` read the puppet's facing from its model: it now changes.
#[test]
fn the_foe_angle_term_measures_against_the_live_facing() {
    use crate::action_select::foe_angle;
    let mut band = cb_band("Far", 500.0, 1.0, 1.0);
    band.mover.as_mut().unwrap().kind = CbMover::DontMove;
    let motion = walker_with(MA_WALK, 45.0, 360.0, 360.0);
    let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
    let foe = Vec3::new(0.0, 0.0, 30.0);
    let angle = |w: &GameplayWorld| {
        let p = w.puppet(id).unwrap();
        foe_angle(heading_of_puppet(w, id), 0.0, foe - p.position)
            .0
            .abs()
    };
    assert!(
        (angle(&w) - 180.0).abs() < 1.0,
        "the foe is behind it at first"
    );
    for _ in 0..60 {
        tick(&mut w, foe);
    }
    assert!(angle(&w) < 2.0, "{}", angle(&w));
}

#[test]
fn a_local_move_is_held_until_the_body_faces_its_direction() {
    use ss2_format_cb::{ActionKind as CbAction, LocalMoveAction, Moment as CbMoment};
    // A scripted step towards the foe that looks ahead: a puppet that cannot strafe turns to it
    // first (90 degrees a second standing, 10 degrees of walking angle) and then steps.
    let mut band = cb_band("Far", 500.0, 1.0, 1.0);
    band.handler = crate::behavior::tests::handler(
        CbMoment::Action,
        vec![crate::behavior::tests::action(
            CbAction::LocalMove(Box::new(LocalMoveAction {
                heading: 0.0,
                forward_velocity_ratio: 1.0,
                up_velocity_ratio: 0.0,
                velocity_ratio_clamp: 1.0,
                force_pose: false,
                pose: 0,
                disable_strafing: false,
                look_ahead: true,
                wait_before_move: 0.0,
                auto_off_time: 3.0,
                wait_after_move: 0.0,
            })),
            1.0,
        )],
    );
    let motion = walker_with(MA_WALK, 10.0, 90.0, 360.0);
    let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
    let foe = Vec3::new(60.0, 0.0, 0.0);
    react(&mut w, foe);
    // The think point starts the move on the first tick; the body then turns from -Z to +X.
    for _ in 0..30 {
        tick(&mut w, foe);
    }
    assert!(w.puppet(id).unwrap().actions.is_busy(), "the move runs");
    assert!(
        w.puppet(id).unwrap().position.x.abs() < 1e-4,
        "still standing: {:?}",
        w.puppet(id).unwrap().position
    );
    let turned_so_far = heading_of_puppet(&w, id);
    assert!(
        turned_so_far < -deg(10.0),
        "turning towards +X: {turned_so_far}"
    );
    for _ in 0..180 {
        tick(&mut w, foe);
    }
    assert!(w.puppet(id).unwrap().position.x > 1.0, "then it stepped");
    assert!(wrap(heading_of_puppet(&w, id) - heading_of(Vec3::X)).abs() < deg(3.0));
}

#[test]
fn the_band_s_rotation_multipliers_scale_the_turn_rate() {
    let rate = |standing: f32| {
        let mut band = cb_band("Far", 500.0, 1.0, 1.0);
        band.mover.as_mut().unwrap().kind = CbMover::DontMove;
        band.velocity.standing_rotation = standing;
        let motion = walker_with(MA_WALK, 45.0, 90.0, 360.0);
        let (mut w, id) = world_with(vec![band], vec![], 1, Some(motion));
        react(&mut w, Vec3::new(0.0, 0.0, 30.0));
        for _ in 0..30 {
            tick(&mut w, Vec3::new(0.0, 0.0, 30.0));
        }
        heading_of_puppet(&w, id).abs()
    };
    let (one, two) = (rate(1.0), rate(2.0));
    assert!((one - deg(45.0)).abs() < deg(1.0), "{}", one.to_degrees());
    assert!((two / one - 2.0).abs() < 0.05, "{one} {two}");
}

#[test]
fn a_puppet_without_a_movement_record_keeps_its_heading() {
    // The earlier behaviour (no record resolved: nothing to turn by).
    let (mut w, id) = world_with(vec![cb_band("Far", 500.0, 1.0, 1.0)], vec![], 1, None);
    let x = walked(&mut w, id, 1.0);
    assert!(x > 3.0);
    assert!(heading_of_puppet(&w, id).abs() < 1e-5);
}

/// Data-gated: the turn rates, cones and walking angles of every placed puppet, printed per file,
/// and the two things that must hold for the rules to be usable: a puppet that must face its way
/// to walk can turn on the spot, and every puppet has a record for the medium it is in.
#[test]
fn every_placed_puppet_s_turn_rates_resolve_and_none_can_get_stuck() {
    use crate::motion::tests::placed_triples;
    use ss2_format_cb::{Medium, VelocityAdjuster};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let ones = VelocityAdjuster::default();
    let mut stuck = Vec::new();
    let mut table = std::collections::BTreeMap::new();
    let (mut gated, mut strafers, mut unlimited) = (0, 0, 0);
    let triples = placed_triples(&vfs);
    for (ep, _, _) in triples.keys() {
        let Some(m) = Motion::read(&vfs, ep) else {
            continue;
        };
        let name = ep.rsplit('/').next().unwrap_or(ep).to_string();
        let abilities = m.abilities;
        let medium = m.medium(abilities);
        let Some(env) = m.environment(medium) else {
            stuck.push(format!("{name}: no record for {medium:?}"));
            continue;
        };
        let moving = env.turn_rate(true, 0.5, &ones).to_degrees();
        let standing = env.turn_rate(false, 0.5, &ones).to_degrees();
        let strafes = abilities & MA_CAN_STRAFE_H != 0;
        let needs_facing = !strafes && m.allowed_angle < 180.0;
        if table.contains_key(&name) {
            continue;
        }
        strafers += usize::from(strafes);
        gated += usize::from(needs_facing);
        unlimited += usize::from(moving > 1e6 || standing > 1e6);
        if needs_facing && standing <= 0.0 {
            stuck.push(format!(
                "{name}: must face its way but cannot turn standing"
            ));
        }
        table.insert(
            name,
            format!(
                "{medium:?}: moving {moving:.0} deg/s, standing {standing:.0}, walks within {} deg{}, look cone {}",
                m.allowed_angle,
                if strafes { " (strafes: always)" } else { "" },
                m.look_cone,
            ),
        );
    }
    for (name, row) in &table {
        eprintln!("{name:<32} {row}");
    }
    eprintln!(
        "{} puppet files: {strafers} strafe, {gated} must face their way to walk, {unlimited} have an unlimited rate",
        table.len()
    );
    assert!(stuck.is_empty(), "{stuck:?}");
    // The retail Kleer: 1,000 to 1,100 degrees a second, walks only within 10 degrees of its way.
    let kleer = table.get("Kleer.ep").expect("a placed Kleer");
    assert!(kleer.contains("walks within 10 deg"), "{kleer}");
    let kleer_path = triples
        .keys()
        .map(|(ep, _, _)| ep)
        .find(|ep| ep.to_ascii_lowercase().ends_with("/kleer.ep"))
        .unwrap();
    let k = Motion::read(&vfs, kleer_path).unwrap();
    let land = k.environment(Medium::Land).unwrap();
    assert!((land.turn_rate(true, 0.0, &ones).to_degrees() - 1000.0).abs() < 0.01);
    assert!((land.turn_rate(true, 1.0, &ones).to_degrees() - 1100.0).abs() < 0.01);
}

/// T09-858: an aircraft's turn slows with what is left of it, under its angle for full steering.
#[test]
fn an_aircraft_s_turn_slows_as_it_comes_round() {
    let within = 45f32.to_radians();
    let turned = |left: f32| {
        let step = input(0.0, Some(left.to_radians()), Look::Ahead, 0);
        Turning::default().step_eased(&step, within).turned / (step.moving_rate * step.dt)
    };
    // Full speed beyond the angle, or the standing one when it does not walk that way yet.
    let step = input(0.0, Some(90f32.to_radians()), Look::Ahead, 0);
    let far = Turning::default().step_eased(&step, within).turned;
    assert!((far - step.standing_rate * step.dt).abs() < 1e-5, "{far}");
    assert!((turned(22.5) - 0.5).abs() < 1e-3, "{}", turned(22.5));
    assert!((turned(9.0) - 0.2).abs() < 1e-3, "{}", turned(9.0));
}
