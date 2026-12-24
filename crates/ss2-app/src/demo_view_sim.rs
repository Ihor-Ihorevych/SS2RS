//! Recording our side of `--demo-view` (T11-019): load a demo's level, replay the original player's path on our
//! simulation the way `--demo-compare` does ([`crate::demo_compare::prepare`]: the same chapter, the same pre-roll,
//! the original's enemy deaths mirrored on our nearest enemy of the kind) and write down, at each of the original's
//! steps, where each of our puppets stood and what it was doing.
//!
//! Recording the whole run first (a few seconds at load time) instead of simulating while the viewer plays means the
//! viewer can scrub backwards and jump to any moment, which a simulation that cannot be rewound would not allow:
//! both sides are then tables over the demo's timeline ([`crate::demo_view_model::Ghost`]).

use std::collections::BTreeMap;
use std::path::Path;

use ss2_core::math::{Mat4, Vec3};
use ss2_format_dem::Demo;
use ss2_format_dem::timeline::{Role, Timeline};
use ss2_game::entities::CORPSE_CLEANUP_SECONDS;
use ss2_game::play::{PlayInput, PlaySession};
use ss2_sim::EntityId;
use ss2_vfs::Vfs;

use crate::demo_compare::{self, MAX_DT, Prepared};
use crate::demo_view_model::{DemoModel, Ghost, LevelItem, Sample, Side};

/// A demo ready to be viewed: both sides' entities over time, and the level behind them.
pub(crate) struct Loaded {
    /// Everything the viewer shows.
    pub model: DemoModel,
    /// The level, after our run (its scene, items and doors).
    pub session: PlaySession,
    /// The mounted install.
    pub vfs: Box<dyn Vfs + Send + Sync>,
}

/// The heading of a model-to-world matrix in the engine's own convention (0 faces -Z, positive turns towards -X).
pub(crate) fn yaw_of(transform: Mat4) -> f32 {
    let forward = transform.transform_vector3(Vec3::NEG_Z);
    (-forward.x).atan2(-forward.z)
}

/// The original's players, enemies and NPCs as ghosts (a puppet whose parameter file is none of those is left out).
pub(crate) fn originals(tl: &Timeline) -> Vec<Ghost> {
    tl.puppets()
        .filter(|e| e.role() != Role::OtherPuppet)
        .map(|e| Ghost::from_original(tl, e))
        .collect()
}

