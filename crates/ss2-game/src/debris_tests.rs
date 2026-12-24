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
            trail: None,
            toughness: 4,
            explode_on_timer: false,
            collision: 3,
        }],
        translation: Vec3::new(0.0, 2.0, 0.0),
        rotation: Quat::IDENTITY,
        bone: String::new(),
        spread,
        transfer_velocity: true,
    }
}

fn broke() -> ModelBreak {
    ModelBreak::new(
        "house.mdl".into(),
        Vec3::new(1.0, 0.0, 1.0),
        Quat::IDENTITY,
        2.0,
    )
}

/// T09-829: a direction the file fixes is not turned with the model.
#[test]
fn a_fixed_way_is_a_way_of_the_world() {
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].direction = Vec3::X;
    let mut at = broke();
    at.rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
    let mut debris = Debris::default();
    debris.spawn(&effect, &at);
    let velocity = debris.pieces()[0].velocity;
    assert!((velocity - Vec3::X * 5.0).length() < 1e-3, "{velocity}");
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
fn a_piece_takes_the_breakers_velocity_when_its_effect_says_so() {
    let mut moving = broke();
    moving.velocity = Vec3::new(3.0, 0.0, -1.0);
    for (transfer, velocity) in [
        (true, Vec3::new(3.0, 5.0, -1.0)),
        (false, Vec3::new(0.0, 5.0, 0.0)),
    ] {
        let mut effect = plank(Spread::Point);
        effect.transfer_velocity = transfer;
        let mut debris = Debris::default();
        debris.spawn(&effect, &moving);
        let flying = debris.pieces()[0].flying().unwrap();
        assert!((flying - velocity).length() < 1e-4, "{transfer}: {flying}");
    }
}

/// The plank's piece with its toughness and whether it breaks with its time.
fn tough(toughness: u32, explode_on_timer: bool) -> DestructionDebris {
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].toughness = toughness;
    effect.alternatives[0].explode_on_timer = explode_on_timer;
    effect
}

#[test]
fn a_piece_breaks_by_its_toughness() {
    // 0 always breaks; the others above 2, 4 and 8 metres a second; 4 never.
    for (toughness, speed, breaks) in [
        (0, 0.0, true),
        (1, 1.9, false),
        (1, 2.1, true),
        (2, 4.0, false),
        (2, 4.1, true),
        (3, 8.0, false),
        (3, 8.5, true),
        (4, 1000.0, false),
    ] {
        assert_eq!(
            breaks_on_touch(toughness, speed),
            breaks,
            "{toughness} {speed}"
        );
    }
}

#[test]
fn a_piece_that_lands_hard_breaks_where_it_lands() {
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));
    let mut debris = Debris::default();
    // Toughness 0 breaks on the first touch whatever its time says.
    debris.spawn(&tough(0, false), &broke());
    for _ in 0..80 {
        debris.step(&world, gravity, 0.05);
    }
    assert!(debris.pieces().is_empty());
    let broken = debris.take_broken();
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].model, "plank.mdl");
    assert!(broken[0].position.y < 0.2, "{:?}", broken[0].position);
    assert_eq!(broken[0].stretch, 2.0);
    assert!(debris.take_broken().is_empty(), "taken once");
}

#[test]
fn a_piece_breaks_with_its_time_only_if_it_is_made_to() {
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));
    for (explode, broken) in [(true, 1), (false, 0)] {
        let mut debris = Debris::default();
        // Never breaks by a touch: it lies, and goes when its time is up.
        debris.spawn(&tough(4, explode), &broke());
        for _ in 0..120 {
            debris.step(&world, gravity, 0.05);
        }
        assert!(debris.pieces().is_empty());
        assert_eq!(
            debris.take_broken().len(),
            broken,
            "explode on timer: {explode}"
        );
    }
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

#[test]
fn one_piece_more_breaks_the_oldest_without_pieces_of_its_own() {
    let mut debris = Debris::default();
    let one = plank(Spread::Point);
    for _ in 0..MAX_PIECES {
        debris.spawn(&one, &broke());
    }
    let oldest = debris.pieces()[0].clone();
    assert!(debris.take_broken().is_empty());
    debris.spawn(&one, &broke());
    let gone = debris.take_broken();
    assert_eq!(gone.len(), 1);
    assert!(gone[0].bare);
    assert_eq!(gone[0].model, oldest.model);
    assert_eq!(debris.pieces().len(), MAX_PIECES);
    assert!(debris.pieces().iter().all(|p| p.id != oldest.id));
}

