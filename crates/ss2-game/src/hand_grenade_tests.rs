use super::*;
use crate::combat_fx::ProjectileSource;
use crate::projectile::{DamageType, Pair, SeekParams};

/// The numbers of `playerpuppet.ep` and `handgrenade.ep`.
pub(crate) fn retail() -> HandGrenade {
    // The file's maxima are 0; a throw has fire power 0, so they are never reached.
    let at_zero = |at_zero| Pair {
        at_zero,
        at_one: 0.0,
    };
    HandGrenade {
        class: ProjectileClass {
            push: None,
            shot_down: Default::default(),
            piercing: Default::default(),
            source: ProjectileSource::NONE,
            body: crate::free_body::Surface::DEFAULT,
            falls_under_gravity: true,
            mass: 5.0,
            homing: false,
            add_shooter_velocity: false,
            horizontal_launch: false,
            flying_speed: 30.0,
            life_time: 5.0,
            ignore_launcher_period: 0.5,
            dont_explode_period: 1.0,
            explodes_on_first_touch: true,
            explodes_on_puppets: true,
            direct_damage: at_zero(20.0),
            area_damage: at_zero(120.0),
            damage_hotspot: at_zero(4.0),
            damage_falloff: at_zero(10.0),
            damage_type: DamageType::Impact,
            range_damage_owner_multiplier: 0.2,
            direct_damage_owner_multiplier: 0.2,
            // The seeking members of a file that does not home are not compared below.
            stop_seeking_distance: 0.0,
            seeking_angular_velocity_deg: 0.0,
            min_power_seeking_ratio: 0.0,
            seek: SeekParams::default(),
        },
        min_velocity: 20.0,
        max_velocity: 40.0,
        added_pitch_deg: 10.0,
        min_pitch_deg: -20.0,
        max_pitch_deg: 20.0,
        interval: 1.0,
    }
}

/// `docs/re/projectile-launch.md` test vector 5.
#[test]
fn the_view_pitch_sets_how_hard_and_how_high_the_throw_is() {
    for (view, want) in [(0.0f32, 35.0), (10.0, 40.0), (40.0, 40.0), (-30.0, 20.0)] {
        let (sin, cos) = view.to_radians().sin_cos();
        let (direction, speed) = retail().launch(Vec3::new(0.0, sin, -cos), Vec3::X);
        assert!((speed - want).abs() < 1e-3, "{view}: {speed}");
        let pitch = direction.y.asin().to_degrees();
        assert!((pitch - (view + 10.0)).abs() < 1e-3, "{view}: {pitch}");
        assert!(direction.z < 0.0 && direction.x.abs() < 1e-6);
    }
}

#[test]
fn looking_straight_down_still_throws_down_and_ahead() {
    let (direction, speed) = retail().launch(Vec3::NEG_Y, Vec3::X);
    assert_eq!(speed, 20.0);
    assert!(direction.y < -0.9 && direction.z < 0.0, "{direction}");
}

#[test]
fn the_install_s_own_numbers_are_the_ones_above() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let read = HandGrenade::load(&vfs).unwrap();
    let mut want = retail();
    want.class.source = read.class.source;
    want.class.min_power_seeking_ratio = read.class.min_power_seeking_ratio;
    want.class.seeking_angular_velocity_deg = read.class.seeking_angular_velocity_deg;
    want.class.seek = read.class.seek;
    // T09-065: the file's own push and piercing, which the grenade without a file has none of.
    assert!(read.class.push.is_some(), "a grenade's blast pushes");
    want.class.push = read.class.push;
    want.class.piercing = read.class.piercing;
    // The hull it could be shot down by comes from its model; a grenade cannot be.
    want.class.shot_down = read.class.shot_down;
    assert_eq!(read.class.shot_down.health, 0.0);
    assert_eq!(read, want);
    assert_ne!(read.class.source, ProjectileSource::NONE);
}
