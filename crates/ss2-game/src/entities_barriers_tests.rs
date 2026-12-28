//! Barrier and force fields (T09-081): `Enable`/`Disable`, what an enabled field stops, and the
//! real barrier models of the retail worlds.

use ss2_core::math::Vec3;
use ss2_sim::{EntityId, Record, RecordValue, Transform};

use super::*;
use crate::macros::MacroValue;
use crate::projectile::{DamageHit, DamageTarget as _, DamageType};

fn barrier(id: u32, custom: bool, at: [f32; 3]) -> Record {
    Record {
        placement: Some(Transform::from_translation(at)),
        ..Record::new(id, "SBarrierFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SBarrierFieldEntity", "en_bEnabled", RecordValue::Int(1))
    .member(
        "SBarrierFieldEntity",
        "en_bCustom",
        RecordValue::Int(custom.into()),
    )
}

fn force_field(id: u32) -> Record {
    Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(id, "CForceFieldEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("CForceFieldEntity", "en_bEnabled", RecordValue::Int(1))
}

/// A wall: a 20 m wide, 10 m tall quad standing in the plane z = 0 (model space).
fn wall() -> Vec<[Vec3; 3]> {
    let (a, b, c, d) = (
        Vec3::new(-10.0, 0.0, 0.0),
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(10.0, 10.0, 0.0),
        Vec3::new(-10.0, 10.0, 0.0),
    );
    vec![[a, b, c], [a, c, d]]
}

fn spawn(records: &[Record]) -> (GameplayWorld, Vec<EntityId>) {
    let mut world = GameplayWorld::new();
    let report = world.spawn_records(records);
    let ids = report.entities.iter().map(|&(_, e)| e.unwrap()).collect();
    (world, ids)
}

fn act(world: &mut GameplayWorld, target: EntityId, name: &str) {
    let outcome = world.action_for_test(MacroValue::Entity(target), name, &[]);
    assert!(
        matches!(outcome, ActionOutcome::Done),
        "{name} must finish at once, not wait: {outcome:?}"
    );
}

/// A player's move against the fields as they stand now.
fn constrain_player(world: &GameplayWorld, from: Vec3, to: Vec3) -> Vec3 {
    world
        .barrier_set()
        .constrain(from, to, &Body::walker(0.4, 1.7))
}

fn walk_into_the_wall(world: &GameplayWorld) -> Vec3 {
    // Feet 3 m in front of the wall, walking 6 m through it at 1.7 m body height.
    constrain_player(world, Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, -3.0))
}

fn active(custom: bool) -> Active {
    Active {
        custom,
        triangles: wall().into(),
        matrix: Mat4::IDENTITY,
        lo: Vec3::new(-10.0, 0.0, 0.0),
        hi: Vec3::new(10.0, 10.0, 0.0),
    }
}

#[test]
fn a_barrier_starts_enabled_and_enable_disable_switch_it_at_once() {
    let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3]), force_field(2)]);
    assert_eq!(world.barrier_enabled(ids[0]), Some(true));
    assert_eq!(world.force_field_enabled(ids[1]), Some(true));
    assert_eq!(world.barrier_enabled(ids[1]), None, "not a barrier field");
    act(&mut world, ids[0], "Disable");
    act(&mut world, ids[1], "Disable");
    assert_eq!(world.barrier_enabled(ids[0]), Some(false));
    assert_eq!(world.force_field_enabled(ids[1]), Some(false));
    act(&mut world, ids[0], "Enable");
    act(&mut world, ids[1], "Enable");
    assert_eq!(world.barrier_enabled(ids[0]), Some(true));
    assert_eq!(world.force_field_enabled(ids[1]), Some(true));
}

#[test]
fn an_enabled_barrier_stops_the_walker_and_a_disabled_one_does_not() {
    let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3])]);
    assert!(world.set_barrier_triangles(ids[0], wall()));
    let stopped = walk_into_the_wall(&world);
    assert!(
        stopped.z > 0.4 && stopped.z < 0.5,
        "stops one body radius short of the wall: {stopped:?}"
    );
    act(&mut world, ids[0], "Disable");
    assert_eq!(walk_into_the_wall(&world), Vec3::new(0.0, 0.0, -3.0));
    act(&mut world, ids[0], "Enable");
    assert!(walk_into_the_wall(&world).z > 0.4, "blocks again");
}

