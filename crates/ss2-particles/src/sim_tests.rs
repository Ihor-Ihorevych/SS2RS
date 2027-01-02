use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};
use ss2_format_fx::graph::{GraphHolder, GraphKind};
use ss2_format_fx::pfx::{EmitterShape, ParticleTexture};
use ss2_render_api::Camera;
use ss2_render_api::particles::{ParticleBlend, ParticleFrame};

use super::*;
use crate::curve::tests_support::graph;
use crate::system::{ParticleSystem, SystemConfig, atlas_frame, atlas_rect};
use crate::testfx::{c, effect, machine, mm, particle_effect};

const FRAME: f32 = 1.0 / 60.0;

fn owner_at(p: Vec3) -> Owner {
    Owner {
        placement: Placement::at(p),
        ..Owner::default()
    }
}

fn run(sys: &mut ParticleSystem, seconds: f32) {
    let steps = (seconds / FRAME).round() as usize;
    for _ in 0..steps {
        sys.update(FRAME, Vec3::new(0.0, 0.0, 10.0));
    }
}

#[test]
fn a_steady_emitter_holds_rate_times_life_particles() {
    let fx = effect(1, 5.0, particle_effect(machine(10.0, 1.0, 0.0)));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, false);
    run(&mut sys, 0.5);
    let n = sys.instance(h).unwrap().live_particles();
    assert!((4..=5).contains(&n), "after 0.5 s: {n}");
    run(&mut sys, 2.0);
    let n = sys.instance(h).unwrap().live_particles();
    assert!((9..=11).contains(&n), "steady state: {n}");
    // Looping through the end of the 5 s duration does not interrupt it.
    run(&mut sys, 4.0);
    let n = sys.instance(h).unwrap().live_particles();
    assert!((9..=11).contains(&n), "after a loop: {n}");
}

#[test]
fn a_once_effect_stops_at_its_particle_count_and_finishes() {
    let mut pe = particle_effect(machine(1000.0, 0.5, 1.0));
    pe.max_particles = 3;
    let fx = effect(0, 1.0, pe);
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, true);
    run(&mut sys, 0.1);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 3);
    run(&mut sys, 0.3);
    assert_eq!(
        sys.instance(h).unwrap().live_particles(),
        3,
        "no more after the count"
    );
    // The particles die after 0.5 s, the effect stops emitting after its 1 s duration and removes itself.
    run(&mut sys, 1.0);
    assert!(
        sys.instance(h).is_none(),
        "an auto-removed one-shot is gone"
    );
    assert_eq!(sys.live_particles(), 0);
}

#[test]
fn the_size_follows_its_graph_over_the_particle_life() {
    let mut m = machine(1.0, 2.0, 0.0);
    m.life.size_multiplier = GraphHolder {
        value: 1.0,
        graph: Some(graph(
            GraphKind::Linear,
            &[(0.0, 1.0), (1.0, 3.0)],
            1.0,
            1.0,
        )),
    };
    m.life.gradient_3 = crate::testfx::gradient(&[(0.0, 0xFF00_0000), (1.0, 0x0000_0000)]);
    let fx = effect(1, 10.0, particle_effect(m));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, false);
    run(&mut sys, 2.0);
    // The first particle was born at 1.0 s and is now 1 s old: half its life.
    let inst = sys.instance(h).unwrap();
    let p = inst.emitters()[0].particles[0];
    let t = p.age(sys.now()) / p.life;
    assert!((t - 0.5).abs() < 0.02, "{t}");
    assert!(
        (p.size - (1.0 + 2.0 * t)).abs() < 1e-3,
        "size {} at {t}",
        p.size
    );
    assert!(
        (p.color[3] - (1.0 - t)).abs() < 0.01,
        "alpha {} at {t}",
        p.color[3]
    );
}

#[test]
fn weight_makes_a_particle_fall_under_gravity() {
    let mut m = machine(0.5, 10.0, 0.0);
    m.life.weight = mm(1.0, 1.0);
    let fx = effect(1, 10.0, particle_effect(m));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, false);
    run(&mut sys, 3.0);
    let p = sys.instance(h).unwrap().emitters()[0].particles[0];
    let t = p.age(sys.now());
    let expected = -0.5 * 9.81 * t * t;
    // Semi-implicit Euler at 60 Hz overshoots the exact fall by about v * dt / 2 per step.
    assert!(
        (p.position.y - expected).abs() < 0.03 * expected.abs() + 0.1,
        "{} vs {expected}",
        p.position.y
    );
    assert!((p.speed - 9.81 * t).abs() < 0.2, "{}", p.speed);
}

