//! Tests of the debris: hand-built effects, and one retail house.

use ss2_physics::query::QueryWorld;
use ss2_physics::spatial::TriMesh;

use super::*;

/// A floor at height 0.
fn floor() -> QueryWorld {
    let corners = [
        Vec3::new(-100.0, 0.0, -100.0),
        Vec3::new(-100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, 100.0),
        Vec3::new(100.0, 0.0, -100.0),
    ];
    let mesh = TriMesh::new(&corners, &[0, 1, 2, 0, 2, 3]).unwrap();
    let mut world = QueryWorld::new();
    world.set_static(mesh, vec![Default::default(); 2]).unwrap();
    world
}

fn plank(spread: Spread) -> DestructionDebris {
    DestructionDebris {
        alternatives: vec![WeightedDebris {
            weight: 1,
            model: "plank.mdl".into(),
            stretch: [1.0, 1.0],
            speed: [5.0, 5.0],
            direction: Vec3::Y,
            fixed_direction: true,
            disturbance: [[0.0; 2]; 3],
            spin: [90.0, 90.0],
            life: [4.0, 4.0],
        }],
        translation: Vec3::new(0.0, 2.0, 0.0),
        rotation: Quat::IDENTITY,
        spread,
    }
}

fn broke() -> ModelBreak {
    ModelBreak {
        model: "house.mdl".into(),
        position: Vec3::new(1.0, 0.0, 1.0),
        rotation: Quat::IDENTITY,
        stretch: 2.0,
    }
}

#[test]
fn a_piece_flies_falls_lies_and_goes() {
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));
    let mut debris = Debris::default();
    debris.spawn(&plank(Spread::Point), &broke());
    let start = debris.pieces()[0].clone();
    assert!((start.position - Vec3::new(1.0, 4.0, 1.0)).length() < 1e-4);
    assert_eq!(start.stretch, 2.0);
    debris.step(&world, gravity, 0.05);
    assert!(debris.pieces()[0].position.y > 4.0, "it flies up first");
    for _ in 0..60 {
        debris.step(&world, gravity, 0.05);
    }
    let lying = debris.pieces()[0].clone();
    assert!(lying.resting && lying.position.y < 0.2, "{lying:?}");
    for _ in 0..30 {
        debris.step(&world, gravity, 0.05);
    }
    assert!(debris.pieces().is_empty());
}

#[test]
fn a_line_spreads_its_pieces_along_it() {
    let mut rolls = Rolls::default();
    let line = Spread::Line {
        length: 10.0,
        radius: 0.0,
        count: 3,
    };
    let places = spread_places(line, &mut rolls);
    assert_eq!(
        places,
        [
            Vec3::new(-5.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::new(5.0, 0.0, 0.0)
        ]
    );
    let mut debris = Debris::default();
    debris.spawn(&plank(line), &broke());
    assert_eq!(debris.pieces().len(), 3);
}

#[test]
fn only_so_many_pieces_are_kept() {
    let mut debris = Debris::default();
    let many = plank(Spread::Box {
        size: Vec3::ONE,
        count: 64,
    });
    for _ in 0..8 {
        debris.spawn(&many, &broke());
    }
    assert_eq!(debris.pieces().len(), MAX_PIECES);
}

/// Data-gated: a house of the first level throws its timbers.
#[test]
fn a_retail_house_throws_debris() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = "Content/SeriousSam2/Models/Levels/01_Mdigbo/Architecture/House_04/House.mdl";
    let config = destruction_of(&vfs, path).unwrap();
    assert!(!config.debris.is_empty() && !config.particles.is_empty());
    let mut debris = Debris::default();
    for effect in &config.debris {
        debris.spawn(effect, &broke());
    }
    assert!(!debris.pieces().is_empty());
}