#[test]
fn the_remainder_of_a_blocked_move_slides_along_the_wall() {
    let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3])]);
    world.set_barrier_triangles(ids[0], wall());
    let end = constrain_player(&world, Vec3::new(0.0, 0.0, 3.0), Vec3::new(4.0, 0.0, -1.0));
    assert!(
        (end.x - 4.0).abs() < 0.2 && end.z > 0.4,
        "kept its sideways travel, not its depth: {end:?}"
    );
}

#[test]
fn a_barrier_beside_the_path_or_past_its_end_does_not_stop_the_walker() {
    let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3])]);
    world.set_barrier_triangles(ids[0], wall());
    // Past the wall's side (the wall ends at x = 10).
    let around = constrain_player(
        &world,
        Vec3::new(14.0, 0.0, 3.0),
        Vec3::new(14.0, 0.0, -3.0),
    );
    assert_eq!(around, Vec3::new(14.0, 0.0, -3.0));
    // Over its top (the wall is 10 m tall).
    let over = constrain_player(
        &world,
        Vec3::new(0.0, 12.0, 3.0),
        Vec3::new(0.0, 12.0, -3.0),
    );
    assert_eq!(over, Vec3::new(0.0, 12.0, -3.0));
}

#[test]
fn a_barrier_follows_its_entity_placement() {
    // The same wall, placed 100 m to the side: where it was, nothing stops the walker any more.
    let (mut world, ids) = spawn(&[barrier(1, false, [100.0, 0.0, 0.0])]);
    world.set_barrier_triangles(ids[0], wall());
    assert_eq!(walk_into_the_wall(&world), Vec3::new(0.0, 0.0, -3.0));
    let at_wall = constrain_player(
        &world,
        Vec3::new(100.0, 0.0, 3.0),
        Vec3::new(100.0, 0.0, -3.0),
    );
    assert!(at_wall.z > 0.4);
}

#[test]
fn who_is_stopped_follows_the_barrier_mode() {
    let plain = BarrierSet {
        items: vec![active(false)],
    };
    let custom = BarrierSet {
        items: vec![active(true)],
    };
    let from = Vec3::new(0.0, 0.0, 3.0);
    let to = Vec3::new(0.0, 0.0, -3.0);
    let blocked = |set: &BarrierSet, body: Body| set.constrain(from, to, &body).z > 0.0;
    let player = Body::walker(0.4, 1.7);
    assert!(blocked(&plain, player), "the player: plain barrier stops");
    assert!(!blocked(&custom, player), "the player: custom one does not");
    for (mode, plain_blocks, custom_blocks) in [
        (BarrierCollision::BlockedByBarrier, true, false),
        (BarrierCollision::PassThroughBarrier, false, false),
        (BarrierCollision::BlockedByCustomBarrier, true, true),
    ] {
        let body = Body::puppet(mode);
        assert_eq!(
            blocked(&plain, body),
            plain_blocks,
            "{mode:?} on a plain one"
        );
        assert_eq!(
            blocked(&custom, body),
            custom_blocks,
            "{mode:?} on a custom one"
        );
    }
}

#[test]
fn a_body_that_starts_inside_a_barrier_can_walk_out_of_it() {
    let set = BarrierSet {
        items: vec![active(false)],
    };
    let player = Body::walker(0.4, 1.7);
    // Standing in the wall (its plane passes through the capsule), stepping away from it.
    let out = set.constrain(Vec3::new(0.0, 0.0, 0.1), Vec3::new(0.0, 0.0, 1.0), &player);
    assert_eq!(out, Vec3::new(0.0, 0.0, 1.0));
}

