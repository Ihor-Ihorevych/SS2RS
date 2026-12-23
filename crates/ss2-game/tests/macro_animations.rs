//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-080 — over the retail campaign, the
//! script animation commands of static models, characters and cameras run with their models' real
//! clip lengths. Prints (run with `--nocapture`) how many static models scripts play animations on
//! and how many of those resolve, the animation commands' own report after 5 s and after 60 s of
//! script time per level, and the commands no handler took.

use std::collections::BTreeMap;

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const FAR: Vec3 = Vec3::new(1.0e6, 1.0e6, 1.0e6);

#[test]
fn the_campaigns_animation_commands_run_with_real_lengths() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let (mut targeted, mut resolved, mut unreadable) = (0, 0, 0);
    let mut short = ss2_game::entities::AnimationReport::default();
    let mut long = ss2_game::entities::AnimationReport::default();
    let mut unsupported_short: BTreeMap<String, usize> = BTreeMap::new();
    let mut unsupported_long: BTreeMap<String, usize> = BTreeMap::new();
    let mut cameras_played = 0usize;
    let mut census: Vec<(String, ss2_game::entities::AnimationUse)> = Vec::new();
    for level in discover_levels(&vfs).unwrap() {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_enemy_attacks(&vfs, &AiProfile::default());
        world.resolve_macro_files(&vfs);
        let lengths = world.animation_lengths_report();
        targeted += lengths.targeted;
        resolved += lengths.resolved;
        unreadable += lengths.unreadable;
        for u in world.animation_census() {
            census.push((level.id.clone(), u));
        }
        world.sync_player(0, FAR, true, 100.0);
        for _ in 0..300 {
            world.think_triggers(1.0 / 60.0, FAR);
        }
        let a = world.animation_report();
        short.known += a.known;
        short.missing_clip += a.missing_clip;
        short.unresolved += a.unresolved;
        short.instant_waits += a.instant_waits;
        for (k, v) in world.unsupported_actions_by_class() {
            if k.starts_with("PlayAnim") || k.starts_with("StopAnim") {
                *unsupported_short.entry(k.clone()).or_insert(0) += v;
            }
        }
        for _ in 0..3300 {
            world.think_triggers(1.0 / 60.0, FAR);
        }
        let a = world.animation_report();
        long.known += a.known;
        long.missing_clip += a.missing_clip;
        long.unresolved += a.unresolved;
        long.instant_waits += a.instant_waits;
        for (k, v) in world.unsupported_actions_by_class() {
            if k.starts_with("PlayAnim") || k.starts_with("StopAnim") {
                *unsupported_long.entry(k.clone()).or_insert(0) += v;
            }
        }
        cameras_played += world
            .named_event_counts()
            .get("AnimationFinished")
            .copied()
            .unwrap_or(0);
    }
    eprintln!(
        "static models some script plays an animation on: {targeted}; clips read {resolved}, unreadable {unreadable}"
    );
    eprintln!("animation commands after 5 s of script time: {short:?}");
    eprintln!("animation commands after 60 s of script time: {long:?}");
    eprintln!("cameras that finished a clip: {cameras_played}");
    eprintln!("PlayAnim*/StopAnim* no handler took, 5 s: {unsupported_short:?}");
    eprintln!("PlayAnim*/StopAnim* no handler took, 60 s: {unsupported_long:?}");
    // The census: every animation command of the programs on a statically named target.
    let mut by_kind: BTreeMap<&str, [usize; 4]> = BTreeMap::new();
    let mut lengths: Vec<f32> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    for (level, u) in &census {
        let row = by_kind.entry(u.kind).or_insert([0; 4]);
        row[0] += 1;
        if u.clip.is_some() || u.kind == "camera" {
            row[1] += 1;
        }
        if u.models_known {
            row[2] += 1;
        }
        if let Some(s) = u.seconds {
            row[3] += 1;
            lengths.push(s);
        } else if u.models_known && u.clip.is_some() {
            missing.push(format!(
                "{level}: {} {:?} on {} {}",
                u.command, u.clip, u.kind, u.model
            ));
        }
    }
    eprintln!(
        "census over {} commands [uses, with a clip name, model known, clip found]: {by_kind:?}",
        census.len()
    );
    lengths.sort_by(f32::total_cmp);
    if !lengths.is_empty() {
        let q = |p: f32| lengths[((lengths.len() - 1) as f32 * p) as usize];
        eprintln!(
            "length of {} named clips: min {:.2} s, 10% {:.2}, median {:.2}, 90% {:.2}, max {:.2}",
            lengths.len(),
            lengths[0],
            q(0.1),
            q(0.5),
            q(0.9),
            lengths[lengths.len() - 1]
        );
    }
    for m in &missing {
        eprintln!("clip not in the model: {m}");
    }
    let unknown_models: Vec<String> = census
        .iter()
        .filter(|(_, u)| !u.models_known && u.kind != "other")
        .map(|(l, u)| format!("{l}: {} {:?} on {} {}", u.command, u.clip, u.kind, u.model))
        .collect();
    for m in &unknown_models {
        eprintln!("model not read: {m}");
    }
    assert!(resolved > 0, "some static model is resolved");
    assert!(
        unsupported_long.keys().all(|k| !k.contains("PlayAnimLoop")),
        "{unsupported_long:?}"
    );
}

/// T09-108: `dm_cockaleekie`'s `Push` buttons are stored in the world file; the clips their
/// scripts play come from there.
#[test]
fn an_embedded_models_clips_are_read_from_the_world() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id == "dm_cockaleekie")
        .unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
    world.resolve_macro_files(&vfs);
    let lengths = world.animation_lengths_report();
    assert_eq!(lengths.unreadable, 0, "{lengths:?}");
    let census = world.animation_census();
    let push: Vec<_> = census
        .iter()
        .filter(|u| u.clip.as_deref() == Some("Push"))
        .collect();
    assert!(!push.is_empty());
    eprintln!("Push: {push:?}");
    // 16 frames of 0.01 s.
    assert!(
        push.iter()
            .all(|u| u.seconds.is_some_and(|s| (s - 0.16).abs() < 1e-4)),
        "{push:?}"
    );
}
