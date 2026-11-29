//! Data-gated test of `NavGraph` on a real level's authored navigation mesh (roadmap T07-051;
//! skip without `SS2_DATA_DIR`).

use ss2_format_wld::World;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::nav::NavGraph;

/// `1_3_Village`'s own nav mesh (`wld-navigation.md`'s test vector, already read by T07-050's own
/// data-gated test): 791 nodes, 3,328 links. This test builds a [`NavGraph`] from it and finds a
/// path between the centres of two real nodes, proving the graph (not just the reader) works on
/// real data — not just a hand-built fixture.
#[test]
fn the_village_nav_mesh_loads_and_finds_a_path() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path =
        VfsPath::new("Content/SeriousSam2/Levels/01_MDigBo/1_3_Village/1_3_Village.wld").unwrap();
    let world = World::from_bytes(&vfs.read(&path).unwrap()).unwrap();
    let mesh = world.nav_mesh.expect("1_3_village has a nav mesh");
    assert_eq!(mesh.nodes.len(), 791);
    let link_count: usize = mesh.nodes.iter().map(|n| n.links.len()).sum();
    assert_eq!(link_count, 3_328);
    let start = mesh.nodes[0].center();
    // A few candidate end nodes spread through the list, so the test does not depend on exactly
    // which pair of real nodes happens to be connected (a level's mesh need not be one single
    // connected component, e.g. a cut-off area).
    let candidates = [790usize, 400, 100, 1];
    let mut found = None;
    let graph = NavGraph::new(mesh.clone());
    for &i in &candidates {
        let end = mesh.nodes[i].center();
        if let Some(path) = graph.find_path(start, end) {
            found = Some((i, path));
            break;
        }
    }
    let (i, path) = found.unwrap_or_else(|| {
        panic!("node 0 reaches none of {candidates:?} of 1_3_village's own 791 nodes")
    });
    assert_eq!(path.first(), Some(&start));
    assert_eq!(path.last(), Some(&mesh.nodes[i].center()));
    assert!(path.len() >= 2, "{path:?}");
}
