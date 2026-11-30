//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-090 — every animation id the retail
//! `.cb` behaviour files name resolves, through the animation scheme of the model of each enemy
//! that runs the behaviour, to a clip of that model with a real length.
//!
//! The test prints the table (run with `--nocapture`): how many ids resolve fully, partly (some
//! alternative of a scheme term names a clip the model lacks) or not at all, how many go through
//! a scheme term, how many only match ignoring case, the length distribution, and the unresolved
//! ones by model and id.

use std::collections::{BTreeMap, BTreeSet};

use ss2_game::behavior;
use ss2_game::entities::GameplayWorld;
use ss2_game::model_clips::{ModelClips, SetCache, behavior_animation_ids, puppet_model_path};
use ss2_vfs::levels::discover_levels;
use ss2_vfs::{EntryKind, Vfs, VfsPath};

fn cb_files(vfs: &dyn Vfs) -> Vec<VfsPath> {
    let mut stack = vec![VfsPath::root()];
    let mut out = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in vfs.list(&dir).unwrap() {
            let path = dir.join(&entry.name).unwrap();
            if entry.kind == EntryKind::Dir {
                stack.push(path);
            } else if path.extension() == Some("cb") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn every_animation_id_of_the_retail_behaviours_resolves_against_the_models_that_run_them() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    // The ids of every retail behaviour.
    let mut ids_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in cb_files(&vfs) {
        let def = behavior::load(&vfs, path.as_str()).unwrap();
        ids_of.insert(path.as_str().to_string(), behavior_animation_ids(&def));
    }
    let distinct_ids: BTreeSet<&String> = ids_of.values().flatten().collect();

    // The (parameter file, behaviour) pairs the levels place or spawn.
    let mut kinds: BTreeSet<(String, String)> = BTreeSet::new();
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        for (params, behavior) in world.puppet_kinds() {
            if let Some(behavior) = behavior {
                kinds.insert((params.to_ascii_lowercase(), behavior.to_ascii_lowercase()));
            }
        }
    }

    let mut models: BTreeMap<String, Option<ModelClips>> = BTreeMap::new();
    let mut sets = SetCache::default();
    let mut placed_behaviors: BTreeSet<String> = BTreeSet::new();
    // (model, id) pairs, each once.
    let mut pairs: BTreeSet<(String, String)> = BTreeSet::new();
    let mut no_model = BTreeSet::new();
    for (params, behavior) in &kinds {
        let Some(ids) = ids_of.get(behavior) else {
            continue;
        };
        placed_behaviors.insert(behavior.clone());
        let Some(model) = puppet_model_path(&vfs, params) else {
            no_model.insert(params.clone());
            continue;
        };
        for id in ids {
            pairs.insert((model.clone(), id.clone()));
        }
        models.entry(model.clone()).or_insert_with(|| {
            ModelClips::load_cached(&vfs, &model, &mut sets)
                .map_err(|e| eprintln!("unreadable model: {e}"))
                .ok()
        });
    }

    let (mut full, mut partial, mut none) = (0usize, 0usize, 0usize);
    let (mut via_scheme, mut case_folded, mut multi) = (0usize, 0usize, 0usize);
    let mut lengths: Vec<f32> = Vec::new();
    let mut unresolved: Vec<String> = Vec::new();
    let mut unreadable = 0usize;
    for (model, id) in &pairs {
        let Some(Some(clips)) = models.get(model) else {
            unreadable += 1;
            continue;
        };
        let r = clips.resolve(id);
        via_scheme += usize::from(r.from_scheme);
        case_folded += usize::from(r.case_folded);
        multi += usize::from(r.alternatives.len() > 1);
        let found = r
            .alternatives
            .iter()
            .filter(|a| a.seconds.is_some())
            .count();
        lengths.extend(r.alternatives.iter().filter_map(|a| a.seconds));
        if found == r.alternatives.len() {
            full += 1;
        } else {
            if found == 0 {
                none += 1;
            } else {
                partial += 1;
            }
            unresolved.push(format!(
                "{model}: {id} -> {}",
                r.alternatives
                    .iter()
                    .map(|a| format!(
                        "{}{}",
                        a.clip,
                        if a.seconds.is_some() {
                            ""
                        } else {
                            " (missing)"
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    lengths.sort_by(f32::total_cmp);
    let q = |p: f32| lengths[((lengths.len() - 1) as f32 * p) as usize];
    let unplaced: Vec<&String> = ids_of
        .iter()
        .filter(|(p, ids)| !ids.is_empty() && !placed_behaviors.contains(*p))
        .map(|(p, _)| p)
        .collect();
    eprintln!(
        "{} .cb files, {} with animation actions, {} distinct ids; {} (model, id) pairs over {} models \
         ({} models unreadable pairs, {} parameter files with no model)",
        ids_of.len(),
        ids_of.values().filter(|v| !v.is_empty()).count(),
        distinct_ids.len(),
        pairs.len(),
        models.len(),
        unreadable,
        no_model.len(),
    );
    eprintln!(
        "resolved fully {full}, partly {partial}, not at all {none}; through a scheme term {via_scheme}, \
         with alternatives {multi}, only matching ignoring case {case_folded}"
    );
    eprintln!(
        "length of {} clips: min {:.3} s, 10% {:.3}, median {:.3}, 90% {:.3}, max {:.3}",
        lengths.len(),
        lengths[0],
        q(0.1),
        q(0.5),
        q(0.9),
        lengths[lengths.len() - 1]
    );
    eprintln!("behaviours with animations that no level places: {unplaced:?}");
    for line in &unresolved {
        eprintln!("unresolved {line}");
    }
    assert!(!ids_of.is_empty());
    assert_eq!(unreadable, 0, "every placed enemy's model reads");
    assert!(full > 0 && via_scheme > 0, "the scheme is really used");
}