#[test]
fn a_puppet_records_its_barrier_mode() {
    let puppet = Record {
        placement: Some(Transform::from_translation([0.0; 3])),
        ..Record::new(5, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(5))
    .member(
        "SPuppetEntity",
        "en_bcBarrierCollision",
        RecordValue::Int(1),
    );
    let (world, ids) = spawn(&[puppet]);
    assert_eq!(
        world.barrier_mode(ids[0]),
        BarrierCollision::PassThroughBarrier
    );
    assert_eq!(
        world.barrier_mode(EntityId::new(999, 0)),
        BarrierCollision::BlockedByBarrier,
        "unlisted: the default"
    );
}

/// Data-gated: the barrier models of the retail worlds are read from the world files (822 of the
/// 825 placed fields hold their model inside the world; the other 3 are external `.mdl` files),
/// and a real field really stops a walker and lets it through once disabled.
#[test]
fn the_retail_barrier_models_are_read_and_block() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut fields, mut with_triangles, mut force) = (0, 0, 0);
    let mut proved = false;
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        let (n, with) = world.barrier_counts();
        fields += n;
        with_triangles += with;
        force += world.force_field_count();
        if proved || with == 0 {
            continue;
        }
        // Walk straight at the first plain field that has triangles, along its first triangle's
        // normal, from 2 m in front of it to 2 m behind it.
        let ids: Vec<EntityId> = world
            .barriers
            .fields
            .iter()
            .filter(|(_, f)| !f.triangles.is_empty() && !f.custom)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let t = world.model.world_transform(id).unwrap();
            let matrix = matrix_of(&t);
            let tri = world.barriers.fields[&id].triangles[0];
            let p = matrix.transform_point3((tri[0] + tri[1] + tri[2]) / 3.0);
            let n = matrix
                .transform_vector3(tri[1] - tri[0])
                .cross(matrix.transform_vector3(tri[2] - tri[0]))
                .normalize_or_zero();
            if n == Vec3::ZERO {
                continue;
            }
            let from = p + n * 2.0 - Vec3::Y * 0.9;
            let to = p - n * 2.0 - Vec3::Y * 0.9;
            let stops =
                |world: &GameplayWorld| (constrain_player(world, from, to) - to).length() > 1.0;
            if stops(&world) {
                world.barrier_action(&[id], "Disable");
                assert!(!stops(&world), "disabled: nothing stops the walk");
                world.barrier_action(&[id], "Enable");
                assert!(stops(&world), "enabled again: stopped again");
                proved = true;
                break;
            }
        }
    }
    eprintln!(
        "T09-081: {fields} barrier fields, {with_triangles} with collision, {force} force fields"
    );
    assert!(fields > 700, "the campaign places 825 barrier fields");
    assert!(
        with_triangles * 100 >= fields * 95,
        "at least 95 % of the fields have a readable collision mesh ({with_triangles} of {fields})"
    );
    assert!(force >= 30, "38 force fields");
    assert!(proved, "some real field stopped a walker head on");
}

/// Data-gated (T09-093): the barrier fields whose model is an external `.mdl` get their collision
/// through the file system (`House_01_StairsBarrier.mdl` and two more), and block a walker.
#[test]
fn the_external_barrier_models_are_read_through_the_file_system() {
    use ss2_vfs::Vfs;
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let (mut external, mut resolved) = (0, 0);
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        // Only the worlds whose file table names the model (a header scan, not 58 spawns).
        let names_it = ss2_meta::Container::parse(&bytes).is_ok_and(|c| {
            c.files
                .iter()
                .any(|f| f.path.to_string().to_lowercase().contains("stairsbarrier"))
        });
        if !names_it {
            continue;
        }
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        external += world
            .barriers
            .fields
            .values()
            .filter(|f| f.external.is_some())
            .count();
        let got = world.resolve_barrier_models(&vfs);
        resolved += got;
        if got > 0 {
            let with = world
                .barriers
                .fields
                .values()
                .filter(|f| !f.triangles.is_empty())
                .count();
            assert!(with >= got);
            assert!(!world.barrier_set().is_empty(), "an enabled field blocks");
        }
    }
    eprintln!("T09-093: {external} external barrier models, {resolved} read");
    assert!(external >= 1, "a world places the stairs barrier");
    assert_eq!(resolved, external, "each one has collision");
}

