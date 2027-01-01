use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::pfx::{AtomicEffect, CloudsEffect, ParticleKind, ParticleTexture, Rendering};

use crate::sim::{Collider, Owner, Placement};
use crate::system::{ParticleSystem, SystemConfig};
use crate::testfx::{c, effect, gradient, machine, particle_effect};

fn owner_at(p: Vec3) -> Owner {
    Owner {
        placement: Placement::at(p),
        ..Owner::default()
    }
}

fn atomic(rings: i32, per_ring: i32) -> AtomicEffect {
    AtomicEffect {
        member_1: rings,
        member_2: per_ring,
        member_3: 2.0,
        head_gradient: gradient(&[(0.0, 0xFF10_2030)]),
        trail_gradient: gradient(&[(0.0, 0x8000_0000)]),
        trail_width: c(0.25),
        floats_8_to_11: [0.5, 4.0, 1.5, 0.5],
    }
}

fn clouds(on: bool) -> CloudsEffect {
    CloudsEffect {
        member_1: 10,
        floats_2_to_10: [10.0, 20.0, -10.0, 60.0, 8.0, 1.0, 50.0, 6.0, 0.5],
        colors_11_12: [0xFFFF_FFFF, 0xFF80_8080],
        member_13: on,
        member_26: false,
        member_14: [0.0, 5.0, 0.0],
        colors_28_29: [0xFFFF_FFFF; 2],
        floats_16_to_19: [90.0, 1.0, 1.0, 1.0],
        member_20: 1,
        floats_21_22: [0.0, 10.0],
        texture: ParticleTexture {
            texture: None,
            columns: 2,
            rows: 2,
            animation_rate: 0.0,
            flag: false,
        },
        rendering: Rendering {
            blend: 503,
            member_3: false,
            member_4: 0.0,
            render_order: 0,
        },
        member_25: 0,
        member_30: 0.0,
    }
}

fn special(kind: ParticleKind) -> Arc<ss2_format_fx::pfx::Effect> {
    let mut pe = particle_effect(machine(1.0, 1.0, 0.0));
    pe.kind = kind;
    pe.texture.columns = 2;
    pe.texture.rows = 2;
    Arc::new(effect(1, 5.0, pe))
}

fn positions(sys: &ParticleSystem, h: crate::EffectHandle) -> Vec<Vec3> {
    sys.instance(h).unwrap().emitters()[0]
        .particles
        .iter()
        .map(|p| p.position)
        .collect()
}

#[test]
fn an_atomic_effect_keeps_its_rings_about_its_centre_and_turns() {
    let fx = special(ParticleKind::Atomic(Box::new(atomic(3, 4))));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let centre = Vec3::new(5.0, 1.0, -3.0);
    let h = sys.spawn(fx, owner_at(centre), 1.0, 7, true, false);
    sys.update(0.1, Vec3::ZERO);
    let first = positions(&sys, h);
    assert_eq!(first.len(), 12, "three rings of four");
    assert!(
        first.iter().all(|p| (*p - centre).length() <= 4.01),
        "within two ring radii of the centre (the two axes of a ring add up)"
    );
    let ps = &sys.instance(h).unwrap().emitters()[0].particles;
    assert!(ps.iter().all(|p| p.frame.is_some()));
    assert!((ps[0].color[0] - 16.0 / 255.0).abs() < 1e-3, "head colour");
    assert!(
        (ps[0].color[3] - 128.0 / 255.0).abs() < 1e-2,
        "trail opacity"
    );
    for _ in 0..5 {
        sys.update(0.1, Vec3::ZERO);
    }
    assert_ne!(positions(&sys, h), first, "they go round");
    assert_eq!(positions(&sys, h).len(), 12);
}

