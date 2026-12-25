use ss2_vfs::VfsPath;

use super::*;

#[test]
fn no_params_path_is_zero() {
    let vfs = ss2_vfs::MemoryVfs::new();
    assert_eq!(resolve_one(&vfs, None), 0);
}

#[test]
fn an_unparsable_path_is_zero() {
    let vfs = ss2_vfs::MemoryVfs::new();
    assert_eq!(resolve_one(&vfs, Some("not a valid vfs path \0")), 0);
}

#[test]
fn a_path_that_does_not_exist_is_zero() {
    let vfs = ss2_vfs::MemoryVfs::new();
    assert_eq!(resolve_one(&vfs, Some("Content/nothing/here.ep")), 0);
}

#[test]
fn bytes_that_do_not_decode_as_a_ep_file_are_zero() {
    let mut vfs = ss2_vfs::MemoryVfs::new();
    vfs.insert("Content/bad.ep", b"not an .ep file at all".to_vec())
        .unwrap();
    assert_eq!(resolve_one(&vfs, Some("Content/bad.ep")), 0);
}

// ---- Data-gated: real `.ep` files of the retail install (skips without SS2_DATA_DIR) ----------

/// Finds the first `.ep` file under `Content/SeriousSam2/Databases/Puppets` whose file stem
/// equals `stem`, ignoring case (mirrors `crate::enemy_attacks_tests`'s own helper: the install's
/// own casing is not assumed).
fn find_ep_by_stem(vfs: &dyn Vfs, stem: &str) -> VfsPath {
    use ss2_vfs::EntryKind;
    let mut stack = vec![VfsPath::new("Content/SeriousSam2/Databases/Puppets").unwrap()];
    while let Some(dir) = stack.pop() {
        for entry in vfs.list(&dir).unwrap() {
            let path = dir.join(&entry.name).unwrap();
            if entry.kind == EntryKind::Dir {
                stack.push(path);
                continue;
            }
            if path.extension() == Some("ep")
                && path
                    .as_str()
                    .rsplit('/')
                    .next()
                    .and_then(|f| f.strip_suffix(".ep").or_else(|| f.strip_suffix(".EP")))
                    .is_some_and(|f| f.eq_ignore_ascii_case(stem))
            {
                return path;
            }
        }
    }
    panic!("no {stem}.ep found under Databases/Puppets");
}

/// `docs/re/puppet-stats.md`'s own generated table (`tools/re/puppet_stats.py` over the full
/// retail install): `kleer.ep` 100, `albino.ep` 500, `scifi_grunt.ep` 10 — the same three
/// worked-example puppets `crate::enemy_attacks_tests` already uses for their attack numbers.
#[test]
fn real_puppet_files_resolve_their_own_documented_score() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    let kleer_path = find_ep_by_stem(&vfs, "kleer");
    assert_eq!(resolve_one(&vfs, Some(kleer_path.as_str())), 100);

    let albino_path = find_ep_by_stem(&vfs, "albino");
    assert_eq!(resolve_one(&vfs, Some(albino_path.as_str())), 500);
    // His own head takes three quarters of a sniper bullet; the Kleer takes it whole.
    assert_eq!(
        resolve_sniper_multiplier(&vfs, Some(albino_path.as_str())),
        0.75
    );
    assert_eq!(
        resolve_sniper_multiplier(&vfs, Some(kleer_path.as_str())),
        1.0
    );

    let grunt_path = find_ep_by_stem(&vfs, "scifi_grunt");
    assert_eq!(resolve_one(&vfs, Some(grunt_path.as_str())), 10);
}

#[test]
fn the_same_file_resolves_the_same_score_every_time() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let path = find_ep_by_stem(&vfs, "kleer");
    let a = resolve_one(&vfs, Some(path.as_str()));
    let b = resolve_one(&vfs, Some(path.as_str()));
    assert_eq!(a, b);
}