#[test]
fn particles_launch_along_the_owner_and_away_from_the_pivot() {
    let fx = effect(1, 10.0, particle_effect(machine(10.0, 5.0, 2.0)));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    // An owner turned to face +X (heading -90 degrees).
    let owner = Owner {
        placement: Placement {
            position: Vec3::new(1.0, 2.0, 3.0),
            rotation: euler(-std::f32::consts::FRAC_PI_2, 0.0, 0.0),
        },
        ..Owner::default()
    };
    let h = sys.spawn(Arc::new(fx), owner, 1.0, 1, true, false);
    run(&mut sys, 1.0);
    let p = sys.instance(h).unwrap().emitters()[0].particles[0];
    assert!((p.direction - Vec3::X).length() < 1e-4, "{:?}", p.direction);
    let travelled = p.position - Vec3::new(1.0, 2.0, 3.0);
    assert!((travelled.normalize() - Vec3::X).length() < 1e-3);
    assert!((travelled.length() - 2.0 * p.age(sys.now())).abs() < 0.05);
    // A sphere shell around the owner launches outwards from the centre.
    let mut m = machine(50.0, 5.0, 1.0);
    m.emission.emitter.shape = EmitterShape::Sphere {
        heading: mm(-180.0, 180.0),
        pitch: mm(-90.0, 90.0),
        radius: mm(2.0, 2.0),
    };
    let fx = effect(1, 10.0, particle_effect(m));
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 7, true, false);
    run(&mut sys, 0.5);
    for p in &sys.instance(h).unwrap().emitters()[0].particles {
        let out = p.position.normalize();
        if out.y.abs() > 0.99 {
            // Within about 8 degrees of a pole the engine takes no heading from the direction.
            continue;
        }
        assert!(p.direction.dot(out) > 0.999, "{:?} {:?}", p.direction, out);
        assert!(p.position.length() >= 2.0 - 1e-3);
    }
}

#[test]
fn the_budget_caps_the_whole_system() {
    let fx = Arc::new(effect(1, 10.0, particle_effect(machine(2000.0, 3.0, 1.0))));
    let mut sys = ParticleSystem::new(SystemConfig {
        budget: 150,
        per_emitter_cap: 100,
    });
    let a = sys.spawn(fx.clone(), owner_at(Vec3::ZERO), 1.0, 1, true, false);
    run(&mut sys, 0.5);
    assert_eq!(
        sys.instance(a).unwrap().live_particles(),
        100,
        "the per-emitter cap"
    );
    let b = sys.spawn(fx, owner_at(Vec3::X), 1.0, 2, true, false);
    run(&mut sys, 0.5);
    let nb = sys.instance(b).unwrap().live_particles();
    assert_eq!(nb, 50, "the system budget leaves the second effect 50");
    assert_eq!(sys.live_particles(), 150);
}

fn random_effect() -> ss2_format_fx::pfx::Effect {
    let mut m = machine(100.0, 1.0, 3.0);
    m.emission.velocity = mm(1.0, 5.0);
    m.emission.dir_heading = mm(-30.0, 30.0);
    m.emission.birth_size = mm(0.5, 2.0);
    m.emission.member_20 = true;
    effect(1, 10.0, particle_effect(m))
}

fn snapshot(seed: u64) -> Vec<Particle> {
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(
        Arc::new(random_effect()),
        owner_at(Vec3::ZERO),
        1.0,
        seed,
        true,
        false,
    );
    run(&mut sys, 0.7);
    sys.instance(h).unwrap().emitters()[0].particles.clone()
}

#[test]
fn the_same_seed_makes_the_same_particles() {
    let a = snapshot(42);
    let b = snapshot(42);
    let c = snapshot(43);
    assert!(!a.is_empty());
    assert_eq!(a, b);
    assert_ne!(a, c);
}