#[test]
fn a_clouds_effect_draws_puffs_that_cross_fade_and_only_when_asked() {
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let centre = Vec3::new(0.0, 10.0, 0.0);
    let on = sys.spawn(
        special(ParticleKind::Clouds(Box::new(clouds(true)))),
        owner_at(centre),
        1.0,
        3,
        true,
        false,
    );
    let off = sys.spawn(
        special(ParticleKind::Clouds(Box::new(clouds(false)))),
        owner_at(centre),
        1.0,
        3,
        true,
        false,
    );
    sys.update(0.5, Vec3::ZERO);
    let n = positions(&sys, on).len();
    assert!((10..=20).contains(&n), "one or two quads a puff: {n}");
    assert!(
        positions(&sys, off).is_empty(),
        "the glare stage is not drawn"
    );
    let ps = &sys.instance(on).unwrap().emitters()[0].particles;
    assert!(
        ps.iter()
            .all(|p| ((p.position - (centre + Vec3::Y * 5.0)).length() - 0.0) < 30.0),
        "on a dome about the centre"
    );
    assert!(ps.iter().all(|p| p.color[3] > 0.0 && p.color[3] <= 1.0));
}

/// A floor at height `y`.
struct Floor(f32);

impl Collider for Floor {
    fn hit(&self, from: Vec3, direction: Vec3, max: f32) -> Option<f32> {
        if direction.y >= 0.0 || from.y < self.0 {
            return None;
        }
        let t = (from.y - self.0) / -direction.y;
        (t <= max).then_some(t)
    }
}

#[test]
fn a_particle_of_an_effect_with_collision_bounces_on_the_floor_by_the_restitution() {
    let run = |enabled: bool| {
        let mut m = machine(50.0, 3.0, 5.0);
        m.collision.enabled = enabled;
        m.collision.member_2 = 0.5;
        let fx = effect(1, 5.0, particle_effect(m));
        let mut sys = ParticleSystem::new(SystemConfig::default());
        let owner = Owner {
            placement: Placement {
                position: Vec3::ZERO,
                rotation: Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            },
            ..Owner::default()
        };
        let h = sys.spawn(Arc::new(fx), owner, 1.0, 5, true, false);
        let floor = Floor(-1.0);
        for _ in 0..40 {
            sys.update_in(1.0 / 60.0, Vec3::new(0.0, 0.0, 10.0), Some(&floor));
        }
        sys.instance(h).unwrap().emitters()[0].particles.clone()
    };
    let bouncing = run(true);
    assert!(
        bouncing.iter().all(|p| p.position.y > -1.05),
        "none goes through the floor"
    );
    assert!(
        bouncing
            .iter()
            .any(|p| p.direction.y > 0.9 && (p.speed - 2.5).abs() < 0.2),
        "one goes back up at half speed"
    );
    let falling = run(false);
    assert!(
        falling.iter().any(|p| p.position.y < -1.5),
        "an effect that does not ask for it falls through"
    );
}

/// T09-817: `.14` is where the shafts of light come from, not where the puffs stand.
#[test]
fn the_vector_of_a_clouds_effect_does_not_move_its_puffs() {
    let place = |vector: [f32; 3]| {
        let mut effect = clouds(true);
        effect.member_14 = vector;
        let mut sys = ParticleSystem::new(SystemConfig::default());
        let h = sys.spawn(
            special(ParticleKind::Clouds(Box::new(effect))),
            owner_at(Vec3::new(0.0, 10.0, 0.0)),
            1.0,
            3,
            true,
            false,
        );
        sys.update(0.1, Vec3::ZERO);
        positions(&sys, h)
    };
    let still = place([0.0; 3]);
    assert!(!still.is_empty());
    assert_eq!(place([422.7, 967.6, 91.9]), still);
}

