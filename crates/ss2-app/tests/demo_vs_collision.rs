//! Data-gated (skips without `SS2_DATA_DIR`): the original's own characters against our static
//! collision (roadmap T09-135).
//!
//! The four shipped demos record where the original's players and puppets stood and walked. If our
//! static collision held things the original's characters pass through, their recorded paths would
//! cross it. They do not: of about 75,000 path segments (a thin body at the character's height,
//! swept from one sample to the next) 12 cross our static solids, all in `Demo_0001` (the ones
//! inspected, at one house). So the collision is the original's, and a navigation route that crosses it (the
//! authored meshes cross it at about one link in six, `ss2-game`'s `mesh_vs_collision` test) is a
//! fault of the mesh, not of the collision: the original's own puppets are stopped there too.

use ss2_core::math::Vec3;
use ss2_format_dem::Demo;
use ss2_format_dem::timeline::{Role, Timeline};
use ss2_game::hull::Hull;
use ss2_physics::query::{QueryFilter, Shape, SpatialQuery};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

/// The step-up height of the puppets' records (Kleer's, `ss2_game::navigation::DEFAULT_STEP_UP`).
const PUPPET_STEP: f32 = 2.0;
/// The player's walker (`ss2_physics::controller::WalkConfig`): capsule radius, height, step.
const PLAYER: (f32, f32, f32) = (0.4, 1.8, 0.5);

fn hull_of(vfs: &dyn Vfs, params: Option<&str>) -> Hull {
    params
        .and_then(|params| {
            let model = ss2_game::model_clips::puppet_model_path(vfs, params)?;
            let bytes = vfs.read(&VfsPath::new(&model).ok()?).ok()?;
            Hull::from_model(&bytes, &|file| vfs.read(&VfsPath::new(file).ok()?).ok())
        })
        .unwrap_or(Hull::STAND_IN)
}

#[test]
fn the_originals_characters_do_not_cross_our_static_collision() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let filter = QueryFilter {
        dynamics: false,
        ..QueryFilter::default()
    };
    let (mut segments, mut crossings) = (0_usize, 0_usize);
    for demo_name in ["Demo_0001", "Demo_0002", "Demo_0003", "Demo_0006"] {
        let path = dir
            .join("Content/SeriousSam2/Demos")
            .join(format!("{demo_name}.dem"));
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let demo = Demo::from_bytes(&bytes).unwrap();
        let timeline = Timeline::build(&demo);
        let wld = VfsPath::new(demo.world().unwrap()).unwrap();
        let options = LoadOptions {
            max_texture_size: 4,
            ..LoadOptions::default()
        };
        let scene = load_level(&vfs, &wld, &options, &mut |_| {}).unwrap();
        let physics = build_static(&scene).unwrap();
        let (mut demo_segments, mut demo_crossings) = (0_usize, 0_usize);
        for record in timeline.puppets().chain(timeline.player()) {
            let (hull, step) = if record.role() == Role::Player {
                (
                    Hull {
                        radius: PLAYER.0,
                        bottom: 0.0,
                        top: PLAYER.1,
                        reach: PLAYER.0,
                    },
                    PLAYER.2,
                )
            } else {
                (hull_of(&vfs, record.params.as_deref()), PUPPET_STEP)
            };
            for pair in record.track.windows(2) {
                let (from, to) = (Vec3::from(pair[0].1), Vec3::from(pair[1].1));
                let step_across = Vec3::new(to.x - from.x, 0.0, to.z - from.z);
                // Samples a long gap apart (a delete, a teleport) are not a walk.
                if pair[1].0 - pair[0].0 > 3_000_000_000
                    || !(0.05..=3.0).contains(&step_across.length())
                {
                    continue;
                }
                demo_segments += 1;
                let (centre, half_height, _) = hull.probe(from, step, f32::MAX);
                let hit = physics.shapecast(
                    &Shape::Capsule {
                        half_height,
                        radius: 0.05,
                    },
                    centre,
                    step_across,
                    &filter,
                );
                demo_crossings += usize::from(
                    matches!(hit, Ok(Some(h)) if h.normal.y.abs() < 0.9 && !h.started_overlapping),
                );
            }
        }
        eprintln!(
            "{demo_name}: {demo_segments} path segments, {demo_crossings} cross our static collision"
        );
        segments += demo_segments;
        crossings += demo_crossings;
    }
    eprintln!(
        "{segments} path segments of the original's characters, {crossings} cross our static collision"
    );
    assert!(segments > 40_000, "{segments} path segments");
    assert!(
        crossings * 1000 < segments,
        "{crossings} of {segments} path segments of the original's characters cross our static collision"
    );
}
