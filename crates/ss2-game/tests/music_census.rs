//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T06-005 — the campaign's music references and what its scripts do to the music.
//!
//! * `the_campaigns_music_references`: every world's four music records (relaxing, tense, fight, war), whether each file exists in the
//!   install, and the script calls `SetMusic`, `ForceMusic` and `SetMusicVolume` by name with their arguments (run with `--nocapture`).
//! * `the_campaigns_music_scripts_run`: each level loaded, booted and run for 60 s of script time with no player near anything: the
//!   music commands are taken (none counted as unsupported) and the music changes as the scripts say.

use std::collections::{BTreeMap, BTreeSet};

use ss2_core::math::Vec3;
use ss2_game::entities::GameplayWorld;
use ss2_game::music::MusicType;
use ss2_sim::RecordValue;
use ss2_sim::wld_macro::{
    MacroBlock, MacroProgram, MacroStatement, MacroVariant, ProgramRef, macro_program_file,
    macro_world,
};
use ss2_vfs::levels::discover_levels;
use ss2_vfs::{Vfs, VfsPath};

const FAR: Vec3 = Vec3::new(1.0e6, 1.0e6, 1.0e6);

type Calls = Vec<(String, Vec<MacroVariant>, bool)>;

fn walk(block: &MacroBlock, out: &mut Calls) {
    for s in &block.statements {
        match s {
            MacroStatement::Action {
                name,
                args,
                is_async,
                ..
            } if matches!(name.as_str(), "SetMusic" | "ForceMusic" | "SetMusicVolume") => {
                out.push((name.clone(), args.clone(), *is_async));
            }
            MacroStatement::If { clauses, otherwise } => {
                for (_, b) in clauses {
                    walk(b, out);
                }
                if let Some(b) = otherwise {
                    walk(b, out);
                }
            }
            MacroStatement::Foreach { body, .. }
            | MacroStatement::Block(body)
            | MacroStatement::For { body, .. } => walk(body, out),
            _ => {}
        }
    }
}

fn program(p: &MacroProgram, out: &mut Calls) {
    for f in &p.functions {
        walk(&f.body, out);
        for h in &f.handlers {
            walk(&h.body, out);
        }
    }
}

/// Every music call of a level's scripts (embedded programs and the `.mac` files its macro entities name).
fn music_calls(vfs: &dyn Vfs, wld: &[u8]) -> Calls {
    let mut found = Vec::new();
    let Ok(world) = macro_world(wld) else {
        return found;
    };
    for p in world.programs.values().flatten() {
        program(p, &mut found);
    }
    let mut seen = BTreeSet::new();
    for e in &world.entities {
        if let ProgramRef::File(path) = &e.program
            && seen.insert(path.clone())
            && let Some(Ok(p)) = VfsPath::new(path)
                .ok()
                .and_then(|vp| vfs.read(&vp).ok())
                .map(|b| macro_program_file(&b))
        {
            program(&p, &mut found);
        }
    }
    found
}

#[test]
fn the_campaigns_music_references() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = discover_levels(&vfs).unwrap();
    let mut by_name: BTreeMap<String, usize> = BTreeMap::new();
    let mut tracks: BTreeSet<String> = BTreeSet::new();
    let (mut worlds, mut found, mut missing) = (0usize, 0usize, 0usize);
    let mut with: [usize; 4] = [0; 4];
    let mut sole_missing: Vec<String> = Vec::new();
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        for r in records.iter().filter(|r| r.class == "CWorldInfoEntity") {
            worlds += 1;
            let mut have = Vec::new();
            for (i, (kind, key)) in [
                ("relaxing", "ep_pbsRelaxingMusic"),
                ("tense", "ep_pbsTenseMusic"),
                ("fight", "ep_pbsFightMusic"),
                ("war", "ep_pbsWarMusic"),
            ]
            .into_iter()
            .enumerate()
            {
                let value = r
                    .members
                    .iter()
                    .find(|m| m.owner == "CWorldInfoProperties" && m.name == key)
                    .map(|m| &m.value);
                if let Some(RecordValue::File(path)) = value {
                    with[i] += 1;
                    tracks.insert(path.to_lowercase());
                    if VfsPath::new(path).is_ok_and(|p| vfs.exists(&p)) {
                        found += 1;
                    } else {
                        missing += 1;
                        sole_missing.push(format!("{} {path}", level.id));
                    }
                    have.push(kind);
                }
            }
            eprintln!("{}: {}", level.id, have.join(", "));
        }
        for (name, args, is_async) in &music_calls(&vfs, &bytes) {
            let async_tag = if *is_async { " async" } else { "" };
            *by_name.entry(format!("{name}{async_tag}")).or_default() += 1;
            eprintln!("  {} {name}{async_tag} {args:?}", level.id);
        }
    }
    eprintln!(
        "{worlds} worlds with a world-info record; tracks named: {} relaxing, {} tense, {} fight, {} war; {} distinct files; found in the install {found}, missing {missing} {sole_missing:?}",
        with[0],
        with[1],
        with[2],
        with[3],
        tracks.len()
    );
    eprintln!("script calls: {by_name:?}");
    assert!(worlds >= 58, "{worlds} worlds");
    assert_eq!(missing, 0, "every named track exists: {sole_missing:?}");
    assert!(by_name.keys().any(|k| k.starts_with("ForceMusic")));
}

