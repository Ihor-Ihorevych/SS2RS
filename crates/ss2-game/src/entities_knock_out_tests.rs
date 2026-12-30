use super::*;
use crate::enemy_attacks::{EnemyAttackProfile, KnockOutParams};
use crate::entities::corpse_fall::tests::floor;
use crate::entities::{AiProfile, GameplayWorld};
use crate::limp_body::{LimpBody, LimpFall};
use ss2_sim::EntityId;

const DT: f32 = 1.0 / 60.0;

fn transition(from: i32, to: i32, direction: i32, clip: &str) -> ss2_format_mat::PoseTransition {
    ss2_format_mat::PoseTransition {
        animation: clip.to_string(),
        reverse: false,
        from,
        to,
        direction,
        speed: ss2_format_mat::MOVING_ANY,
        tools: Vec::new(),
        readiness: ss2_format_mat::MOVING_ANY,
        shield: -1,
        emotion: ss2_format_mat::MOVING_ANY,
    }
}

/// A puppet that falls down in 1 s, on its back when hit from the front, and can be knocked out for 2 s.
fn world(clips: bool) -> (GameplayWorld, EntityId) {
    let mut world = GameplayWorld::new();
    let record = crate::entities::tests::puppet_record(404, 1000, 1000, 0, 0);
    let id = world.spawn_records(&[record]).entities[0].1.unwrap();
    let puppet = world.puppet_mut(id).unwrap();
    puppet.position = Vec3::ZERO;
    puppet.model_transform = Mat4::IDENTITY;
    puppet.legged = true;
    puppet.params_path = Some("a.ep".into());
    puppet.attack = Some(EnemyAttackProfile {
        chase_speed: 0.0,
        melee: None,
        shoot: None,
        knockout: Some(KnockOutParams {
            kick_impulse: 500.0,
            sleep: 2.0,
        }),
    });
    let shape = (Vec3::new(0.3, 0.8, 0.2), Vec3::Y);
    // Lies in the clip, face up, its head behind it.
    let back = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    let shift = Vec3::new(0.0, 0.2, 0.0) - back * Vec3::Y;
    let limp = LimpBody::of_falls(vec![LimpFall::held("Down", 0.5, shape, (shift, back))]);
    let mut model = ModelClips::with_clips(
        [("Down", 1.0), ("UpFromBack", 1.5), ("UpFromFace", 1.4)].map(|(n, s)| (n.to_string(), s)),
    )
    .with_limp_body(limp);
    if clips {
        let any = ss2_format_mat::MOVING_ANY;
        model = model.with_moving_schemes(vec![ss2_format_mat::MovingAnimationScheme {
            transitions: vec![
                transition(any, pose::KNOCKED_OUT, any, "Down"),
                transition(
                    pose::KNOCKED_OUT,
                    pose::STAND,
                    direction::FORWARD,
                    "UpFromBack",
                ),
                transition(
                    pose::KNOCKED_OUT,
                    pose::STAND,
                    direction::BACKWARD,
                    "UpFromFace",
                ),
            ],
            animations: Vec::new(),
            bodies: Vec::new(),
            base: ss2_format_mat::SchemeRef::None,
        }]);
    }
    world
        .anims
        .puppet_clips
        .insert("a.ep".into(), (Arc::new(model), 0.2));
    (world, id)
}

fn shoot(world: &mut GameplayWorld, impulse: Vec3, damage: f32) {
    world.damage_targets_mut()[0].receive_damage(crate::projectile::DamageHit {
        impulse: Some(impulse),
        amount: damage,
        damage_type: crate::projectile::DamageType::Bullet,
        dealer: crate::projectile::TargetId(0),
        direction: impulse.normalize(),
        point: Vec3::Y,
    });
}

fn run(world: &mut GameplayWorld, seconds: f32) {
    let physics = floor();
    for _ in 0..(seconds / DT).round() as u32 {
        world.think_ai(
            &physics,
            &[Vec3::new(50.0, 0.0, 0.0)],
            &AiProfile::default(),
            DT,
        );
    }
}

fn clip(world: &GameplayWorld, id: EntityId) -> String {
    let playing = world.puppet(id).unwrap().locomotion.playing();
    playing.map(|p| p.clip.clone()).unwrap_or_default()
}

#[test]
fn a_knocked_out_puppet_lies_where_it_was_thrown_and_gets_up_there() {
    let (mut world, id) = world(true);
    shoot(&mut world, Vec3::new(0.0, 0.0, 600.0), 1.0);
    run(&mut world, 1.9);
    let p = world.puppet(id).unwrap();
    assert_eq!(p.anim, AnimIntent::KnockedOut);
    assert_eq!(clip(&world, id), "Down");
    assert!(p.position.z > 0.5, "it was thrown to {}", p.position);
    assert!(p.position.y.abs() < 0.1);
    let lay = p.position;

    run(&mut world, 0.4);
    assert_eq!(clip(&world, id), "UpFromBack");
    // 1.5 s less the tail.
    run(&mut world, 1.3);
    let p = world.puppet(id).unwrap();
    assert_eq!(p.ko, KnockOutState::None);
    assert!(p.position.distance(lay) < 0.2, "{} {lay}", p.position);
    let up = p.model_transform.transform_vector3(Vec3::Y);
    assert!(up.y > 0.999, "upright: {up}");
    assert!(p.model_transform.w_axis.truncate().distance(p.position) < 1e-3);
}

#[test]
fn a_model_without_a_fall_is_not_knocked_out() {
    let (mut world, id) = world(false);
    shoot(&mut world, Vec3::new(0.0, 0.0, 600.0), 1.0);
    run(&mut world, 0.1);
    let p = world.puppet(id).unwrap();
    assert_eq!(p.ko, KnockOutState::None);
    assert_ne!(p.anim, AnimIntent::KnockedOut);
}

