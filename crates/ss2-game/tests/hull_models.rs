//! Data-gated (skips without `SS2_DATA_DIR`): the hulls of the retail puppets (roadmap T09-130).
//!
//! Every enemy parameter file's model is read for the default mechanism's primitive hull
//! (`ss2_game::hull::Hull::from_model_bytes`), with the jump that sets what it climbs (T09-134).
//! Run with `--nocapture` for the table.

use ss2_game::hull::Hull;
use ss2_vfs::{Vfs, VfsPath};

fn eps(vfs: &dyn Vfs, dir: &str, out: &mut Vec<String>) {
    let Ok(entries) = vfs.list(&VfsPath::new(dir).unwrap()) else {
        return;
    };
    for entry in entries {
        let path = format!("{dir}/{}", entry.name);
        if entry.name.to_ascii_lowercase().ends_with(".ep") {
            out.push(path);
        } else if !entry.name.contains('.') {
            eps(vfs, &path, out);
        }
    }
}

#[test]
fn every_enemy_model_has_a_readable_default_hull() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut files = Vec::new();
    eps(
        &vfs,
        "Content/SeriousSam2/Databases/Puppets/Enemies",
        &mut files,
    );
    assert!(files.len() > 40, "{} enemy parameter files", files.len());
    let (mut read, mut none) = (0, Vec::new());
    let (mut smallest, mut largest) = (f32::MAX, 0.0_f32);
    for path in &files {
        let hull = ss2_game::model_clips::puppet_model_path(&vfs, path)
            .and_then(|model| vfs.read(&VfsPath::new(&model).ok()?).ok())
            .and_then(|bytes| {
                Hull::from_model(&bytes, &|file| vfs.read(&VfsPath::new(file).ok()?).ok())
            });
        match hull {
            Some(h) => {
                read += 1;
                smallest = smallest.min(h.radius);
                largest = largest.max(h.radius);
                let motion = ss2_game::motion::Motion::read(&vfs, path);
                eprintln!(
                    "{path}: radius {:.2} reach {:.2} bottom {:.2} top {:.2}; jump {:?} m/s, slope {:?}, stretch {:?}",
                    h.radius,
                    h.reach,
                    h.bottom,
                    h.top,
                    motion.map(|m| m.jump_speed),
                    motion.map(|m| m.jump_slope),
                    ss2_game::puppet_body::PuppetBody::read(&vfs, path).map(|b| b.stretch)
                );
                assert!(h.reach >= h.radius, "{path}: {h:?}");
                assert!(h.radius > 0.05 && h.radius < 20.0, "{path}: {h:?}");
                assert!(h.top > h.bottom, "{path}: {h:?}");
            }
            None => none.push(path.clone()),
        }
    }
    eprintln!(
        "{read} of {} enemy files have a hull (radius {smallest:.2} to {largest:.2} m); without: {none:?}",
        files.len()
    );
    // T09-134: the tank models' older layouts (a pointer after the template list, a shape
    // template with four members) are read too.
    assert_eq!(read, files.len(), "without a hull: {none:?}");
}