/// T04-186: light falls through the puffs that have it behind them, down to the ground under the effect, as strips that
/// get wider on the way, in the effect's second texture; an effect without the flag has none.
#[test]
fn light_falls_through_the_clouds_in_shafts() {
    let run = |lit: bool, puffs: bool| {
        let mut effect = clouds(puffs);
        effect.member_26 = lit;
        effect.member_14 = [0.0, 60.0, 0.0];
        effect.member_20 = 3;
        effect.member_30 = -2.0;
        effect.floats_2_to_10[2] = 40.0;
        effect.floats_2_to_10[3] = 80.0;
        effect.texture.texture = Some("Shaft.tex".to_string());
        let mut sys = ParticleSystem::new(SystemConfig::default());
        let h = sys.spawn(
            special(ParticleKind::Clouds(Box::new(effect))),
            owner_at(Vec3::new(5.0, 10.0, 0.0)),
            1.0,
            3,
            true,
            false,
        );
        sys.update(0.1, Vec3::ZERO);
        let shafts = sys.instance(h).unwrap().emitters()[0].shafts.clone();
        let mut frame = ss2_render_api::particles::ParticleFrame::default();
        sys.build_frame(&ss2_render_api::Camera::default(), &mut frame);
        (shafts, frame.batches.len(), sys.textures().to_vec())
    };
    let (shafts, batches, textures) = run(true, true);
    assert_eq!(shafts.len(), 30, "three through each of the ten puffs");
    assert_eq!(batches, 2, "the puffs, then the shafts");
    assert!(textures.iter().any(|t| t == "Shaft.tex"));
    for s in &shafts {
        let [top, foot, other_foot, other_top] = s.corners;
        assert!((foot.y - 8.0).abs() < 0.01 && (other_foot.y - 8.0).abs() < 0.01);
        assert!(top.y > 12.0 && other_top.y > 12.0, "{s:?}");
        assert!(foot.distance(other_foot) > top.distance(other_top));
        assert!(s.color.iter().all(|c| (0.0..=1.0).contains(c)));
        assert!(s.color[3] > 0.0);
    }
    assert_eq!(run(true, false).0, shafts, "without the puffs just as well");
    assert_eq!(run(true, false).1, 1);
    let (none, batches, textures) = run(false, true);
    assert!(none.is_empty() && batches == 1 && textures.iter().all(|t| t != "Shaft.tex"));
}

/// T04-186: an effect of the sky's own scene is seen from there, however far away the camera is, and is in the sky's frame
/// alone.
#[test]
fn an_effect_in_the_sky_is_seen_from_the_skys_viewer() {
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let centre = Vec3::new(0.0, -5000.0, 0.0);
    let h = sys.spawn(
        special(ParticleKind::Clouds(Box::new(clouds(true)))),
        owner_at(centre),
        1.0,
        3,
        true,
        false,
    );
    let camera = ss2_render_api::Camera::default();
    let mut frame = ss2_render_api::particles::ParticleFrame::default();
    assert_eq!(sys.update(0.1, Vec3::ZERO).stepped, 0, "too far to be seen");
    sys.set_in_sky(h, centre);
    assert_eq!(sys.update(0.1, Vec3::ZERO).stepped, 1);
    sys.build_frame(&camera, &mut frame);
    assert!(frame.batches.is_empty());
    let there = ss2_render_api::Camera {
        position: centre,
        ..camera
    };
    sys.build_sky_frame(&there, &mut frame);
    assert!(!frame.batches.is_empty());
}

#[test]
fn a_hidden_effect_is_left_out_of_the_frame_and_goes_on() {
    let fx = special(ParticleKind::Atomic(Box::new(atomic(3, 4))));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(
        fx,
        owner_at(Vec3::new(0.0, 0.0, -10.0)),
        1.0,
        7,
        true,
        false,
    );
    sys.update(0.1, Vec3::ZERO);
    let camera = ss2_render_api::Camera::default();
    let mut frame = ss2_render_api::particles::ParticleFrame::default();
    sys.build_frame(&camera, &mut frame);
    assert!(!frame.batches.is_empty());
    let first = positions(&sys, h);
    sys.set_hidden(h, true);
    sys.update(0.1, Vec3::ZERO);
    sys.build_frame(&camera, &mut frame);
    assert!(frame.batches.is_empty() && frame.vertices.is_empty());
    assert_ne!(positions(&sys, h), first, "stepped all the same");
    sys.set_hidden(h, false);
    sys.build_frame(&camera, &mut frame);
    assert!(!frame.batches.is_empty());
}