#[test]
fn one_that_dies_lying_down_goes_on_lying() {
    let (mut world, id) = world(true);
    shoot(&mut world, Vec3::new(0.0, 0.0, 600.0), 1.0);
    run(&mut world, 1.5);
    let lay = world.puppet(id).unwrap().model_transform;
    shoot(&mut world, Vec3::new(0.0, 0.0, 10.0), 5000.0);
    world.sync_deaths();
    let corpse = world.corpses().next().unwrap();
    assert_eq!(corpse.clip.as_deref(), Some("Down"));
    assert!(
        (corpse.age() - 1.5).abs() < 0.05,
        "not from the start: {}",
        corpse.age()
    );
    assert!(corpse.model_transform.abs_diff_eq(lay, 1e-4));
}

#[test]
fn a_body_stands_up_with_its_feet_ahead_from_its_back_and_its_head_ahead_from_its_face() {
    let quarter = std::f32::consts::FRAC_PI_2;
    let (facing, back) = stands_up(&Mat4::IDENTITY, Quat::from_rotation_x(quarter));
    assert!(back && facing.distance(Vec3::NEG_Z) < 1e-3, "{facing}");
    let (facing, back) = stands_up(&Mat4::IDENTITY, Quat::from_rotation_x(-quarter));
    assert!(!back && facing.distance(Vec3::NEG_Z) < 1e-3, "{facing}");
}

#[test]
fn a_melee_kick_moves_a_living_puppet_and_the_impulse_of_a_hit_does_not() {
    let (mut world, id) = world(false);
    // T09-122: a blast's or a bullet's impulse only counts towards the knock-out and the body.
    shoot(&mut world, Vec3::new(0.0, 0.0, 400.0), 1.0);
    run(&mut world, 0.5);
    assert!(world.puppet(id).unwrap().position.z.abs() < 1e-3);
    // The kick goes to the body, even on a puppet that takes no damage.
    world.puppet_mut(id).unwrap().invulnerable = true;
    world.damage_targets_mut()[0].body_kick(Vec3::new(0.0, 0.0, 1000.0));
    run(&mut world, 1.0);
    let at = world.puppet(id).unwrap().position;
    assert!(at.z > 1.0, "kicked to {at}");
}

#[test]
fn a_kick_with_an_upward_part_lifts_a_walker_off_the_floor() {
    let (mut world, id) = world(false);
    run(&mut world, 0.1);
    world.damage_targets_mut()[0].body_kick(Vec3::new(0.0, 700.0, 700.0));
    run(&mut world, 0.1);
    let p = world.puppet(id).unwrap();
    assert!(
        p.ground.is_falling() && p.position.y > 0.2,
        "{}",
        p.position
    );
    run(&mut world, 2.0);
    let p = world.puppet(id).unwrap();
    assert!(
        !p.ground.is_falling() && p.position.y.abs() < 0.1,
        "{}",
        p.position
    );
}

#[test]
fn a_kicked_body_keeps_its_speed_until_it_lands() {
    let (mut world, id) = world(false);
    run(&mut world, 0.1);
    world.damage_targets_mut()[0].body_kick(Vec3::new(0.0, 700.0, 700.0));
    // 7 m/s for 0.4 s of the flight: the motor does not brake in the air.
    run(&mut world, 0.4);
    let z = world.puppet(id).unwrap().position.z;
    assert!(z > 2.6, "{z}");
}

/// T08-156: a co-op guest's own shot marked its copy of an enemy as knocked down, and nothing there ever took the mark
/// away (only `think_ai` does, on the host): the guest walked through an enemy that the host stopped him at.
#[test]
fn a_guests_own_shot_knocks_nobody_down() {
    let (mut world, id) = world(true);
    world.set_replica_mode(true);
    shoot(&mut world, Vec3::new(0.0, 0.0, 600.0), 1.0);
    world.sync_deaths();
    assert_eq!(world.puppet(id).unwrap().ko, KnockOutState::None);
}

/// T08-156: the host's word lays it down and stands it up again, and a body that lies down is in nobody's way.
#[test]
fn a_guest_knows_who_the_host_has_knocked_down() {
    let (mut host, id) = world(true);
    let (mut guest, same) = world(true);
    assert_eq!(id, same);
    guest.set_replica_mode(true);
    for w in [&mut host, &mut guest] {
        w.puppet_mut(id).unwrap().solids = Arc::from(vec![crate::hull::Primitive {
            kind: 2,
            centre: Vec3::Y,
            axes: [Vec3::X, Vec3::Y, Vec3::Z],
            size: [1.0, 2.0, 0.0],
            part: 0,
        }]);
    }
    let mut seen = [false; 2];
    shoot(&mut host, Vec3::new(0.0, 0.0, 600.0), 1.0);
    for _ in 0..240 {
        run(&mut host, DT);
        guest.replica_apply(&host.replica_capture());
        // A shot of the guest's own in between changes nothing.
        shoot(&mut guest, Vec3::new(0.0, 0.0, 600.0), 1.0);
        guest.sync_deaths();
        let down = |w: &GameplayWorld| !matches!(w.puppet(id).unwrap().ko, KnockOutState::None);
        assert_eq!(down(&guest), down(&host));
        let stops = |w: &GameplayWorld| w.player_solids(Vec3::ZERO).len();
        assert_eq!(stops(&guest), stops(&host));
        seen[usize::from(down(&host))] = true;
    }
    assert_eq!(seen, [true; 2], "it lay down and got up");
}