#[test]
fn debris_switched_off_makes_no_pieces() {
    let mut debris = Debris::default();
    debris.spawn(&plank(Spread::Point), &broke());
    debris.set_limit(0);
    assert!(debris.pieces().is_empty());
    debris.spawn(&plank(Spread::Point), &broke());
    assert!(debris.pieces().is_empty() && debris.take_broken().is_empty());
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

/// A pool from the floor up to height 2, as the game's water finds a body in it.
fn pool(feet: Vec3, height: f32) -> Option<Soak> {
    let water = fluids::Fluid {
        min: Vec3::new(-100.0, 0.0, -100.0),
        max: Vec3::new(100.0, 2.0, 100.0),
        density: 1000.0,
        damping: 0.85,
    };
    fluids::box_in([(&water, Mat4::IDENTITY)], feet, height)
}

/// One piece of the given weight, dropped from 6 m up (T07-064).
fn dropped_into_the_pool(density: f32) -> (Debris, QueryWorld) {
    let world = floor();
    let mut debris = Debris::default();
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].speed = [0.0, 0.0];
    effect.translation = Vec3::new(0.0, 6.0, 0.0);
    effect.alternatives[0].life = [20.0, 20.0];
    debris.spawn_weighing(&effect, &broke(), &|_| PieceBody {
        density,
        size: 0.2,
        mass: 0.0,
        ..PieceBody::default()
    });
    (debris, world)
}

#[test]
fn a_light_piece_floats_in_water_and_a_heavy_one_sinks_to_the_bed() {
    let gravity = Vec3::new(0.0, -30.0, 0.0);
    // (The water takes its speed slowly: a floating piece bobs for some ten seconds, T09-798.)
    for (density, floats) in [(500.0, true), (4000.0, false)] {
        let (mut debris, world) = dropped_into_the_pool(density);
        for _ in 0..(15.0 * 60.0) as u32 {
            debris.step_in_water(&world, gravity, 1.0 / 60.0, &pool);
        }
        let y = debris.pieces()[0].position.y;
        if floats {
            // Half of it is under.
            assert!((y - 2.0).abs() < 0.05, "floats at {y}");
        } else {
            assert!(y < 0.3, "on the bed at {y}");
        }
    }
}

#[test]
fn a_piece_of_no_known_weight_falls_through_water_as_it_always_did() {
    let (mut debris, world) = dropped_into_the_pool(0.0);
    debris.pieces.iter_mut().for_each(|p| p.body.size = 0.0);
    for _ in 0..(3.0 * 60.0) as u32 {
        debris.step_in_water(&world, Vec3::new(0.0, -30.0, 0.0), 1.0 / 60.0, &pool);
    }
    assert!(debris.pieces()[0].position.y < 0.3);
}

/// T09-218: every debris creator of the tool files explodes when its time is up.
#[test]
fn a_tool_that_flew_off_breaks_when_its_time_is_up() {
    let mut debris = Debris::default();
    debris.fling(
        "zapgun.mdl",
        Vec3::new(0.0, 1.0, 0.0),
        Quat::IDENTITY,
        1.0,
        Vec3::ZERO,
        Vec3::ZERO,
        0.5,
        PieceBody::default(),
    );
    let gravity = Vec3::new(0.0, -10.0, 0.0);
    for _ in 0..16 {
        debris.step(&floor(), gravity, 0.05);
    }
    assert!(debris.pieces().is_empty());
    let broken = debris.take_broken();
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].model, "zapgun.mdl");
}

#[test]
fn a_blast_pushes_the_pieces_thrown_after_the_mark_away_from_its_centre() {
    let mut debris = Debris::default();
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].speed = [0.0, 0.0];
    debris.fling(
        "old.mdl",
        Vec3::new(5.0, 0.0, 0.0),
        Quat::IDENTITY,
        1.0,
        Vec3::ZERO,
        Vec3::ZERO,
        5.0,
        PieceBody::default(),
    );
    let mark = debris.thrown();
    debris.spawn_weighing(&effect, &broke(), &|_| PieceBody {
        density: 0.0,
        size: 0.0,
        mass: 100.0,
        ..PieceBody::default()
    });
    let centre = Vec3::new(0.0, 4.0, 1.0);
    let push = BlastPush {
        impulse: 2000.0,
        up_ratio: 0.0,
        hotspot: 5.0,
        falloff: 10.0,
    };
    debris.blast(mark, centre, push);
    let old = debris.pieces()[0].flying().unwrap();
    assert_eq!(
        old,
        Vec3::ZERO,
        "a piece thrown before the blast is not pushed"
    );
    let new = debris.pieces()[1].flying().unwrap();
    // Mass 100 x stretch 2 = 200 kg: 2000 / 200 = 10 m/s, away from the centre (+x here).
    assert!((new - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-3, "{new}");
    // A piece with no known mass, or a blast with no impulse, changes nothing.
    debris.blast(
        0,
        centre,
        BlastPush {
            impulse: 0.0,
            up_ratio: 0.5,
            ..push
        },
    );
    assert!((debris.pieces()[1].flying().unwrap() - new).length() < 1e-6);
}