#[test]
fn the_campaigns_music_scripts_run() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let mut unsupported_short: BTreeMap<String, usize> = BTreeMap::new();
    let mut unsupported_long: BTreeMap<String, usize> = BTreeMap::new();
    let mut levels_with_changes = 0usize;
    let mut ending_in_an_event = 0usize;
    let (mut taken_short, mut taken_long) = (
        ss2_game::music::MusicCalls::default(),
        ss2_game::music::MusicCalls::default(),
    );
    let add = |into: &mut ss2_game::music::MusicCalls, c: ss2_game::music::MusicCalls| {
        into.set_music += c.set_music;
        into.force_music += c.force_music;
        into.set_music_volume += c.set_music_volume;
        into.unknown_type += c.unknown_type;
    };
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_macro_files(&vfs);
        world.sync_player(0, FAR, true, 100.0);
        let mut last = (None, 0u32);
        let mut changes: Vec<String> = Vec::new();
        for tick in 0..3_600usize {
            world.think_triggers(1.0 / 60.0, FAR);
            world.step_music(1.0 / 60.0);
            let view = world.music_view();
            let now = (
                world.music().current(),
                view.slots.iter().map(|s| s.generation).sum::<u32>(),
            );
            if now != last {
                let sound = now
                    .0
                    .and_then(|k| view.slots[k.index()].sound.clone())
                    .unwrap_or_else(|| "-".into());
                changes.push(format!(
                    "{:5.1}s {:?} {}",
                    tick as f32 / 60.0,
                    now.0,
                    sound.rsplit('/').next().unwrap_or("")
                ));
                last = now;
            }
            if tick == 299 {
                add(&mut taken_short, world.music().calls());
            }
            if tick == 3_599 {
                add(&mut taken_long, world.music().calls());
            }
            if tick == 299 || tick == 3_599 {
                let into = if tick == 299 {
                    &mut unsupported_short
                } else {
                    &mut unsupported_long
                };
                for (k, v) in world.unsupported_actions_by_class() {
                    if k.contains("Music") {
                        *into.entry(k.clone()).or_insert(0) += v;
                    }
                }
            }
        }
        levels_with_changes += usize::from(changes.len() > 1);
        ending_in_an_event += usize::from(world.music().current() == Some(MusicType::Event));
        eprintln!("{}: {}", level.id, changes.join(" | "));
    }
    eprintln!(
        "music commands the world took, 5 s of script time: {taken_short:?}; 60 s: {taken_long:?}"
    );
    eprintln!("music commands no handler took, 5 s: {unsupported_short:?}");
    eprintln!("music commands no handler took, 60 s: {unsupported_long:?}");
    eprintln!(
        "levels whose music changed after the start (by script): {levels_with_changes}; ending in an event track: {ending_in_an_event}"
    );
    assert_eq!(taken_short.force_music, 10, "{taken_short:?}");
    assert_eq!(taken_short.set_music, 9, "{taken_short:?}");
    assert_eq!(taken_long.unknown_type, 0);
    assert!(unsupported_short.is_empty(), "{unsupported_short:?}");
    assert!(unsupported_long.is_empty(), "{unsupported_long:?}");
}
