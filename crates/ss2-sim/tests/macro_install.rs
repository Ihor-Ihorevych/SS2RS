//! Data-gated (skips without `SS2_DATA_DIR`): read the macro tree of every world and every `.mac`
//! file named by a macro entity of the retail install (`ss2_sim::wld_macro`, roadmap T09-070) and
//! report how many programs parse fully. Run with `--nocapture` to see the counts.

use std::collections::{BTreeMap, BTreeSet};

use ss2_sim::wld_macro::{ProgramRef, macro_program_file, macro_world};
use ss2_vfs::{EntryKind, Vfs, VfsPath};

fn worlds(vfs: &dyn Vfs, dir: &VfsPath, out: &mut Vec<VfsPath>) {
    let Ok(mut entries) = vfs.list(dir) else {
        return;
    };
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for e in entries {
        let Ok(path) = dir.join(&e.name) else {
            continue;
        };
        match e.kind {
            EntryKind::Dir => worlds(vfs, &path, out),
            EntryKind::File if e.name.to_ascii_lowercase().ends_with(".wld") => out.push(path),
            EntryKind::File => {}
        }
    }
}

#[test]
fn every_macro_program_of_the_install_parses() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut paths = Vec::new();
    worlds(&vfs, &VfsPath::new("Content").unwrap(), &mut paths);
    assert!(!paths.is_empty(), "the install has worlds");

    let (mut world_count, mut entities, mut embedded_ok, mut embedded) = (0, 0, 0, 0);
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let mut mac_files: BTreeSet<String> = BTreeSet::new();
    let mut functions = 0usize;
    for path in &paths {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(world) = macro_world(&bytes) else {
            continue;
        };
        world_count += 1;
        entities += world.entities.len();
        for e in &world.entities {
            if let ProgramRef::File(f) = &e.program {
                mac_files.insert(f.clone());
            }
        }
        for program in world.programs.values() {
            embedded += 1;
            match program {
                Ok(p) => {
                    embedded_ok += 1;
                    functions += p.functions.len();
                }
                Err(e) => *errors.entry(e.0.clone()).or_insert(0) += 1,
            }
        }
    }
    let mut mac_ok = 0;
    for f in &mac_files {
        let parsed = VfsPath::new(f)
            .ok()
            .and_then(|p| vfs.read(&p).ok())
            .map(|b| macro_program_file(&b));
        match parsed {
            Some(Ok(p)) => {
                mac_ok += 1;
                functions += p.functions.len();
            }
            Some(Err(e)) => *errors.entry(format!("{f}: {}", e.0)).or_insert(0) += 1,
            None => *errors.entry(format!("{f}: unreadable")).or_insert(0) += 1,
        }
    }
    eprintln!(
        "T09-070 macro tree reader: {world_count} worlds read, {entities} macro entities; \
         embedded programs parsed fully {embedded_ok}/{embedded}; .mac files {mac_ok}/{}; \
         {functions} functions; errors: {errors:#?}",
        mac_files.len()
    );
    assert!(entities > 0, "the install has macro entities");
    assert_eq!(
        embedded_ok, embedded,
        "every embedded program parses: {errors:#?}"
    );
    assert_eq!(
        mac_ok,
        mac_files.len(),
        "every .mac program parses: {errors:#?}"
    );
}
