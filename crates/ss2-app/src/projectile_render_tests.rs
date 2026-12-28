//! Unit tests for [`super`] (the turning and the spin), and the data-gated census of the retail projectiles' bodies.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::Vec3;
use ss2_game::combat_fx::{ProjectileSource, ProjectileView};
use ss2_game::combat_fx_data::{ProjectileVisual, projectile_files};
use ss2_game::projectile::ProjectileId;

use super::*;

fn visual() -> ProjectileVisual {
    ProjectileVisual {
        model: "m.mdl".into(),
        trail: Vec::new(),
        explosion: Vec::new(),
        stretch: (1.0, 1.0),
        surface_event: String::new(),
        upward: true,
        horizontal: false,
        spin: (Vec3::ZERO, Vec3::ZERO),
    }
}

fn view(facing: Vec3, velocity: Vec3) -> ProjectileView {
    ProjectileView {
        id: ProjectileId(7),
        source: ProjectileSource::NONE,
        position: Vec3::ZERO,
        velocity,
        fire_power: 0.0,
        facing: facing.normalize(),
        age: 0.5,
        homing: false,
        turned: ss2_core::math::Quat::IDENTITY,
        touched_at: None,
    }
}

/// T04-154: a part laid over another is drawn by its passes, not as a grey glow; a blended part still glows.
#[test]
fn a_part_laid_over_another_is_not_a_glow() {
    use ss2_render_api::scene_data::{MaterialPass, PassProgram, SpecularMaterial};
    let pass = MaterialPass {
        texture: None,
        alpha: AlphaMode::Opaque,
        program: PassProgram::Specular(SpecularMaterial {
            colour: [0.5; 4],
            specular_colour: [0.5; 3],
            power: 1.0,
            gloss: 0.0,
            full_bright: false,
            blend: ParticleBlend::Additive,
            base_uv: ss2_render_api::scene_data::ShadeMaterial::IDENTITY_UV,
            detail: None,
            shade: None,
            animation: None,
        }),
        replaces_base: true,
        double_sided: false,
        lightmapped: false,
    };
    let over = MaterialData {
        base_color: [1.0, 1.0, 1.0, 0.0],
        alpha: AlphaMode::Blend,
        passes: vec![pass],
        ..MaterialData::FALLBACK
    };
    assert!(!glows(&over));
    let flame = MaterialData {
        passes: Vec::new(),
        ..over
    };
    assert!(glows(&flame));
    assert!(!glows(&MaterialData::FALLBACK));
}

fn forward(visual: &ProjectileVisual, view: &ProjectileView) -> Vec3 {
    rotation_of(visual, view) * Vec3::NEG_Z
}

fn up(visual: &ProjectileVisual, view: &ProjectileView) -> Vec3 {
    rotation_of(visual, view) * Vec3::Y
}

fn near(a: Vec3, b: Vec3) {
    assert!(a.distance(b) < 1e-4, "{a} is not {b}");
}

#[test]
fn a_projectile_looks_where_it_was_launched_not_where_it_falls() {
    let launch = Vec3::new(1.0, 0.5, -1.0).normalize();
    // A grenade at the top of its arc and coming down.
    let falling = view(launch, Vec3::new(10.0, -20.0, -10.0));
    near(forward(&visual(), &falling), launch);
    assert!(up(&visual(), &falling).y > 0.8, "upright, no bank");
    // Straight up and down still has a rotation.
    for way in [Vec3::Y, Vec3::NEG_Y] {
        near(forward(&visual(), &view(way, way)), way);
    }
    let level = ProjectileVisual {
        horizontal: true,
        ..visual()
    };
    near(
        forward(&level, &falling),
        Vec3::new(1.0, 0.0, -1.0).normalize(),
    );
}

#[test]
fn a_homing_projectile_turns_as_its_upward_flag_says() {
    let turned = |launch: Vec3, upward: bool| {
        let visual = ProjectileVisual { upward, ..visual() };
        let view = ProjectileView {
            homing: true,
            turned: ss2_core::math::Quat::IDENTITY,
            touched_at: None,
            ..view(launch, Vec3::new(30.0, 0.0, 0.0))
        };
        (forward(&visual, &view), up(&visual, &view))
    };
    // Not upward: it follows the velocity whatever the launch, keeping its own up.
    let (f, u) = turned(Vec3::NEG_Z, false);
    near(f, Vec3::X);
    near(u, Vec3::Y);
    // Upward and launched level: the first look stays.
    near(turned(Vec3::NEG_Z, true).0, Vec3::NEG_Z);
    // Upward and launched steeply: the velocity, with the world's up.
    let (f, u) = turned(Vec3::new(0.0, 1.0, -1.0), true);
    near(f, Vec3::X);
    near(u, Vec3::Y);
}