#[test]
fn stop_kills_disable_emitting_lets_them_live_out() {
    let fx = Arc::new(effect(1, 10.0, particle_effect(machine(20.0, 1.0, 0.0))));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(fx, owner_at(Vec3::ZERO), 1.0, 1, false, false);
    run(&mut sys, 0.5);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 0, "not started");
    sys.start(h);
    run(&mut sys, 0.5);
    let n = sys.instance(h).unwrap().live_particles();
    assert!(n >= 9, "{n}");
    sys.set_emitting(h, false);
    run(&mut sys, 0.75);
    let left = sys.instance(h).unwrap().live_particles();
    assert!(left > 0 && left < n, "live out: {left} of {n}");
    run(&mut sys, 0.35);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 0);
    sys.set_emitting(h, true);
    run(&mut sys, 0.3);
    let n = sys.instance(h).unwrap().live_particles();
    // The engine's emitter never skips its missed moments: switched back on, it makes at once the particles of the last
    // life span (already aged), so the stream looks as if it had never stopped; older ones are not made.
    assert!((19..=21).contains(&n), "emitting again: {n}");
    sys.stop(h);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 0);
    run(&mut sys, 0.5);
    assert_eq!(
        sys.instance(h).unwrap().live_particles(),
        0,
        "stopped stays stopped"
    );
    sys.terminate(h);
    run(&mut sys, FRAME);
    assert!(sys.instance(h).is_none(), "terminated and empty: removed");
}

#[test]
fn beyond_its_fade_distance_an_effect_holds_still() {
    let fx = Arc::new(effect(1, 10.0, particle_effect(machine(20.0, 1.0, 0.0))));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(
        fx,
        owner_at(Vec3::new(0.0, 0.0, -2000.0)),
        1.0,
        1,
        true,
        false,
    );
    run(&mut sys, 1.0);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 0);
    let mut frame = ParticleFrame::default();
    sys.build_frame(&Camera::default(), &mut frame);
    assert_eq!(frame.quads(), 0);
    // Brought in range after a long gap, a looping effect does not catch up on what it missed.
    sys.set_owner(h, owner_at(Vec3::new(0.0, 0.0, -5.0)));
    run(&mut sys, 0.1);
    let n = sys.instance(h).unwrap().live_particles();
    assert!(n <= 3, "{n}");
}

#[test]
fn what_is_left_behind_out_of_range_still_dies() {
    // A one-shot and a terminated trail, both seen and then left beyond their fade distance.
    let once = Arc::new(effect(0, 1.0, particle_effect(machine(20.0, 1.0, 0.0))));
    let trail = Arc::new(effect(1, 10.0, particle_effect(machine(20.0, 1.0, 0.0))));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let near = owner_at(Vec3::ZERO);
    let far = owner_at(Vec3::new(0.0, 0.0, -2000.0));
    let a = sys.spawn(once, near, 1.0, 1, true, true);
    let b = sys.spawn(trail, near, 1.0, 2, true, false);
    run(&mut sys, 0.5);
    assert!(sys.live_particles() > 0);
    sys.set_owner(a, far);
    sys.set_owner(b, far);
    sys.terminate(b);
    run(&mut sys, 3.0);
    assert_eq!(sys.live_particles(), 0, "their budget is free again");
    assert!(sys.instance(a).is_none() && sys.instance(b).is_none());
}

#[test]
fn the_frame_draws_emitters_back_to_front_and_faces_the_camera() {
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let mut near = particle_effect(machine(5.0, 10.0, 0.0));
    near.rendering.blend = 501;
    let mut far = particle_effect(machine(5.0, 10.0, 0.0));
    far.rendering.blend = 501;
    far.texture.texture = Some("Far.tex".into());
    let n = sys.spawn(
        Arc::new(effect(1, 10.0, near)),
        owner_at(Vec3::new(0.0, 0.0, -5.0)),
        1.0,
        1,
        true,
        false,
    );
    let f = sys.spawn(
        Arc::new(effect(1, 10.0, far)),
        owner_at(Vec3::new(0.0, 0.0, -50.0)),
        1.0,
        2,
        true,
        false,
    );
    run(&mut sys, 1.0);
    let camera = Camera::default();
    let mut frame = ParticleFrame::default();
    sys.build_frame(&camera, &mut frame);
    let quads =
        sys.instance(n).unwrap().live_particles() + sys.instance(f).unwrap().live_particles();
    assert_eq!(frame.quads(), quads);
    assert_eq!(frame.batches.len(), 2);
    let far_key = sys.textures().iter().position(|t| t == "Far.tex").unwrap() as u32;
    assert_eq!(
        frame.batches[0].texture,
        Some(far_key),
        "the far emitter first"
    );
    assert_eq!(frame.batches[0].blend, ParticleBlend::Alpha);
    // A billboard of size 1 facing the camera down -Z: its corners differ in x and y only, 1 apart.
    let v = &frame.vertices;
    assert!((v[0].position[2] - v[1].position[2]).abs() < 1e-5);
    assert!((v[0].position[1] - v[1].position[1] - 1.0).abs() < 1e-4);
    assert!((v[2].position[0] - v[1].position[0] - 1.0).abs() < 1e-4);
    // The camera turned: still facing it.
    let turned = Camera {
        rotation: Quat::from_rotation_y(0.7),
        ..Camera::default()
    };
    sys.build_frame(&turned, &mut frame);
    let a = Vec3::from(frame.vertices[0].position);
    let b = Vec3::from(frame.vertices[1].position);
    let d = Vec3::from(frame.vertices[2].position);
    let normal = (b - a).cross(d - b).normalize();
    assert!(normal.dot(turned.forward()).abs() > 0.999);
}

