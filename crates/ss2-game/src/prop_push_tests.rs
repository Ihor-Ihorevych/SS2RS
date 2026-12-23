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
