//! Data-gated (skips without `SS2_DATA_DIR`): the departure of T09-304 on the real `1_5` mesh.
//! Every small island of the mesh (a part not linked to the biggest one) gets a stand-in puppet
//! with an allowed fall of 8 m and a foe on the big part; the navigator is asked for its plan and
//! the test counts the islands that give a drop (the puppet then walks at it) against those that
//! keep the original's stand. Run with `--nocapture` for the table.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_game::navigation::{NavCommand, NavInput, Navigator, StepLimits};
use ss2_sim::model::Transform;
use ss2_sim::record::{Record, RecordValue};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

/// A puppet of the foe's side with a fall of 8 m that senses through walls (as in
/// `navigation_levels.rs`: the foe is a point it is told about).
fn puppet_record(at: Vec3) -> Record {
    Record {
        placement: Some(Transform::from_translation(at.to_array())),
        ..Record::new(1, "SLeggedCharacterEntity")
    }
    .member("CEntity", "1", RecordValue::Int(1))
    .member("SPuppetEntity", "en_slHealth", RecordValue::Int(100))
    .member("SPuppetEntity", "en_slHealthMax", RecordValue::Int(100))
    .member("SPuppetEntity", "en_baAlignment", RecordValue::Int(1))
    .member("SPuppetEntity", "1300", RecordValue::Int(8))
    .member(
        "SPuppetEntity",
        "en_fCustomFallHeightAllowed",
        RecordValue::Float(8.0),
    )
}

#[test]
fn the_small_islands_of_the_city_suburbs_mesh_give_a_drop() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("1_5_city_suburbs"))
        .expect("the level exists");
    let bytes = vfs.read(&level.wld).unwrap();
    let graph = NavGraph::from_wld_bytes(&bytes).unwrap().expect("a mesh");
    let nodes = &graph.mesh().nodes;
    // The parts of the mesh over its links, whatever their steps.
    let mut part = vec![usize::MAX; nodes.len()];
    let mut sizes = Vec::new();
    for start in 0..nodes.len() {
        if part[start] != usize::MAX {
            continue;
        }
        let id = sizes.len();
        let mut stack = vec![start];
        part[start] = id;
        let mut count = 0;
        while let Some(n) = stack.pop() {
            count += 1;
            for link in &nodes[n].links {
                let t = link.target as usize;
                if part[t] == usize::MAX {
                    part[t] = id;
                    stack.push(t);
                }
            }
        }
        sizes.push(count);
    }
    let big = (0..sizes.len()).max_by_key(|&p| sizes[p]).unwrap();
    let (mut dropped, mut stood) = (0, 0);
    let mut walked = Vec::new();
    for (p, &size) in sizes.iter().enumerate() {
        if p == big {
            continue;
        }
        let first = part.iter().position(|&q| q == p).unwrap();
        let (cx, cz) = nodes[first].center_xz();
        let from = Vec3::new(cx, nodes[first].height_at(cx, cz), cz);
        // The nearest node of the big part is where the foe stands.
        let foe_node = (0..nodes.len())
            .filter(|&n| part[n] == big)
            .min_by(|&a, &b| {
                let d = |n: usize| {
                    let (x, z) = nodes[n].center_xz();
                    (x - cx).powi(2) + (z - cz).powi(2)
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap();
        let (fx, fz) = nodes[foe_node].center_xz();
        let foe = Vec3::new(fx, nodes[foe_node].height_at(fx, fz), fz);
        let mut nav = Navigator::default();
        let mut command = NavCommand::Mover;
        for tick in 0..3 {
            let out = nav.drive(&NavInput {
                graph: &graph,
                position: from,
                destination: foe,
                last_seen: foe,
                now: tick as f32 * 0.02,
                limits: StepLimits::default(),
                eligible: true,
                plan_granted: true,
                fall: 8.0,
                key: 1,
                period: None,
            });
            command = out.command;
        }
        let drop = matches!(command, NavCommand::Goto(_));
        if drop {
            walked.push((size, from, foe));
        }
        println!(
            "island of {size} nodes at ({:.0}, {:.1}, {:.0}): {}",
            from.x,
            from.y,
            from.z,
            if drop { "drops" } else { "stands" }
        );
        if drop {
            dropped += 1;
        } else {
            stood += 1;
        }
    }
    println!("{dropped} islands give a drop, {stood} keep the stand");
    assert!(dropped > stood);

    // The same puppets on the level's own collision: how many get off the island in 20 s.
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let profile = AiProfile::default();
    let mut down = 0;
    for &(size, from, foe) in &walked {
        let mut world = GameplayWorld::new();
        world.set_nav_graph(Some(graph.clone()));
        let report = world.spawn_records(&[puppet_record(from)]);
        let id = report.entities[0].1.unwrap();
        world.puppet_mut(id).unwrap().position = from;
        let foes = [foe];
        let mut off_at = None;
        for tick in 0..1200 {
            world.think_ai(&physics, &foes, &profile, 1.0 / 60.0);
            let position = world.puppet(id).unwrap().position;
            if off_at.is_none() && position.y < from.y - 1.5 {
                off_at = Some(tick as f32 / 60.0);
            }
        }
        let puppet = world.puppet(id).unwrap();
        println!(
            "island of {size} at ({:.0}, {:.1}, {:.0}): off after {off_at:?} s, ends at {:?}, {} failures",
            from.x,
            from.y,
            from.z,
            puppet.position,
            puppet.nav.failures()
        );
        down += usize::from(off_at.is_some());
        // The 12-node roof of chapter 5 (spawners `SP_Fido08`, `SP_ZombieAgent_08`).
        if size == 12 {
            assert!(off_at.is_some(), "the roof puppet stayed on its roof");
        }
    }
    println!("{down} of {} puppets came down", walked.len());
}
