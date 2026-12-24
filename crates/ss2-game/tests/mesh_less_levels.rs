//! Data-gated (skips without `SS2_DATA_DIR`): which retail worlds have no usable navigation mesh,
//! and what they place or spawn (roadmap T07-054). The original plans no path in such
//! a world (`CanUseNavigation` wants at least one node), so no mesh is generated for them. Run
//! with `--nocapture` for the table.

use std::collections::{BTreeMap, BTreeSet};

use ss2_vfs::{EntryKind, Vfs, VfsPath};
use ss2_world::nav::NavGraph;

/// Every `.wld` of the install, one per distinct content.
fn worlds(vfs: &dyn Vfs) -> Vec<(String, Vec<u8>)> {
    let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
    let mut stack = vec![VfsPath::root()];
    while let Some(dir) = stack.pop() {
        for entry in vfs.list(&dir).unwrap() {
            let path = dir.join(&entry.name).unwrap();
            if entry.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("wld") {
                let bytes = vfs.read(&path).unwrap();
                if seen.insert(bytes.clone()) {
                    out.push((path.as_str().to_owned(), bytes));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn worlds_without_a_navigation_mesh_and_their_puppets() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let worlds = worlds(&vfs);
    let mut without = 0;
    for (path, bytes) in &worlds {
        let graph = NavGraph::from_wld_bytes(bytes).unwrap();
        if graph.is_some_and(|g| g.node_count() > 0) {
            continue;
        }
        without += 1;
        let records = ss2_sim::wld_records::world_records(bytes).unwrap();
        let mut puppets: BTreeMap<&str, usize> = BTreeMap::new();
        for r in &records {
            if r.members.iter().any(|m| m.owner == "SPuppetEntity") {
                *puppets.entry(r.class.as_str()).or_default() += 1;
            }
        }
        let spawners = records
            .iter()
            .filter(|r| r.class == "SSpawnerEntity")
            .count();
        println!("{path}: spawners {spawners}, puppets {puppets:?}");
        assert!(
            path.contains("/multiplayer/"),
            "{path}: no mesh outside deathmatch"
        );
        assert!(
            puppets.keys().all(|c| *c == "SAircraftCharacterEntity"),
            "{path}: a ground puppet in a world with no mesh: {puppets:?}"
        );
    }
    println!("{without} of {} worlds have no usable mesh", worlds.len());
    assert_eq!((without, worlds.len()), (11, 59));
}