/// Read the demo at `demo_path`, run our side and collect both.
///
/// # Errors
/// When the demo cannot be read, or the level it names cannot be loaded.
pub(crate) fn load(demo_path: &Path, data: &Path) -> Result<Loaded, String> {
    let bytes = std::fs::read(demo_path).map_err(|e| format!("{}: {e}", demo_path.display()))?;
    let demo = Demo::from_bytes(&bytes).map_err(|e| format!("{}: {e}", demo_path.display()))?;
    let mut tl = Timeline::build(&demo);
    let name = demo_path
        .file_stem()
        .map_or_else(|| "demo".to_string(), |s| s.to_string_lossy().into_owned());
    let Prepared {
        vfs,
        world,
        mut session,
        chapter_name,
        chapter_source: _,
        nearest_chapters: _,
        reconciled: _,
        events: _,
        pre_roll,
    } = demo_compare::prepare(&demo, &mut tl, data)?;
    tracing::info!(
        chapter = chapter_name.as_deref().unwrap_or("?"),
        pre_roll,
        "demo viewer: our level started"
    );
    // The level's doors and pickups, before our run takes or moves any: the recording names them
    // by level id alone, so the timeline is read again with their classes (T11-020).
    let serial =
        |session: &PlaySession, id: EntityId| match session.gameplay().model().get(id, "serial") {
            Ok(ss2_sim::PropertyValue::U32(serial)) => Some(serial),
            _ => None,
        };
    let mut level_items: Vec<LevelItem> = session
        .gameplay()
        .alive_items()
        .filter_map(|i| {
            Some(LevelItem {
                level_id: serial(&session, i.entity)?,
                model: i.model_path.clone()?,
                transform: i.drawn_transform(),
                gone: None,
            })
        })
        .collect();
    let mut classes: BTreeMap<u32, &str> = level_items
        .iter()
        .map(|i| (i.level_id, "SItemEntity"))
        .collect();
    classes.extend(
        session
            .gameplay()
            .doors()
            .filter_map(|(id, _)| Some((serial(&session, id)?, "SDoorEntity"))),
    );
    let full = Timeline::build_with_level(&demo, |id| classes.get(&id).copied());
    crate::demo_view_model::mark_taken(&full, &mut level_items);
    let doors = full
        .doors
        .iter()
        .map(|(&id, samples)| {
            let samples = samples.iter().map(|&(t, d)| (full.seconds(t), d));
            (id, samples.collect())
        })
        .collect();

    let player = tl.player().ok_or("the demo has no player puppet")?;
    let deaths = demo_compare::recorded_deaths(&tl);

    let mut ghosts = originals(&tl);
    // T09-147: the originals at their size: the parameter file's stretch times, for a placed
    // puppet, its record's (a spawned one's own record is not in the demo, so the file's alone).
    for (ghost, entity) in ghosts
        .iter_mut()
        .zip(tl.puppets().filter(|e| e.role() != Role::OtherPuppet))
    {
        // The player's ghost is only ever a box: left at its own size.
        if entity.role() == Role::Player {
            continue;
        }
        let file = ghost
            .params
            .as_deref()
            .and_then(|p| ss2_game::puppet_body::PuppetBody::read(vfs.as_ref(), p))
            .map_or(1.0, |b| b.stretch);
        let placed = entity
            .level_id
            .and_then(|id| session.gameplay().puppet_of_record(id))
            .map_or(1.0, |p| p.stretch);
        ghost.stretch = file * placed;
    }
    let mut ours: Vec<Ghost> = Vec::new();
    let mut index: BTreeMap<EntityId, usize> = BTreeMap::new();
    let mut our_vitals = Vec::with_capacity(tl.step_times.len());
    let idle = PlayInput::default();
    let mut scratch_events = String::new();
    let mut prev_t = tl.step_times.first().copied().unwrap_or(tl.start_time);
    for &t in &tl.step_times {
        let secs = tl.seconds(t);
        let mut dt = (secs - tl.seconds(prev_t)) as f32;
        let since = prev_t;
        prev_t = t;
        while dt > 1e-6 {
            let step = dt.min(MAX_DT);
            session.update(&idle, step);
            dt -= step;
        }
        // The event log only exists for `--demo-compare`'s CSV; drain it so it does not grow here.
        demo_compare::log_events(&mut session, &mut scratch_events, secs);
        scratch_events.clear();
        if let Some(p) = player.position_at(t) {
            session.teleport(Vec3::from(p));
        }
        demo_compare::mirror_deaths(&mut session, &deaths, since, t);
        let mut seen = vec![false; ours.len()];
        for p in session.gameplay().alive_puppets() {
            let i = *index.entry(p.entity).or_insert_with(|| {
                let name = demo_compare::short(p.params_path.as_deref());
                ours.push(Ghost {
                    side: Side::Ours,
                    stretch: p.puppet_stretch(),
                    role: demo_compare::role_of(p.params_path.as_deref()),
                    params: p.params_path.clone(),
                    name,
                    appears: secs,
                    gone: None,
                    died: None,
                    track: Vec::new(),
                    health: Vec::new(),
                });
                seen.push(false);
                ours.len() - 1
            });
            seen[i] = true;
            let g = &mut ours[i];
            g.track.push(Sample {
                t: secs,
                pos: p.position,
                yaw: yaw_of(p.model_transform),
            });
            let health = p.health.round() as i32;
            if g.health.last().is_none_or(|&(_, h)| h != health) {
                g.health.push((secs, health));
            }
        }
        for (g, seen) in ours.iter_mut().zip(&seen) {
            if !seen && g.died.is_none() {
                g.died = Some(secs);
                g.gone = Some(secs + f64::from(CORPSE_CLEANUP_SECONDS));
            }
        }
        our_vitals.push((secs, (session.health(), session.armor())));
    }
    ghosts.extend(ours);

    let duration = tl.seconds(tl.end_time);
    let player_health = player
        .health_track
        .iter()
        .map(|&(t, h)| (tl.seconds(t), h))
        .collect();
    let player_armor = player
        .armor_track
        .iter()
        .map(|&(t, a)| (tl.seconds(t), a))
        .collect();
    let original_deaths = tl
        .puppets()
        .filter(|e| e.role() == Role::Enemy)
        .filter_map(|e| e.died_at.map(|t| tl.seconds(t)))
        .collect();
    Ok(Loaded {
        model: DemoModel {
            name,
            world,
            ghosts,
            player_health,
            player_armor,
            our_vitals,
            original_deaths,
            player_pitch: player
                .pitch_track
                .iter()
                .map(|&(t, p)| (tl.seconds(t), p))
                .collect(),
            player_tools: player
                .tool_track
                .iter()
                .map(|(t, hand, file)| (tl.seconds(*t), *hand, file.clone()))
                .collect(),
            things: crate::demo_view_model::things(&full, &level_items),
            level_items,
            doors,
            duration,
        },
        session,
        vfs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ss2_core::math::Quat;
    use ss2_render::{ImageRgba8, RenderError, Renderer};

    #[test]
    fn a_matrix_yields_the_heading_that_built_it() {
        for yaw in [-3.0f32, -1.0, 0.0, 0.5, 2.5] {
            let m = Mat4::from_rotation_translation(
                Quat::from_rotation_y(yaw),
                Vec3::new(1.0, 2.0, 3.0),
            );
            assert!((yaw_of(m) - yaw).abs() < 1e-5, "{yaw}");
        }
    }

    /// Data-gated: every demo of the install (the shipped ones and any recorded locally) reduces to ghosts with a
    /// player to follow, and a ghost agrees with the timeline's own record about who is alive, at a spread of steps.
    #[test]
    fn every_demo_of_the_install_loads_for_viewing() {
        use crate::demo_view_model::{Controls, alive_count};
        let dir = ss2_testkit::require_game_data!();
        let folder = dir.join("Content/SeriousSam2/Demos");
        let mut files: Vec<_> = std::fs::read_dir(&folder)
            .map(|r| r.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default();
        files.retain(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("dem")));
        files.sort();
        assert!(
            files.len() >= 3,
            "the shipped demos are in {}",
            folder.display()
        );
        for path in &files {
            let name = path.display();
            let demo = Demo::from_bytes(&std::fs::read(path).unwrap()).unwrap();
            let tl = Timeline::build(&demo);
            let ghosts = originals(&tl);
            let duration = tl.seconds(tl.end_time);
            assert!(duration > 1.0, "{name}: {duration}");
            let player = ghosts
                .iter()
                .find(|g| g.role == Role::Player)
                .unwrap_or_else(|| panic!("{name}: no player to follow"));
            assert!(player.track.len() > 100, "{name}");
            println!(
                "{name}: player appears at {:.2} s of {duration:.2}",
                player.appears
            );
            let mut seen_enemy = false;
            for (i, &t) in tl.step_times.iter().enumerate().step_by(37) {
                let secs = tl.seconds(t);
                // (a recording can start before its player puppet is created: the camera waits at its first position)
                assert!(
                    secs < player.appears || player.at(secs).is_some(),
                    "{name}: the player at {secs}"
                );
                for (g, e) in ghosts
                    .iter()
                    .zip(tl.puppets().filter(|e| e.role() != Role::OtherPuppet))
                {
                    assert_eq!(
                        g.alive_at(secs),
                        e.alive_at(t),
                        "{name}: step {i}, {}",
                        g.name
                    );
                }
                seen_enemy |= alive_count(&ghosts, Side::Original, Role::Enemy, secs) > 0;
            }
            assert!(seen_enemy, "{name}: an enemy alive at some step");
            // the controls can reach the end and back
            let mut c = Controls::new(duration);
            c.playback.seek(duration);
            c.playback.scrub(-5.0);
            assert!(c.playback.time < duration);
        }
    }

    fn differing_pixels(a: &ImageRgba8, b: &ImageRgba8) -> usize {
        a.pixels
            .chunks(4)
            .zip(b.pixels.chunks(4))
            .filter(|(p, q)| p.iter().zip(q.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
            .count()
    }

    /// Data-gated, headless: `Demo_0001` loads with both sides, the screenshot path draws a picture of the right
    /// size, and what the picture shows depends on the sides shown (the entities really are drawn). Skips without
    /// `SS2_DATA_DIR` or a GPU adapter.
    #[test]
    fn a_demo_moment_renders_to_a_picture_with_both_sides_in_it() {
        let _gpu = crate::test_frames::gpu_guard();
        use crate::demo_view_model::Controls;
        use crate::demo_view_stage::Stage;
        let dir = ss2_testkit::require_game_data!();
        let demo = dir.join("Content/SeriousSam2/Demos/Demo_0001.dem");
        let mut loaded = load(&demo, &dir).unwrap();
        let ghosts = &loaded.model.ghosts;
        let (original, ours) = (
            ghosts.iter().filter(|g| g.side == Side::Original).count(),
            ghosts.iter().filter(|g| g.side == Side::Ours).count(),
        );
        assert!(
            original > 10 && ours > 10,
            "{original} original, {ours} ours"
        );
        let size = (320, 180);
        let mut renderer = match Renderer::new_offscreen(size) {
            Ok(r) => r,
            Err(RenderError::NoAdapter(reason)) => {
                eprintln!("SKIPPED (no GPU adapter): {reason}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let mut stage = Stage::build(&mut renderer, &mut loaded).unwrap();
        stage.chase = 14.0;
        let mut shot = |original: bool, ours: bool| {
            let mut c = Controls::new(loaded.model.duration);
            c.playback.seek(14.0);
            c.show_original = original;
            c.show_ours = ours;
            c.labels = false;
            let camera = stage
                .frame(
                    &mut renderer,
                    &loaded.model,
                    &c,
                    &Default::default(),
                    0.0,
                    size,
                )
                .unwrap();
            stage.capture(&mut renderer, &camera).unwrap()
        };
        let both = shot(true, true);
        assert_eq!((both.width, both.height), size);
        assert!(both.pixels.iter().any(|&p| p != 0), "not an empty image");
        let none = shot(false, false);
        let only_original = shot(true, false);
        let only_ours = shot(false, true);
        assert!(
            differing_pixels(&both, &none) > 20,
            "the entities are drawn"
        );
        assert!(
            differing_pixels(&only_original, &none) > 0,
            "the original's entities show"
        );
        assert!(differing_pixels(&only_ours, &none) > 0, "our entities show");
        // The pictures are game content: nothing is written.
    }
}