/// T04-158: a fire is one effect of a flame and a smoke that lie almost as far from the camera as each other. They keep the
/// order the file lists them in whichever way the camera looks, as the original draws an effect (one sort key for the whole
/// effect): sorted by where their particles are, the two changed places as the camera moved a hair, and the smoke covered
/// the flame in one frame and lay behind it in the next.
#[test]
fn the_emitters_of_an_effect_keep_their_listed_order_as_the_camera_moves() {
    let mut smoke = particle_effect(machine(5.0, 10.0, 0.0));
    smoke.rendering.blend = 501;
    smoke.texture.texture = Some("Smoke.tex".into());
    let mut flame = particle_effect(machine(5.0, 10.0, 0.0));
    flame.texture.texture = Some("Flame.tex".into());
    // The flame's middle is a hand's breadth to the side of the smoke's.
    flame.placement.offset[0] = c(0.2);
    let mut fx = effect(1, 10.0, smoke);
    fx.particle_effects.push(flame);
    let mut sys = ParticleSystem::new(SystemConfig::default());
    sys.spawn(
        Arc::new(fx),
        owner_at(Vec3::new(0.0, 0.0, -30.0)),
        1.0,
        1,
        true,
        false,
    );
    run(&mut sys, 1.0);
    let key = |name: &str| sys.textures().iter().position(|t| t == name).unwrap() as u32;
    let (smoke_key, flame_key) = (key("Smoke.tex"), key("Flame.tex"));
    let mut frame = ParticleFrame::default();
    for yaw in [-0.05f32, -0.01, 0.0, 0.01, 0.05] {
        let camera = Camera {
            rotation: Quat::from_rotation_y(yaw),
            ..Camera::default()
        };
        sys.build_frame(&camera, &mut frame);
        let order: Vec<_> = frame.batches.iter().map(|b| b.texture).collect();
        assert_eq!(order, [Some(smoke_key), Some(flame_key)], "yaw {yaw}");
    }
}

#[test]
fn back_to_front_particles_within_an_emitter() {
    let mut m = machine(20.0, 10.0, 3.0);
    m.particle_shape = 0;
    let mut pe = particle_effect(m);
    pe.rendering.render_order = 3;
    // Launched away from the camera (owner faces -Z, camera at the origin looking -Z): newer particles are nearer.
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(
        Arc::new(effect(1, 10.0, pe)),
        owner_at(Vec3::new(0.0, 0.0, -2.0)),
        1.0,
        1,
        true,
        false,
    );
    run(&mut sys, 1.0);
    let mut frame = ParticleFrame::default();
    sys.build_frame(&Camera::default(), &mut frame);
    let z: Vec<f32> = frame.vertices.chunks(6).map(|q| q[0].position[2]).collect();
    assert!(
        z.windows(2).all(|w| w[0] <= w[1]),
        "farthest (most negative z) first: {z:?}"
    );
    assert_eq!(z.len(), sys.instance(h).unwrap().live_particles());
}

#[test]
fn atlas_frames_animate_and_start_at_random() {
    let t = ParticleTexture {
        texture: None,
        columns: 2,
        rows: 2,
        animation_rate: 0.1,
        flag: false,
    };
    assert_eq!(atlas_frame(&t, 0.0, 0.9), 0);
    assert_eq!(atlas_frame(&t, 0.11, 0.9), 1);
    assert_eq!(atlas_frame(&t, 0.35, 0.0), 3);
    assert_eq!(atlas_frame(&t, 0.45, 0.0), 0, "wraps around");
    let r = ParticleTexture {
        flag: true,
        ..t.clone()
    };
    assert_eq!(
        atlas_frame(&r, 0.02, 0.9),
        3,
        "random start: frame 3 + 0.2 frames"
    );
    assert_eq!(atlas_frame(&r, 0.12, 0.9), 0, "then on to the next");
    let still = ParticleTexture {
        animation_rate: 0.0,
        flag: true,
        ..t.clone()
    };
    assert_eq!(atlas_frame(&still, 5.0, 0.6), 2);
    assert_eq!(atlas_rect(&t, 3), [0.5, 0.5, 1.0, 1.0]);
    assert_eq!(atlas_rect(&t, 1), [0.5, 0.0, 1.0, 0.5]);
}