fn chaser(id: u32, mode: Option<i64>) -> Record {
    let record = Record {
        placement: Some(Transform::from_translation([0.0, 0.0, 6.0])),
        ..Record::new(id, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(id.into()))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    // The field is the wall under test: a puppet that cannot get on walks off in a random
    // direction when it is blocked for a second (`crate::steer`), which is not the point here.
    .member(
        "SPuppetEntity",
        "en_bDisableDeblocking",
        RecordValue::Int(1),
    )
    .member("SPuppetEntity", "en_bDisableFeelers", RecordValue::Int(1));
    match mode {
        Some(m) => record.member(
            "SPuppetEntity",
            "en_bcBarrierCollision",
            RecordValue::Int(m),
        ),
        None => record,
    }
}

/// A puppet chasing the player is kept out by a wall of barrier field between them, unless its
/// barrier mode lets it pass or the field is disabled.
#[test]
fn a_barrier_keeps_a_chasing_puppet_out_unless_it_passes_through_or_is_disabled() {
    let physics = ss2_physics::query::QueryWorld::new();
    let profile = crate::ai::AiProfile::default();
    let player = [Vec3::new(0.0, 0.0, -4.0)];
    let chase = |mode: Option<i64>, disable: bool| {
        let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3]), chaser(2, mode)]);
        world.set_barrier_triangles(ids[0], wall());
        if disable {
            act(&mut world, ids[0], "Disable");
        }
        for _ in 0..600 {
            let _ = world.think_ai(&physics, &player, &profile, 1.0 / 60.0);
        }
        world.puppet(ids[1]).unwrap().position.z
    };
    let walls_in = chase(None, false);
    assert!(walls_in > 0.3, "stopped at the wall (z = 0): {walls_in}");
    assert!(chase(None, true) < -1.0, "disabled: it walks through");
    assert!(
        chase(Some(1), false) < -1.0,
        "pass through: it walks through"
    );
    assert!(
        chase(Some(2), false) > 0.3,
        "blocked by custom too: stopped"
    );
}

#[test]
fn a_face_touches_only_a_body_whose_middle_is_in_front_of_it() {
    let set = BarrierSet {
        items: vec![active(false)],
    };
    let body = Body::walker(0.4, 1.7);
    let (front, back) = (Vec3::new(0.0, 0.0, 3.0), Vec3::new(0.0, 0.0, -3.0));
    assert!(set.constrain(front, back, &body).z > 0.0);
    assert_eq!(set.constrain(back, front, &body), front);
    // Behind the plane but overlapping the face: neither way is stopped.
    let inside = Vec3::new(0.0, 0.0, -0.1);
    assert_eq!(set.constrain(inside, back, &body), back);
    assert_eq!(set.constrain(inside, front, &body), front);
}

#[test]
fn a_walker_stands_on_a_sloped_field_and_walks_up_it() {
    use ss2_physics::controller::{WalkConfig, WalkInput, Walker};
    use ss2_physics::query::QueryWorld;
    // A ramp up the x axis, facing up, and nothing else in the world.
    let corner = |x: f32, z: f32| Vec3::new(x, x * 0.4, z);
    let (a, b) = (corner(-5.0, -3.0), corner(-5.0, 3.0));
    let (c, d) = (corner(10.0, 3.0), corner(10.0, -3.0));
    let set = BarrierSet {
        items: vec![Active {
            custom: false,
            triangles: vec![[a, b, c], [a, c, d]].into(),
            matrix: Mat4::IDENTITY,
            lo: Vec3::new(-5.0, -2.0, -3.0),
            hi: Vec3::new(10.0, 4.0, 3.0),
        }],
    };
    let empty = QueryWorld::default();
    let world = set.around(&empty, Mover::Player);
    let config = WalkConfig::PROVISIONAL;
    let mut walker = Walker::new(Vec3::new(0.0, 0.5, 0.0));
    let gravity = Vec3::new(0.0, -20.0, 0.0);
    let mut input = WalkInput::default();
    for _ in 0..60 {
        walker.step(&world, &config, gravity, &input, 1.0 / 60.0);
    }
    assert!(walker.grounded, "{:?}", walker.position);
    // Yaw -90 degrees is +x, up the ramp.
    input.wish = ss2_core::math::Vec2::new(0.0, 1.0);
    input.yaw = -std::f32::consts::FRAC_PI_2;
    for _ in 0..30 {
        walker.step(&world, &config, gravity, &input, 1.0 / 60.0);
    }
    assert!(
        walker.grounded && walker.position.x > 1.0,
        "{:?}",
        walker.position
    );
    assert!(
        (walker.position.y - walker.position.x * 0.4).abs() < 0.2,
        "{:?}",
        walker.position
    );
}

