//! Data-gated (skips without `SS2_DATA_DIR`): T09-673 on the real `6_4_alliance_headquarters` mesh.
//!
//! The spiral ramp at x -147 to -145, z -125 to -124 has a floor slab 1.9 m over it, and the mesh
//! links the ramp's nodes to the slab's across a flat edge (a rise of 1.92 m, inside the 2 m
//! step-up). A puppet with the navigation mover and the level's real collision is put on the ramp
//! with its foe on the slab's floor and walks for twenty seconds. Without the stand-in of
//! `ss2_game::navigation` it walked into that link, "reached" its waypoint under the slab, and
//! then planned the same link again and again (100 plans and 24 failures in the first minute,
//! standing at the link all the time); with it, the crossing is remembered and the puppet goes
//! elsewhere.

use ss2_core::math::Vec3;
use ss2_game::ground::{DEFAULT_GRAVITY, Ground, GroundEnv, Limits};
use ss2_game::navigation::{NavCommand, NavInput, Navigator, StepLimits};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};
use ss2_world::nav::NavGraph;

const DT: f32 = 1.0 / 30.0;
/// A walking pace, metres per second.
const SPEED: f32 = 4.0;
/// The ramp node the puppet starts on, and the slab node (the foe's floor).
const RAMP_NODE: usize = 1887;
const SLAB_NODE: usize = 205;
/// Where the false link crosses (the mesh's link point).
const LINK: (f32, f32) = (-146.5, -125.0);

#[test]
fn a_puppet_on_the_spiral_ramp_does_not_wedge_at_the_link_to_the_slab_over_it() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("6_4_alliance_headquarters"))
        .expect("the level exists");
    let bytes = vfs.read(&level.wld).unwrap();
    let graph = NavGraph::from_wld_bytes(&bytes).unwrap().expect("a mesh");
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene = load_level(&vfs, &level.wld, &options, &mut |_| {}).unwrap();
    let physics = build_static(&scene).unwrap();
    let env = GroundEnv {
        physics: &physics,
        nav: Some(&graph),
        gravity: DEFAULT_GRAVITY,
        platforms: false,
        doors: &[],
        owned: &[],
    };
    let limits = Limits::default();
    let nodes = &graph.mesh().nodes;
    let (start, foe) = (nodes[RAMP_NODE].center(), nodes[SLAB_NODE].center());
    // The mesh has the link the report is about: a ramp node and a slab node over it, linked with
    // a rise inside the puppet's step-up and no way to climb it.
    let passable = nodes
        .iter()
        .filter(|n| n.x >= -147 && n.x <= -146 && n.z >= -126 && n.z <= -125)
        .flat_map(|n| {
            n.links.iter().map(move |l| {
                let t = &nodes[l.target as usize];
                t.height_at(l.point.x, l.point.z) - l.height
            })
        })
        .any(|rise| rise > 1.5 && rise <= StepLimits::default().up);
    assert!(passable, "the mesh has no link of that rise");

    let mut at = start;
    let mut ground = Ground::default();
    for _ in 0..30 {
        at = ground.resolve(&env, &limits, at, at, DT);
    }
    let mut nav = Navigator::default();
    let mut near_link = 0;
    let ticks = 20 * 30;
    for tick in 0..ticks {
        let out = nav.drive(&NavInput {
            graph: &graph,
            position: at,
            destination: foe,
            last_seen: foe,
            now: tick as f32 * DT,
            limits: StepLimits::default(),
            eligible: true,
            plan_granted: true,
            fall: 8.0,
            key: 7,
            period: None,
        });
        let goal = match out.command {
            NavCommand::Goto(g) => g,
            NavCommand::Mover => foe,
            NavCommand::Stand => at,
        };
        let d = Vec3::new(goal.x - at.x, 0.0, goal.z - at.z);
        let l = d.length();
        let to = if l > 1e-4 {
            at + d / l * (SPEED * DT).min(l)
        } else {
            at
        };
        at = ground.resolve(&env, &limits, at, to, DT);
        if (at.x - LINK.0).hypot(at.z - LINK.1) < 1.0 {
            near_link += 1;
        }
    }
    eprintln!(
        "ended at {at:?}; plans {}, failures {}, crossings remembered {}, ticks within 1 m of the link {near_link}",
        nav.plans(),
        nav.failures(),
        nav.false_links()
    );
    assert!(nav.false_links() >= 1, "the crossing was remembered");
    assert!(
        near_link < 6 * 30,
        "the puppet spent {near_link} ticks at the link"
    );
    assert!(nav.failures() <= 3, "{} failed plans", nav.failures());
}