#[test]
fn line_particles_stretch_along_their_velocity() {
    let mut m = machine(10.0, 10.0, 4.0);
    m.particle_shape = 1;
    m.collision.member_3 = 0.5;
    m.member_4 = 4.0;
    let mut sys = ParticleSystem::new(SystemConfig::default());
    // Launched along +X (heading -90), seen from +Z.
    let owner = Owner {
        placement: Placement {
            position: Vec3::new(0.0, 0.0, -10.0),
            rotation: euler(-std::f32::consts::FRAC_PI_2, 0.0, 0.0),
        },
        ..Owner::default()
    };
    sys.spawn(
        Arc::new(effect(1, 10.0, particle_effect(m))),
        owner,
        1.0,
        1,
        true,
        false,
    );
    run(&mut sys, 0.5);
    let mut frame = ParticleFrame::default();
    sys.build_frame(&Camera::default(), &mut frame);
    let q = &frame.vertices[..6];
    // Length (1 + 0.5 x 4) x 1 = 3 along x, width 1 / 4 across.
    let length = q[2].position[0] - q[1].position[0];
    let width = (q[0].position[1] - q[1].position[1]).abs();
    assert!((length - 3.0).abs() < 1e-3, "{length}");
    assert!((width - 0.25).abs() < 1e-3, "{width}");
    let _ = c(0.0);
}

/// The CPU cost of a frame with a few thousand particles (run with `cargo test --release -p ss2-particles frame_cost
/// -- --ignored --nocapture`).
#[test]
#[ignore = "a timing, not a check"]
fn frame_cost_with_thousands_of_particles() {
    let mut m = machine(250.0, 2.0, 2.0);
    m.emission.dir_heading = mm(-180.0, 180.0);
    m.emission.dir_pitch = mm(0.0, 90.0);
    m.life.weight = mm(0.2, 0.5);
    m.life.velocity_damping = c(0.5);
    m.emission.member_20 = true;
    m.emission.spin = mm(-90.0, 90.0);
    let fx = Arc::new(effect(1, 10.0, particle_effect(m)));
    let mut sys = ParticleSystem::new(SystemConfig::default());
    for i in 0..10 {
        sys.spawn(
            fx.clone(),
            owner_at(Vec3::new(i as f32 * 3.0, 0.0, -20.0)),
            1.0,
            i,
            true,
            false,
        );
    }
    run(&mut sys, 3.0);
    let mut frame = ParticleFrame::default();
    let camera = Camera::default();
    let n = 300;
    let t = std::time::Instant::now();
    for _ in 0..n {
        sys.update(FRAME, camera.position);
    }
    let update = t.elapsed().as_secs_f64() * 1e3 / f64::from(n);
    let t = std::time::Instant::now();
    for _ in 0..n {
        sys.build_frame(&camera, &mut frame);
    }
    let build = t.elapsed().as_secs_f64() * 1e3 / f64::from(n);
    eprintln!(
        "{} particles: update {update:.3} ms, build {build:.3} ms ({} quads, {} batches)",
        sys.live_particles(),
        frame.quads(),
        frame.batches.len()
    );
    assert!(sys.live_particles() > 4000);
}

#[test]
fn orientation_3_faces_the_surface_normal_and_4_the_mirrored_travel() {
    let owner = Owner {
        direction: Some(Vec3::X),
        reflected: Some(Vec3::Z),
        ..Owner::default()
    };
    for (raw, expected) in [(3, Vec3::X), (4, Vec3::Z), (0, Vec3::NEG_Z)] {
        let mut pe = particle_effect(machine(10.0, 5.0, 2.0));
        pe.orientation = raw;
        let mut sys = ParticleSystem::new(SystemConfig::default());
        let h = sys.spawn(Arc::new(effect(1, 10.0, pe)), owner, 1.0, 1, true, false);
        run(&mut sys, 0.5);
        let p = sys.instance(h).unwrap().emitters()[0].particles[0];
        assert!(
            (p.direction - expected).length() < 1e-4,
            "orientation {raw}: {:?}",
            p.direction
        );
    }
    // Without either, the owner's own orientation.
    let mut pe = particle_effect(machine(10.0, 5.0, 2.0));
    pe.orientation = 4;
    let mut sys = ParticleSystem::new(SystemConfig::default());
    let h = sys.spawn(
        Arc::new(effect(1, 10.0, pe)),
        owner_at(Vec3::ZERO),
        1.0,
        1,
        true,
        false,
    );
    run(&mut sys, 0.5);
    let p = sys.instance(h).unwrap().emitters()[0].particles[0];
    assert!((p.direction - Vec3::NEG_Z).length() < 1e-4);
}