#[test]
fn the_spin_is_between_the_bounds_the_same_every_time_and_turns_with_age() {
    let bounds = (
        Vec3::new(-900.0, -900.0, 0.0),
        Vec3::new(900.0, -1800.0, 0.0),
    );
    let mut seen = BTreeSet::new();
    for id in 0..200 {
        let spin = spin_of(bounds, id);
        assert!((-900.0..=900.0).contains(&spin.x), "{spin}");
        assert!((-1800.0..=-900.0).contains(&spin.y), "{spin}");
        assert_eq!(spin.z, 0.0);
        assert_eq!(spin, spin_of(bounds, id));
        seen.insert(spin.x.to_bits());
    }
    assert!(seen.len() > 190, "each projectile its own");

    // A quarter turn of pitch a second, nose up: after one second it looks up.
    let pitching = ProjectileVisual {
        spin: (Vec3::new(0.0, 90.0, 0.0), Vec3::new(0.0, 90.0, 0.0)),
        ..visual()
    };
    let mut flight = view(Vec3::NEG_Z, Vec3::NEG_Z);
    flight.age = 0.0;
    near(forward(&pitching, &flight), Vec3::NEG_Z);
    flight.age = 1.0;
    near(forward(&pitching, &flight), Vec3::Y);
    // Heading turns about the up axis.
    let heading = ProjectileVisual {
        spin: (Vec3::new(90.0, 0.0, 0.0), Vec3::new(90.0, 0.0, 0.0)),
        ..visual()
    };
    near(forward(&heading, &flight), Vec3::NEG_X);
}

/// Every projectile file's body: what has solid parts, what glows, what is animated and what has nothing to draw.
#[test]
fn every_projectile_of_the_game_has_its_body_resolved() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let files = projectile_files(&vfs);
    let (mut solid, mut glow, mut animated, mut spinning) = (0, 0, 0, 0);
    let mut nothing = Vec::new();
    let mut models: BTreeMap<String, usize> = BTreeMap::new();
    let mut blends: BTreeMap<String, usize> = BTreeMap::new();
    let mut slowest = (std::time::Duration::ZERO, "");
    for path in &files {
        let started = std::time::Instant::now();
        let look = look_of(&vfs, path).unwrap_or_else(|e| panic!("{path}: {e}"));
        let name = path.rsplit('/').next().unwrap();
        slowest = slowest.max((started.elapsed(), name));
        *models
            .entry(look.visual.model.to_ascii_lowercase())
            .or_default() += 1;
        spinning += usize::from(look.visual.spin != (Vec3::ZERO, Vec3::ZERO));
        let Some(first) = look.poses.first() else {
            assert!(!look.visual.trail.is_empty(), "{path}: never seen");
            nothing.push(name.to_string());
            continue;
        };
        solid += usize::from(!first.solid.is_empty());
        glow += usize::from(!first.glow.is_empty());
        for g in &first.glow {
            *blends.entry(format!("{:?}", g.blend)).or_default() += 1;
            assert!(!g.corners.is_empty() && g.corners.len() % 3 == 0, "{path}");
        }
        for s in &first.solid {
            s.mesh.validate().unwrap_or_else(|e| panic!("{path}: {e}"));
        }
        if look.poses.len() > 1 {
            animated += 1;
            println!(
                "animated {name}: {} poses of {:.3} s",
                look.poses.len(),
                look.pose_seconds
            );
        }
    }
    println!(
        "{} projectile files, {} models: {solid} with solid parts, {glow} with blended parts ({blends:?}), \
         {animated} animated, {spinning} spinning; nothing to draw: {nothing:?}",
        files.len(),
        models.len()
    );
    println!("slowest to read: {:?} ({})", slowest.0, slowest.1);
    assert_eq!(files.len(), 94);
    // The flames' two models have no mesh for the PC: their trails are what is seen. (Prince Chan's breath is a
    // refracting shape only, drawn by the refraction pass: T04-087.)
    assert_eq!(nothing, ["dragonmouthflame.ep", "flame.ep", "flamer.ep"]);
    assert_eq!(spinning, 9);
    assert!(animated >= 8, "{animated}");
}