#[test]
fn each_piece_has_its_own_number_and_the_trail_of_its_model() {
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].trail = Some("blood.pfx".into());
    let mut debris = Debris::default();
    debris.spawn(&effect, &broke());
    debris.spawn(&effect, &broke());
    let [a, b] = debris.pieces() else {
        panic!("two pieces")
    };
    assert_ne!(a.id, b.id);
    assert_eq!(a.trail.as_deref(), Some("blood.pfx"));
    assert!(a.flying().is_some());
}

#[test]
fn a_blast_pushes_less_with_distance_and_not_beyond_its_fall_off() {
    let push = BlastPush {
        impulse: 1000.0,
        up_ratio: 0.0,
        hotspot: 2.0,
        falloff: 6.0,
    };
    assert_eq!(push.share_at(0.0), 1.0);
    assert_eq!(push.share_at(2.0), 1.0);
    assert!((push.share_at(4.0) - 0.5).abs() < 1e-6);
    assert_eq!(push.share_at(6.0), 0.0);
    assert_eq!(push.share_at(9.0), 0.0);
    // A blast with no fall-off distance reaches nothing.
    assert_eq!(BlastPush::default().share_at(0.0), 0.0);

    let mut debris = Debris::default();
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].speed = [0.0, 0.0];
    let mark = debris.thrown();
    // Mass 100 (stretch 1 here is not assumed: read what the piece got).
    debris.spawn_weighing(&effect, &broke(), &|_| PieceBody {
        density: 0.0,
        size: 0.0,
        mass: 100.0,
        ..PieceBody::default()
    });
    let at = debris.pieces()[0].position;
    let mass = debris.pieces()[0].body.mass;
    // Four metres from the centre: half the impulse over the mass.
    debris.blast(mark, at - Vec3::new(4.0, 0.0, 0.0), push);
    let v = debris.pieces()[0].flying().unwrap();
    assert!((v.x - 500.0 / mass).abs() < 1e-3, "{v}");
    // Far away: untouched.
    let mut debris2 = debris.clone();
    let before = debris2.pieces()[0].flying().unwrap();
    debris2.blast(mark, at - Vec3::new(40.0, 0.0, 0.0), push);
    assert_eq!(debris2.pieces()[0].flying().unwrap(), before);
}

#[test]
fn a_broken_piece_is_handed_to_the_presentation_with_its_sound() {
    let mut world = crate::entities::GameplayWorld::new();
    world.note_debris_break(broke());
    let breaks = world.take_model_breaks();
    assert_eq!(breaks, [broke()]);
    assert_eq!(
        world.take_world_sounds(),
        [crate::world_sounds::WorldSound::Broke {
            model: "house.mdl".into(),
            position: Vec3::new(1.0, 0.0, 1.0),
        }]
    );
}