#[test]
fn the_density_makes_that_share_of_the_particles_and_one_is_unchanged() {
    let steady = |density: f32| {
        let fx = effect(1, 5.0, particle_effect(machine(10.0, 1.0, 0.0)));
        let mut sys = ParticleSystem::new(SystemConfig::default());
        sys.set_density(density);
        let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, false);
        run(&mut sys, 3.0);
        sys.instance(h).unwrap().live_particles()
    };
    let full = steady(1.0);
    assert!((9..=11).contains(&full), "default density: {full}");
    let half = steady(0.5);
    assert!((4..=6).contains(&half), "half density: {half}");
    assert_eq!(steady(0.0), 0);
}

#[test]
fn a_burst_at_low_density_keeps_its_timeline() {
    let mut pe = particle_effect(machine(1000.0, 0.5, 1.0));
    pe.max_particles = 10;
    let fx = effect(0, 1.0, pe);
    let mut sys = ParticleSystem::new(SystemConfig::default());
    sys.set_density(0.3);
    let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, true);
    run(&mut sys, 0.1);
    assert_eq!(sys.instance(h).unwrap().live_particles(), 3);
    assert!(super::kept_by_density(0, 1.0, 9) && super::kept_by_density(7, f32::NAN, 9));
}

/// T04-191: a flash of one particle, and a glow that is one particle after another, were not drawn or went out at times.
#[test]
fn an_effect_of_one_particle_is_drawn_at_every_density() {
    for density in [0.1, 0.3, 0.6, 0.85, 1.0] {
        // One particle a second, each of which lives for one and a half.
        let spawned = |life_type: u32, most: u32| {
            let mut pe = particle_effect(machine(1.0, 1.5, 0.0));
            pe.max_particles = most;
            let mut sys = ParticleSystem::new(SystemConfig::default());
            sys.set_density(density);
            let fx = Arc::new(effect(life_type, 30.0, pe));
            let h = sys.spawn(fx, owner_at(Vec3::ZERO), 1.0, 1, true, false);
            run(&mut sys, 1.2);
            (sys, h)
        };
        let (sys, h) = spawned(0, 1);
        let flash = sys.instance(h).unwrap().live_particles();
        assert_eq!(flash, 1, "a flash at {density}");
        let (mut sys, h) = spawned(1, 1000);
        for tenth in 0..100 {
            run(&mut sys, 0.1);
            let glow = sys.instance(h).unwrap().live_particles();
            assert!(
                glow > 0,
                "a glow at {density}, {tenth} tenths of a second on"
            );
        }
    }
}

#[test]
fn the_particle_bias_multiplies_the_rate_and_the_count_of_a_burst() {
    let steady = |bias: f32| {
        let fx = effect(1, 5.0, particle_effect(machine(10.0, 1.0, 0.0)));
        let mut sys = ParticleSystem::new(SystemConfig::default());
        sys.set_bias(bias);
        let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, false);
        run(&mut sys, 3.0);
        sys.instance(h).unwrap().live_particles()
    };
    assert!((19..=21).contains(&steady(2.0)), "{}", steady(2.0));
    assert!((9..=11).contains(&steady(f32::NAN)), "as authored");
    let burst = |bias: f32| {
        let mut pe = particle_effect(machine(1000.0, 0.5, 1.0));
        pe.max_particles = 3;
        let fx = effect(0, 1.0, pe);
        let mut sys = ParticleSystem::new(SystemConfig::default());
        sys.set_bias(bias);
        let h = sys.spawn(Arc::new(fx), owner_at(Vec3::ZERO), 1.0, 1, true, true);
        run(&mut sys, 0.1);
        sys.instance(h).unwrap().live_particles()
    };
    assert_eq!(burst(2.0), 6);
    assert_eq!(burst(0.75), 2, "the count is cut to a whole number");
}
