//! T08-146: every projectile class of the install has a finite, positive `bp_fLifeTime`, so that the one end a flying projectile
//! always has, its age reaching its lifetime (`ProjectileWorld::step_one`), does come. Data-gated: it reads the projectile
//! parameter files only (about a hundred), no level, and skips cleanly without `SS2_DATA_DIR`.

use ss2_game::projectile_data::load_projectile_class;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

const ROOT: &str = "Content/SeriousSam2/Databases/GenericProjectiles";

/// Every `.ep` file below `dir`, sorted.
fn files(vfs: &dyn Vfs, dir: &VfsPath, out: &mut Vec<VfsPath>) {
    for entry in vfs.list(dir).unwrap_or_default() {
        let Ok(path) = dir.join(&entry.name) else {
            continue;
        };
        match entry.kind {
            EntryKind::Dir => files(vfs, &path, out),
            EntryKind::File if entry.name.ends_with(".ep") => out.push(path),
            EntryKind::File => {}
        }
    }
}

/// The longest a shot may live, seconds: the data's largest is 15 (`docs/re/projectile-classes.md`).
const LONGEST: f32 = 60.0;

#[test]
fn every_projectile_class_has_a_finite_positive_lifetime() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the install mounts");
    let mut paths = Vec::new();
    files(&vfs, &VfsPath::new(ROOT).unwrap(), &mut paths);
    assert!(!paths.is_empty(), "no projectile files under {ROOT}");
    let (mut loaded, mut unreadable) = (0, Vec::new());
    let (mut shortest, mut longest) = (f32::INFINITY, 0.0f32);
    let mut bad = Vec::new();
    for path in &paths {
        // A file that is not a projectile's (a base, a table) has no life time: it does not load, and is not counted.
        let Ok(class) = load_projectile_class(&vfs, path) else {
            unreadable.push(path.as_str().to_string());
            continue;
        };
        loaded += 1;
        shortest = shortest.min(class.life_time);
        longest = longest.max(class.life_time);
        if !(class.life_time.is_finite() && class.life_time > 0.0 && class.life_time <= LONGEST) {
            bad.push(format!("{}: {}", path.as_str(), class.life_time));
        }
    }
    println!(
        "projectile lifetimes: files={} loaded={loaded} unreadable={} shortest={shortest} longest={longest}",
        paths.len(),
        unreadable.len()
    );
    assert!(loaded > 50, "only {loaded} classes loaded");
    assert!(bad.is_empty(), "classes with no usable lifetime: {bad:?}");
}