#[test]
fn debris_on_a_bone_starts_where_the_bone_was_posed() {
    let mut on_arm = plank(Spread::Point);
    on_arm.bone = "R_Arm".into();
    // The arm hangs one metre up and is turned a quarter about the vertical axis of the model.
    let pose = Mat4::from_rotation_translation(
        Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let mut at = broke();
    at.bones = vec![("r_arm".into(), pose)];
    let mut debris = Debris::default();
    debris.spawn(&on_arm, &at);
    let piece = &debris.pieces()[0];
    // The distribution's own two metres up are added to the bone's place, then the model's stretch of 2.
    assert!(
        (piece.position - Vec3::new(1.0, 6.0, 1.0)).length() < 1e-4,
        "{piece:?}"
    );
    assert!(
        piece
            .rotation
            .angle_between(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
            < 1e-4
    );
    // A bone the pose of which is not known leaves the debris where the file places it.
    let mut unknown = Debris::default();
    unknown.spawn(&on_arm, &broke());
    assert!((unknown.pieces()[0].position - Vec3::new(1.0, 4.0, 1.0)).length() < 1e-4);
}

/// A plank 2 m long thrown up spinning, as a box (T07-007).
fn tumbling(half: Vec3, centre: Vec3) -> Debris {
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].spin = [70.0, 200.0];
    effect.alternatives[0].life = [20.0, 20.0];
    effect.rotation = Quat::from_rotation_z(1.1);
    let mut debris = Debris::default();
    debris.spawn_weighing(&effect, &broke(), &|_| PieceBody {
        half,
        centre,
        ..PieceBody::default()
    });
    debris
}

#[test]
fn a_plank_comes_to_lie_flat_on_the_ground() {
    let world = floor();
    let gravity = Vec3::new(0.0, -20.0, 0.0);
    // Half of it, at stretch 2.
    let half = Vec3::new(0.5, 0.05, 0.15);
    for centre in [Vec3::ZERO, Vec3::new(0.5, 0.0, 0.0)] {
        for dt in [1.0 / 144.0, 1.0 / 60.0, 1.0 / 20.0] {
            let mut debris = tumbling(half, centre);
            for _ in 0..(8.0 / dt) as u32 {
                debris.step(&world, gravity, dt);
                let p = &debris.pieces()[0];
                assert!(p.middle().y > 0.0 && p.velocity.length() < 40.0, "{p:?}");
            }
            let p = &debris.pieces()[0];
            assert!(p.resting, "still moving at {dt}: {p:?}");
            let up = p.rotation * Vec3::Y;
            assert!(up.y.abs() > 0.99, "not flat at {dt}: {up:?}");
            assert!((p.middle().y - 0.1).abs() < 0.03, "{:?}", p.middle());
        }
    }
}

#[test]
fn a_tough_enough_box_breaks_as_it_lands_hard() {
    let world = floor();
    for (toughness, broken) in [(1, 1), (4, 0)] {
        let mut debris = tumbling(Vec3::splat(0.1), Vec3::ZERO);
        debris.pieces[0].toughness = toughness;
        for _ in 0..180 {
            debris.step(&world, Vec3::new(0.0, -20.0, 0.0), 1.0 / 60.0);
        }
        assert_eq!(debris.take_broken().len(), broken);
    }
}

#[test]
fn a_lowered_limit_keeps_the_newest_pieces() {
    let mut debris = Debris::default();
    debris.set_limit(40);
    let many = Spread::Box {
        size: Vec3::ONE,
        count: 40,
    };
    debris.spawn(&plank(many), &broke());
    debris.set_limit(15);
    assert_eq!(debris.pieces().len(), 15);
    assert_eq!(debris.pieces()[0].id, 26, "the oldest went");
}

#[test]
fn a_lying_piece_moves_only_when_the_push_beats_its_friction() {
    let mut debris = Debris::default();
    debris.spawn_weighing(&plank(Spread::Point), &broke(), &|_| PieceBody {
        mass: 10.0,
        ..PieceBody::default()
    });
    debris.pieces[0].resting = true;
    debris.pieces[0].velocity = Vec3::ZERO;
    debris.push(10.0, |_, _, _| Some((Vec3::X, 50.0)));
    assert!(debris.pieces()[0].flying().is_none(), "friction holds 60 N");
    debris.push(10.0, |_, _, _| Some((Vec3::X, 2_000.0)));
    assert_eq!(debris.pieces()[0].flying(), Some(Vec3::X));
}

#[test]
fn a_piece_with_no_mass_is_not_pushed() {
    let mut debris = Debris::default();
    debris.spawn(&plank(Spread::Point), &broke());
    let before = debris.pieces()[0].flying();
    debris.push(10.0, |_, _, _| Some((Vec3::X * 99.0, 2_000.0)));
    assert_eq!(debris.pieces()[0].flying(), before);
}

/// T09-828: a piece of collision mode 0 (`DC_IGNORE_ALL`) meets nothing.
#[test]
fn a_piece_that_collides_with_nothing_falls_through_the_floor() {
    let mut effect = plank(Spread::Point);
    effect.alternatives[0].collision = 0;
    effect.alternatives[0].toughness = 0;
    let mut debris = Debris::default();
    debris.spawn(&effect, &broke());
    let (world, gravity) = (floor(), Vec3::new(0.0, -20.0, 0.0));
    for _ in 0..30 {
        debris.step(&world, gravity, 0.05);
    }
    assert!(
        debris.pieces()[0].position.y < -1.0,
        "{:?}",
        debris.pieces()[0]
    );
    assert!(debris.take_broken().is_empty());
}
