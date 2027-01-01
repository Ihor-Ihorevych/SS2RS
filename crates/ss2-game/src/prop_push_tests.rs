use ss2_core::math::Vec3;
use ss2_sim::EntityId;

use super::*;
use crate::projectile::{DamageHit, DamageType, TargetId};

fn hit(damage_type: DamageType, amount: f32, direction: Vec3) -> DamageHit {
    DamageHit {
        impulse: None,
        amount,
        damage_type,
        dealer: TargetId(0),
        direction,
        point: Vec3::ZERO,
    }
}

#[test]
fn a_pellet_pushes_with_the_default_bullet_impulse_tilted_up() {
    let i = hit_impulse(&hit(DamageType::Bullet, 10.0, Vec3::X));
    assert!((i.length() - BULLET_IMPULSE).abs() < 1e-3, "{i}");
    // normalize(forward + up x 0.5).
    let way = Vec3::new(1.0, 0.5, 0.0).normalize();
    assert!((i.normalize() - way).length() < 1e-5, "{i}");
    // The shotguns' slugs and the sniper's bullets alike.
    for t in [DamageType::Slug, DamageType::SniperBullet] {
        assert!((hit_impulse(&hit(t, 1.0, Vec3::Z)).length() - BULLET_IMPULSE).abs() < 1e-3);
    }
}

#[test]
fn a_blast_pushes_by_its_damage_up_to_the_largest_impulse() {
    let near = hit_impulse(&hit(DamageType::Explosion, 100.0, Vec3::NEG_Z));
    assert!((near.length() - 1500.0).abs() < 1e-2, "{near}");
    assert!(near.y > 0.0 && near.z < 0.0);
    let far = hit_impulse(&hit(DamageType::Impact, 10.0, Vec3::NEG_Z));
    assert!((far.length() - 150.0).abs() < 1e-2);
    let huge = hit_impulse(&hit(DamageType::Explosion, 10_000.0, Vec3::X));
    assert!((huge.length() - BLAST_IMPULSE_MAX).abs() < 1e-2);
    // A blast right on it pushes it up.
    let under = hit_impulse(&hit(DamageType::Explosion, 50.0, Vec3::ZERO));
    assert!(under.normalize().y > 0.999);
}

#[test]
fn blows_flames_and_harmless_hits_do_not_push() {
    for t in [
        DamageType::Cutting,
        DamageType::Punch,
        DamageType::Heat,
        DamageType::Electricity,
    ] {
        assert_eq!(hit_impulse(&hit(t, 50.0, Vec3::X)), Vec3::ZERO, "{t:?}");
    }
    assert_eq!(
        hit_impulse(&hit(DamageType::Bullet, 0.0, Vec3::X)),
        Vec3::ZERO
    );
}

#[test]
fn the_push_is_the_drive_over_the_mass_up_to_his_speed() {
    let dt = 1.0 / 60.0;
    // 100 kg under a pull of 30: 75 m/s^2 a tick.
    assert!((push_kick(100.0, 3_000.0, 0.5, 0.0, 7.5, dt) - 75.0 * dt).abs() < 1e-5);
    // Never past his own speed.
    assert!((push_kick(100.0, 3_000.0, 0.5, 7.3, 7.5, dt) - 0.2).abs() < 1e-5);
    assert_eq!(push_kick(100.0, 3_000.0, 0.5, 8.0, 7.5, dt), 0.0);
    // 400 kg (12,000 N) holds against his drive of 7,500 N on a floor of friction 1, not on a
    // slicker one, and not afloat.
    assert_eq!(push_kick(400.0, 12_000.0, 1.0, 0.0, 7.5, dt), 0.0);
    assert!(push_kick(400.0, 12_000.0, 0.5, 0.0, 7.5, dt) > 0.0);
    assert!(push_kick(400.0, 0.0, 1.0, 0.0, 7.5, dt) > 0.0);
    assert_eq!(push_kick(0.0, 0.0, 0.5, 0.0, 7.5, dt), 0.0);
}

fn crate_at(x: f32) -> Obstacle {
    Obstacle {
        id: EntityId::new(7, 0),
        min: Vec3::new(x - 0.5, 0.0, -0.5),
        max: Vec3::new(x + 0.5, 1.0, 0.5),
    }
}