#[test]
fn a_sloped_field_is_a_floor_to_those_it_stops() {
    // A ramp up the x axis: height x / 2 over x in 0..4, facing up.
    let (a, b, c) = (
        Vec3::new(0.0, 0.0, -2.0),
        Vec3::new(0.0, 0.0, 2.0),
        Vec3::new(4.0, 2.0, 0.0),
    );
    let set = BarrierSet {
        items: vec![Active {
            custom: false,
            triangles: vec![[a, b, c]].into(),
            matrix: Mat4::IDENTITY,
            lo: Vec3::new(0.0, 0.0, -2.0),
            hi: Vec3::new(4.0, 2.0, 2.0),
        }],
    };
    let puppet = Body::puppet(BarrierCollision::BlockedByBarrier);
    let at = Vec3::new(2.0, 0.0, 0.0);
    let height = set.floor_under(at, 1.5, &puppet).expect("on the ramp");
    assert!((height - 1.0).abs() < 1e-5, "{height}");
    assert_eq!(set.floor_under(at, 0.5, &puppet), None, "above the ceiling");
    let passes = Body::puppet(BarrierCollision::PassThroughBarrier);
    assert_eq!(set.floor_under(at, 1.5, &passes), None);
}

/// T09-870: a wide body walks up a ramp of a field and on over the flat field at its top, which its round side meets
/// long before its feet do.
#[test]
fn a_wide_body_walks_up_a_ramp_field_and_on_over_the_roof() {
    let quad = |(x0, y0): (f32, f32), (x1, y1): (f32, f32)| {
        let (a, b) = (Vec3::new(x0, y0, -60.0), Vec3::new(x0, y0, 60.0));
        let (c, d) = (Vec3::new(x1, y1, 60.0), Vec3::new(x1, y1, -60.0));
        [[a, b, c], [a, c, d]]
    };
    // Up from x 0 to 40, flat to 100, and a wall there.
    let faces = [
        quad((0.0, 0.0), (40.0, 13.0)),
        quad((40.0, 13.0), (100.0, 13.0)),
        quad((100.0, 13.0), (100.0, 80.0)),
    ];
    let set = BarrierSet {
        items: vec![Active {
            custom: false,
            triangles: faces.concat().into(),
            matrix: Mat4::IDENTITY,
            lo: Vec3::new(0.0, 0.0, -60.0),
            hi: Vec3::new(100.0, 80.0, 60.0),
        }],
    };
    let walk = |body: Body| {
        let mut at = Vec3::new(1.0, 1.0, 0.0);
        for _ in 0..2000 {
            let to = set.constrain(at, at + Vec3::X * 0.1, &body);
            let ceiling = at.y + crate::hull::RIDE + 0.1;
            at = Vec3::new(to.x, at.y, to.z);
            if let Some(top) = set.floor_under(at, ceiling, &body) {
                at.y = at.y.max(top);
            }
        }
        at
    };
    let body = Body::puppet_sized(BarrierCollision::BlockedByBarrier, 24.7, 24.9);
    let there = walk(body.walking());
    assert!((there.y - 13.0).abs() < 0.1, "on the roof: {there}");
    assert!(there.x > 60.0, "over it: {there}");
    assert!(there.x < 100.0 - 24.0, "up to the wall: {there}");
    let held = walk(body);
    assert!(
        held.x < 60.0,
        "taken for walls the same faces hold it: {held}"
    );
}

/// T09-251: a thrown puppet meets the fields that stop it on its feet.
#[test]
fn a_barrier_stops_a_thrown_puppet_unless_it_passes_through() {
    let physics = crate::entities::corpse_fall::tests::floor();
    let thrown = |mode: Option<i64>| {
        let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3]), chaser(2, mode)]);
        world.set_barrier_triangles(ids[0], wall());
        world.launch_puppet(ids[1], Vec3::new(0.0, 9.0, -18.0), false);
        for _ in 0..90 {
            world.step_flights(&physics, 1.0 / 60.0);
        }
        world.puppet(ids[1]).unwrap().position.z
    };
    let stopped = thrown(None);
    assert!(stopped > 0.3, "thrown back by the wall (z = 0): {stopped}");
    let through = thrown(Some(1));
    assert!(through < -1.0, "through it: {through}");
}

/// T09-381: a body stays on the side of the barrier it died on, whoever it was.
#[test]
fn a_barrier_stops_a_thrown_corpse() {
    let physics = crate::entities::corpse_fall::tests::floor();
    let lies = |mode: Option<i64>, disable: bool| {
        let (mut world, ids) = spawn(&[barrier(1, false, [0.0; 3]), chaser(2, mode)]);
        world.set_barrier_triangles(ids[0], wall());
        if disable {
            act(&mut world, ids[0], "Disable");
        }
        let puppet = world.puppet_mut(ids[1]).unwrap();
        puppet.position.z = 2.0;
        puppet.receive_damage(DamageHit {
            impulse: Some(Vec3::new(0.0, 500.0, -2_000.0)),
            amount: 1_000.0,
            damage_type: DamageType::Explosion,
            dealer: crate::play::PLAYER_TARGET,
            direction: Vec3::NEG_Z,
            point: Vec3::ZERO,
        });
        world.sync_deaths();
        for _ in 0..240 {
            world.step_corpses(&physics, 1.0 / 60.0);
        }
        world.corpses[0].position.z
    };
    let through = lies(None, true);
    assert!(through < -1.0, "no wall: {through}");
    for mode in [None, Some(1), Some(2)] {
        let stopped = lies(mode, false);
        assert!(stopped > 0.3, "at the wall (z = 0), {mode:?}: {stopped}");
    }
}

/// T09-346: the original's category table. A plain barrier is met by `character`, `player` and
/// `character_blocked_by_custom_barrier` (which were copies of `character` after that pair was
/// set) and not by `character_through_barrier` (copied before it); a custom barrier only by
/// `character_blocked_by_custom_barrier`.
#[test]
fn the_category_table_pairs_the_fields_with_the_characters() {
    use FieldCategory::{Barrier, CustomBarrier};
    use HullCategory::*;
    for (hull, plain, custom) in [
        (Character, true, false),
        (Player, true, false),
        (CharacterThroughBarrier, false, false),
        (CharacterBlockedByCustomBarrier, true, true),
        (Corpse, true, false),
    ] {
        assert_eq!(hull.meets(Barrier), plain, "{hull:?} against a barrier");
        assert_eq!(
            hull.meets(CustomBarrier),
            custom,
            "{hull:?} against a custom barrier"
        );
    }
    // The movers' categories follow the puppets' modes and the player's own.
    assert_eq!(Mover::Player.category(), Player);
    assert_eq!(
        Mover::Puppet(BarrierCollision::PassThroughBarrier).category(),
        CharacterThroughBarrier
    );
    assert_eq!(
        Mover::Puppet(BarrierCollision::BlockedByCustomBarrier).category(),
        CharacterBlockedByCustomBarrier
    );
    assert_eq!(
        Mover::Puppet(BarrierCollision::default()).category(),
        Character
    );
}