#[test]
fn walking_into_the_side_of_a_crate_pushes_it_and_stops_him_there() {
    let dt = 1.0 / 60.0;
    let props = [crate_at(0.5 + crate::player_hull::PLAYER_HULL_RADIUS)];
    // His side touches the crate's.
    let feet = Vec3::ZERO;
    let pushes = pushes(Vec3::X * 7.5, feet, 2.2, &props);
    assert_eq!(pushes.len(), 1);
    let (id, way, into) = pushes[0];
    assert_eq!(id, EntityId::new(7, 0));
    assert!((way - Vec3::X).length() < 1e-5 && (into - 7.5).abs() < 1e-5);
    // He does not go into it (and so does not climb it), but along it he may.
    assert!(limit(Vec3::X * 7.5, feet, 2.2, &props, dt).x.abs() < 1e-3);
    let along = limit(Vec3::new(7.5, 0.0, 3.0), feet, 2.2, &props, dt);
    assert!(along.x.abs() < 1e-3 && (along.z - 3.0).abs() < 1e-5);
    // Away from it: nothing.
    assert!(super::pushes(Vec3::NEG_X * 7.5, feet, 2.2, &props).is_empty());
    assert_eq!(limit(Vec3::NEG_X, feet, 2.2, &props, dt), Vec3::NEG_X);
}

#[test]
fn a_crate_further_off_low_or_under_him_is_not_pushed() {
    let dt = 1.0 / 60.0;
    // Two metres off: he comes on until he touches it.
    let props = [crate_at(3.0)];
    assert!(pushes(Vec3::X * 7.5, Vec3::ZERO, 2.2, &props).is_empty());
    assert!((limit(Vec3::X * 7.5, Vec3::ZERO, 2.2, &props, dt).x - 7.5).abs() < 1e-5);
    // Standing on it, or on a box lower than the step it takes to walk onto it.
    let under = [crate_at(0.0)];
    assert!(pushes(Vec3::X * 7.5, Vec3::Y, 2.2, &under).is_empty());
    let low = [Obstacle {
        max: Vec3::new(1.5, 0.3, 0.5),
        ..crate_at(1.0)
    }];
    assert!(pushes(Vec3::X * 7.5, Vec3::ZERO, 2.2, &low).is_empty());
}

/// T09-124: a hit off the middle turns the body, one through it or away from it does not.
#[test]
fn a_hit_twists_a_body_by_how_far_off_its_middle_it_is() {
    let bounds = Aabb::new(Vec3::splat(-0.5), Vec3::splat(0.5));
    let push = Vec3::X * 100.0;
    let high = twist(&bounds, Vec3::new(-0.5, 0.4, 0.0), push);
    assert!(
        (high - Vec3::new(0.0, 0.0, -40.0)).length() < 1e-3,
        "{high}"
    );
    assert_eq!(twist(&bounds, Vec3::new(-0.5, 0.0, 0.0), push), Vec3::ZERO);
    assert_eq!(twist(&bounds, Vec3::new(-5.0, 0.4, 0.0), push), Vec3::ZERO);
    assert_eq!(twist(&bounds, Vec3::NAN, push), Vec3::ZERO);
}

/// T09-124: what lies on the floor turns over when the hit has the energy for it: a hard one, one
/// high up, or on a box that stands on a small foot.
#[test]
fn a_hit_turns_a_box_over_when_it_takes_it_over_its_edge() {
    const PULL: f32 = 30.0;
    let over = |half: Vec3, impulse: Vec3, height: f32| {
        let point = Vec3::new(-half.x, height, 0.0);
        let bounds = Aabb::new(-half, half);
        turns_over(half, 100.0, impulse, twist(&bounds, point, impulse), PULL)
    };
    let cube = Vec3::splat(0.5);
    assert_eq!(over(cube, Vec3::X * 250.0, 0.45), None, "a nudge slides it");
    assert_eq!(over(cube, Vec3::X * 500.0, 0.0), None);
    let spin = over(cube, Vec3::X * 500.0, 0.45).expect("over its far edge");
    assert!(
        spin.z < -1.0 && spin.x.abs() + spin.y.abs() < 1e-3,
        "{spin}"
    );
    let post = Vec3::new(0.2, 1.0, 0.2);
    assert!(over(post, Vec3::X * 150.0, 0.9).is_some(), "a post falls");
    assert!(over(cube, Vec3::Y * 800.0, 0.0).is_some(), "thrown up");
    // Nothing holds it down in the air.
    let bounds = Aabb::new(-cube, cube);
    let nudge = twist(&bounds, Vec3::new(-0.5, 0.45, 0.0), Vec3::X * 20.0);
    assert!(turns_over(cube, 100.0, Vec3::X * 20.0, nudge, 0.0).is_some());
    assert_eq!(turns_over(cube, 0.0, Vec3::X, Vec3::ZERO, PULL), None);
}

#[test]
fn a_bump_shares_the_speed_by_the_masses_and_a_small_one_wakes_nothing() {
    assert!((bump(100.0, 100.0, 0.0, 6.0) - 3.0).abs() < 1e-5);
    assert!((bump(300.0, 100.0, 2.0, 6.0) - 3.0).abs() < 1e-5);
    assert_eq!(bump(100.0, 100.0, 6.0, 6.0), 0.0, "it goes as fast already");
    assert_eq!(bump(100.0, 9_900.0, 0.0, 6.0), 0.0, "too heavy to notice");
    assert_eq!(bump(0.0, 100.0, 0.0, 6.0), 0.0, "the player's walk");
}
