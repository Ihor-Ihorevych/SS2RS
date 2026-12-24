//! `ss2-app --demo-compare <file.dem>` (T11-017): replay an original demo's player path in our
//! engine and compare what our simulation does with what the original's server recorded.
//!
//! The demo holds no input (`docs/re/demo-format.md`), so the replay drives our player by
//! **position**: at each of the original's simulation steps our player is placed where the
//! original's player was, then our session steps by the same time. Our enemies see, chase and
//! attack that path; the player does not fire, but each enemy death the original recorded is
//! mirrored on our nearest enemy of the same kind, so kill-counting script conditions advance. What is compared per step: the player position (ours after the step,
//! which shows where our collision disagrees), and the enemies and NPCs alive on each side; per
//! entity: when each one appeared and died, by its parameter file.
//!
//! Output, into the folder given by `--out` (default `demo-compare/<demo name>` under the working
//! directory): `steps.csv`, `original_entities.csv`, `our_entities.csv`, `our_events.csv` (every
//! named event our level scripts received: detector areas, spawners, chapters), `pickups.csv` (what
//! our player took) and `report.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_dem::Demo;
use ss2_format_dem::game_info::GameInfo;
use ss2_format_dem::timeline::{Role, Timeline};
use ss2_game::difficulty::Difficulty;
use ss2_game::play::{PLAYER_TARGET, PlayInput, PlaySession};
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType};
use ss2_sim::EntityId;
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

use crate::demo_pickups;

/// Seconds into the recording at which the report lists the enemies alive per kind.
const CHECKPOINTS: [f64; 8] = [0.3, 2.0, 5.0, 10.0, 20.0, 30.0, 45.0, 60.0];

/// How long the original takes to stream what exists after the join snapshot: its first frames
/// create everything near the player (`Demo_0002`: 0 enemies at the first step, 20 by 0.18 s).
const SETTLE_SECONDS: f64 = 0.3;

/// The longest step our session takes at once; a longer gap in the demo is split.
pub(crate) const MAX_DT: f32 = 1.0 / 30.0;

/// Which side a puppet is on, from its parameter file path (the same folders the timeline uses).
pub(crate) fn role_of(params: Option<&str>) -> Role {
    match params {
        Some(p)
            if ["/Enemies/", "/Turrets/", "/Bosses/", "/Vehicles/"]
                .iter()
                .any(|k| p.contains(k)) =>
        {
            Role::Enemy
        }
        Some(p) if p.contains("/NPCs/") => Role::Npc,
        _ => Role::OtherPuppet,
    }
}

pub(crate) fn short(params: Option<&str>) -> String {
    let p = params.unwrap_or("?");
    let file = p.rsplit(['/', '\\']).next().unwrap_or(p);
    file.strip_suffix(".ep").unwrap_or(file).to_string()
}

/// A `Time` value in seconds.
pub(crate) fn to_seconds(t: i64) -> f64 {
    t as f64 / ss2_format_dem::TIME_UNITS_PER_SECOND
}

/// One of our puppets as seen over the run.
struct Ours {
    params: Option<String>,
    first_seen: f64,
    died: Option<f64>,
    first_pos: Vec3,
    last_pos: Vec3,
    seen: bool,
    /// It ran a real `.cb` behaviour (T09-063), not the two-band stand-in.
    brain: bool,
}

/// How far our enemies' heights are from the original's (T09-125): for every step, each of our
/// ground enemies is paired with the original's enemy of the same kind nearest to it on the ground
/// plane, if one stands within [`HEIGHT_PAIR_RADIUS`] of it, and the difference of their heights is
/// kept.
#[derive(Default)]
struct HeightGap {
    /// The signed differences (ours minus the original's), metres.
    gaps: Vec<f32>,
}

/// How near on the ground plane an original enemy must be to stand for one of ours, metres.
const HEIGHT_PAIR_RADIUS: f32 = 3.0;

impl HeightGap {
    fn note(&mut self, tl: &Timeline, t: i64, session: &PlaySession) {
        for p in session
            .gameplay()
            .alive_puppets()
            .filter(|p| p.walks_on_ground() && role_of(p.params_path.as_deref()) == Role::Enemy)
        {
            let kind = short(p.params_path.as_deref());
            let nearest = tl
                .puppets()
                .filter(|e| {
                    e.role() == Role::Enemy
                        && e.alive_at(t)
                        && e.params_name().is_some_and(|n| n == kind)
                })
                .filter_map(|e| e.position_at(t))
                .map(|q| {
                    let d = Vec3::new(q[0] - p.position.x, 0.0, q[2] - p.position.z).length();
                    (d, q[1])
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((d, y)) = nearest
                && d <= HEIGHT_PAIR_RADIUS
            {
                self.gaps.push(p.position.y - y);
            }
        }
    }

    /// The report's line: how many pairs, the mean and worst gap and the 90th percentile.
    fn describe(&self) -> String {
        if self.gaps.is_empty() {
            return "Enemy heights: no enemy of ours stood within 3 units of an original enemy of its kind.".to_string();
        }
        let n = self.gaps.len() as f32;
        let mean_abs = self.gaps.iter().map(|g| g.abs()).sum::<f32>() / n;
        let mean = self.gaps.iter().sum::<f32>() / n;
        let mut sorted: Vec<f32> = self.gaps.iter().map(|g| g.abs()).collect();
        sorted.sort_by(f32::total_cmp);
        let p90 = sorted[(sorted.len() * 9 / 10).min(sorted.len() - 1)];
        let worst = sorted[sorted.len() - 1];
        format!(
            "Enemy heights (T09-125): {} (step, enemy) pairs where one of our ground enemies stood within {HEIGHT_PAIR_RADIUS} units (ground plane) of an original enemy of its kind: mean height gap {mean:+.3} (ours minus the original's), mean absolute gap {mean_abs:.3}, 90th percentile {p90:.3}, worst {worst:.3} units.",
            self.gaps.len()
        )
    }
}

/// Runs the comparison and returns the report's text. `data` is the game folder (`--data`, else
/// `SS2_DATA_DIR`).
pub fn run(demo_path: &Path, out: Option<&Path>, data: Option<&Path>) -> Result<String, String> {
    let data: PathBuf = match data {
        Some(d) => d.to_path_buf(),
        None => std::env::var_os("SS2_DATA_DIR")
            .map(PathBuf::from)
            .ok_or("--demo-compare needs the game folder: --data <folder> or SS2_DATA_DIR")?,
    };
    let bytes = std::fs::read(demo_path).map_err(|e| format!("{}: {e}", demo_path.display()))?;
    let demo = Demo::from_bytes(&bytes).map_err(|e| format!("{}: {e}", demo_path.display()))?;
    let mut tl = Timeline::build(&demo);
    let name = demo_path
        .file_stem()
        .map_or_else(|| "demo".to_string(), |s| s.to_string_lossy().into_owned());
    let out = out.map_or_else(
        || PathBuf::from("demo-compare").join(&name),
        Path::to_path_buf,
    );
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;

    let Prepared {
        vfs: _,
        world,
        mut session,
        chapter_name,
        chapter_source,
        nearest_chapters,
        reconciled,
        pre_roll,
        mut events,
    } = prepare(&demo, &mut tl, &data)?;
    let player = tl.player().ok_or("the demo has no player puppet")?;
    let idle = PlayInput::default();
    // The original only streams an enemy while it is relevant to the recorder (within its model's
    // cull distance, `docs/re/replication.md` 3.5): the farthest an enemy was ever seen from the
    // player stands in for that distance on our side.
    let relevance = streaming_distance(&tl);
    let mut ours: Vec<Ours> = Vec::new();
    let mut index = BTreeMap::new();
    let mut steps = String::from(
        "t_s,orig_x,orig_y,orig_z,our_x,our_y,our_z,our_drop,orig_enemies_alive,our_enemies_alive,orig_npcs_alive,our_npcs_alive,orig_enemies_appeared,our_enemies_appeared,our_health,our_enemies_in_range,orig_health,orig_armor,our_armor\n",
    );
    // What our player takes on the original's path, as the app's own loop collects it.
    let mut taken = Vec::new();
    let mut prev_t = tl.step_times.first().copied().unwrap_or(tl.start_time);
    let mut placed: Option<[f32; 3]> = None;
    let deaths = recorded_deaths(&tl);
    let deleted = recorded_deletions(&tl);
    let (props_placed, props_with_health) = {
        let (placed, health, _) = session.gameplay().prop_census();
        (placed, health)
    };
    let mut props_broken = 0usize;
    let mut mirrored = 0usize;
    // Where the per-kind table of the report looks (seconds into the recording).
    let marks: Vec<f64> = CHECKPOINTS
        .iter()
        .copied()
        .filter(|&m| m <= tl.seconds(tl.end_time) - tl.seconds(tl.start_time))
        .collect();
    let mut next_mark = 0usize;
    let mut by_kind: Vec<(f64, BTreeMap<String, [usize; 3]>)> = Vec::new();
    let mut heights = HeightGap::default();
    for &t in &tl.step_times {
        let secs = tl.seconds(t);
        let mut dt = (tl.seconds(t) - tl.seconds(prev_t)) as f32;
        let since = prev_t;
        prev_t = t;
        // Step from where the original's player was at the previous step, with no input: the
        // drop after the step shows where our ground is below the original's path.
        while dt > 1e-6 {
            let step = dt.min(MAX_DT);
            session.update(&idle, step);
            dt -= step;
        }
        log_events(&mut session, &mut events, secs);
        let f = session.feet();
        let drop = placed.map_or(0.0, |p| p[1] - f.y);
        placed = player.position_at(t);
        if let Some(p) = placed {
            session.teleport(Vec3::from(p));
            for picked in session.collect_pickups(None) {
                taken.push((secs, picked.effect));
            }
        }
        mirrored += mirror_deaths(&mut session, &deaths, since, t);
        props_broken += mirror_prop_breaks(&mut session, &deleted, relevance, since, t);
        for e in ours.iter_mut() {
            e.seen = false;
        }
        for p in session.gameplay().alive_puppets() {
            let i = *index.entry(p.entity).or_insert_with(|| {
                ours.push(Ours {
                    params: p.params_path.clone(),
                    first_seen: secs,
                    died: None,
                    first_pos: p.position,
                    last_pos: p.position,
                    seen: false,
                    brain: p.brain.is_some(),
                });
                ours.len() - 1
            });
            ours[i].last_pos = p.position;
            ours[i].seen = true;
        }
        for e in ours.iter_mut() {
            if e.died.is_none() && !e.seen {
                e.died = Some(secs);
            }
        }
        heights.note(&tl, t, &session);
        let count = |role: Role| {
            ours.iter()
                .filter(|e| e.died.is_none() && role_of(e.params.as_deref()) == role)
                .count()
        };
        let in_range = ours
            .iter()
            .filter(|e| e.died.is_none() && role_of(e.params.as_deref()) == Role::Enemy)
            .filter(|e| placed.is_some_and(|p| (e.last_pos - Vec3::from(p)).length() <= relevance))
            .count();
        if marks.get(next_mark).is_some_and(|&m| secs >= m) {
            next_mark += 1;
            let mut row: BTreeMap<String, [usize; 3]> = BTreeMap::new();
            for e in tl
                .puppets()
                .filter(|e| e.role() == Role::Enemy && e.alive_at(t))
            {
                row.entry(e.params_name().unwrap_or("?").to_string())
                    .or_default()[0] += 1;
            }
            for e in ours
                .iter()
                .filter(|e| e.died.is_none() && role_of(e.params.as_deref()) == Role::Enemy)
            {
                let cell = row.entry(short(e.params.as_deref())).or_default();
                cell[1] += 1;
                if placed.is_some_and(|p| (e.last_pos - Vec3::from(p)).length() <= relevance) {
                    cell[2] += 1;
                }
            }
            by_kind.push((secs, row));
        }
        let appeared_orig = tl
            .puppets()
            .filter(|e| e.role() == Role::Enemy && e.created_at <= t)
            .count();
        let appeared_ours = ours
            .iter()
            .filter(|e| role_of(e.params.as_deref()) == Role::Enemy)
            .count();
        let o = placed.unwrap_or([f32::NAN; 3]);
        let _ = writeln!(
            steps,
            "{secs:.4},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{drop:.3},{},{},{},{},{appeared_orig},{appeared_ours},{:.1},{in_range},{},{},{:.1}",
            o[0],
            o[1],
            o[2],
            f.x,
            f.y,
            f.z,
            tl.alive_count(Role::Enemy, t),
            count(Role::Enemy),
            tl.alive_count(Role::Npc, t),
            count(Role::Npc),
            session.health(),
            player.health_at(t).map_or(String::new(), |h| h.to_string()),
            player.armor_at(t).unwrap_or(0),
            session.armor(),
        );
    }

    let mut orig_csv = String::from(
        "handle,class,role,params,created_s,in_snapshot,died_s,deleted_s,x,y,z,min_health\n",
    );
    for e in tl.puppets() {
        let p = e.track.first().map_or([f32::NAN; 3], |s| s.1);
        let opt = |v: Option<i64>| v.map_or(String::new(), |t| format!("{:.3}", tl.seconds(t)));
        let _ = writeln!(
            orig_csv,
            "{},{:#x},{:?},{},{:.3},{},{},{},{:.2},{:.2},{:.2},{}",
            e.handle,
            e.class_code.unwrap_or(0),
            e.role(),
            e.params_name().unwrap_or("?"),
            tl.seconds(e.created_at),
            e.in_snapshot,
            opt(e.died_at),
            opt(e.deleted_at),
            p[0],
            p[1],
            p[2],
            e.min_health.map_or(String::new(), |h| h.to_string()),
        );
    }
    let mut ours_csv =
        String::from("id,role,params,first_seen_s,gone_s,x,y,z,last_x,last_y,last_z\n");
    for (id, e) in ours.iter().enumerate() {
        let _ = writeln!(
            ours_csv,
            "{id},{:?},{},{:.3},{},{:.2},{:.2},{:.2},{:.2},{:.2},{:.2}",
            role_of(e.params.as_deref()),
            short(e.params.as_deref()),
            e.first_seen,
            e.died.map_or(String::new(), |t| format!("{t:.3}")),
            e.first_pos.x,
            e.first_pos.y,
            e.first_pos.z,
            e.last_pos.x,
            e.last_pos.y,
            e.last_pos.z,
        );
    }

    let mut report = report(&name, &world, &tl, &ours, &steps, relevance, &by_kind);
    let recorded = tl
        .puppets()
        .filter(|e| e.role() == Role::Enemy && e.died_at.is_some())
        .count();
    let _ = writeln!(
        report,
        "
{mirrored} of the original's {} enemy deaths ({recorded} recorded, {} enemies that vanished close to the player) were mirrored on ours (our nearest live enemy of the same kind is killed when the original's dies), so the scripts' kill counts can follow the original's.",
        deaths.len(),
        deaths.len() - recorded,
    );
    let _ = writeln!(
        report,
        "
Props (T09-084): {props_placed} placed, {props_with_health} with health from their model, {} left in the end; {props_broken} of the level entities the original deleted close to its player were our props and were broken (their death spawners fire).",
        session.gameplay().prop_count(),
    );
    if let Some(chapter) = &chapter_name {
        let _ = writeln!(
            report,
            "
Our level was started at chapter `{chapter}` ({chapter_source}), and run for the {pre_roll:.2} s the original had run before the recording, our player walking a straight line from the chapter's start to the original's first position. The boot rule left {} earlier-chapter entities (placed enemies, pickups, detector areas) shut down.",
            session.gameplay().chapter_shut_down_count()
        );
        let _ = writeln!(
            report,
            "The original had killed {} of the level's {} enemies before the recording; the demo does not say which, nor what the level's scripts had done.

Start state: {}",
            tl.game.unwrap_or_default().kills,
            tl.game.unwrap_or_default().kills_total,
            if reconciled.is_empty() {
                "every enemy of ours within the streaming distance of the player was also listed by the original in its first frames.".to_string()
            } else {
                format!(
                    "the original lists fewer enemies near the player in its first frames than the pre-roll left standing, so {} were killed before the first step as if the original's player had killed them already (they count as kills for the spawners and scripts).",
                    reconciled.join(", ")
                )
            }
        );
        let _ = writeln!(
            report,
            "The nearest chapters to that position: {}.",
            nearest_chapters
                .iter()
                .map(|(n, d)| format!("`{n}` {d:.0} units"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    let enemies = ours
        .iter()
        .filter(|e| role_of(e.params.as_deref()) == Role::Enemy);
    let _ = writeln!(
        report,
        "
Of the {} enemies we saw alive, {} ran their real `.cb` behaviour (bands, weighted actions, the band's own think period) and the rest the two-band melee/shoot stand-in.",
        enemies.clone().count(),
        enemies.filter(|e| e.brain).count()
    );
    let _ = writeln!(
        report,
        "
{}",
        heights.describe()
    );
    report.push_str(&demo_pickups::section(&steps, &taken));
    report.push_str(&scripts_section(session.gameplay()));
    for (file, text) in [
        ("steps.csv", &steps),
        ("pickups.csv", &demo_pickups::csv(&taken)),
        ("original_entities.csv", &orig_csv),
        ("our_entities.csv", &ours_csv),
        ("our_events.csv", &events),
        ("spawners.csv", &spawners_csv(session.gameplay())),
        ("report.md", &report),
    ] {
        std::fs::write(out.join(file), text).map_err(|e| format!("{file}: {e}"))?;
    }
    Ok(report)
}

/// What [`prepare`] sets up: the level of a demo loaded and run up to the recording's first step, the
/// way `--demo-compare` and `--demo-view` both start.
pub(crate) struct Prepared {
    /// The mounted install (the viewer loads puppet models from it).
    pub vfs: Box<dyn Vfs + Send + Sync>,
    /// The demo's world path.
    pub world: String,
    /// Our session, with gameplay entities, enemy attacks, kill scores and level scripts, started at
    /// the chapter the original was playing and rolled forward to the recording's first step.
    pub session: PlaySession,
    /// The chapter the level was started at.
    pub chapter_name: Option<String>,
    /// Why that chapter (the report says it).
    pub chapter_source: &'static str,
    /// The three chapters nearest the original player's first position, with their distances: how
    /// sure the choice above is.
    pub nearest_chapters: Vec<(String, f32)>,
    /// The enemies of ours near the player that the original did not list at the start and that
    /// were killed as if its player had killed them already (`kind xN`, [`reconcile_start`]).
    pub reconciled: Vec<String>,
    /// How many seconds the original had run before the recording (our session ran as long).
    pub pre_roll: f32,
    /// The named events our scripts received during the pre-roll (`our_events.csv` rows).
    pub events: String,
}

/// Load the demo's level into a [`PlaySession`], start it at the chapter the recording names (or the
/// one nearest the original player's first position) and run the pre-roll (see the module docs and the report text for why).
///
/// # Errors
/// When the demo has no world or player, or the level cannot be read or loaded.
pub(crate) fn prepare(demo: &Demo, tl: &mut Timeline, data: &Path) -> Result<Prepared, String> {
    let world = demo
        .world()
        .ok_or("the demo has no connect response")?
        .to_string();
    let vfs = ss2_vfs::mount_install(data).map_err(|e| e.to_string())?;
    let wld = VfsPath::new(&world).map_err(|e| e.to_string())?;
    let wld_bytes = vfs.read(&wld).map_err(|e| format!("{world}: {e}"))?;
    let options = LoadOptions {
        max_texture_size: 4,
        ..LoadOptions::default()
    };
    let scene =
        load_level(&vfs, &wld, &options, &mut |_| {}).map_err(|e| format!("{world}: {e}"))?;
    let physics = build_static(&scene).map_err(|e| format!("{world}: collision: {e}"))?;
    let mut session = PlaySession::new(Arc::new(scene), physics);
    // The recorded game's own settings (T09-791). `SS2_DEMO_ENEMIES` plays another enemy multiplier (T09-782).
    play_with_settings(&mut session, tl.game.unwrap_or_default());
    play_with_enemies(
        &mut session,
        std::env::var("SS2_DEMO_ENEMIES").ok().as_deref(),
    );
    session.load_difficulty_table(&vfs);
    session
        .spawn_gameplay_entities(&wld_bytes)
        .map_err(|e| format!("{world}: entities: {e}"))?;
    resolve_placed_puppets(tl, session.gameplay());
    session.resolve_enemy_attacks(&vfs);
    session.resolve_kill_scores(&vfs);
    // The level's limit of enemies at once and its spawner tweaks, as a played level has them (T09-791).
    session.load_spawner_tweaks(&vfs, level_id(&world));
    session.resolve_macro_files(&vfs);
    session.respawn();
    session.gameplay_mut().set_event_log(true);
    let mut events = String::from(
        "t_s,event,object
",
    );

    let player = tl.player().ok_or("the demo has no player puppet")?;
    // Where the recording names no chapter: its player starts next to the chapter's start point,
    // so the chapter nearest the player's first recorded position stands for it.
    let first_position = tl
        .step_times
        .iter()
        .find_map(|&t| player.position_at(t))
        .map(Vec3::from);
    let mut by_distance: Vec<(EntityId, f32)> = first_position
        .map(|p| {
            let world = session.gameplay();
            world
                .chapter_chain()
                .into_iter()
                .filter_map(|c| Some((c, (world.chapter_position(c)? - p).length())))
                .collect()
        })
        .unwrap_or_default();
    by_distance.sort_by(|a, b| a.1.total_cmp(&b.1));
    let forced = std::env::var("SS2_DEMO_CHAPTER").ok();
    // T09-110: the player puppet names its current chapter; the nearest one stands in only when
    // the stream does not.
    let recorded = tl.chapter.and_then(|level_id| {
        let world = session.gameplay();
        world.chapter_chain().into_iter().find(|&c| {
            matches!(
                world.model().get(c, "serial"),
                Ok(ss2_sim::PropertyValue::U32(serial)) if serial == level_id
            )
        })
    });
    let chapter = forced
        .as_deref()
        .and_then(|n| {
            by_distance
                .iter()
                .find(|(c, _)| session.gameplay().entity_name(*c) == Some(n))
                .map(|&(c, _)| c)
        })
        .or(recorded)
        .or_else(|| by_distance.first().map(|&(c, _)| c));
    let chapter_source = if forced.is_some() {
        "named by SS2_DEMO_CHAPTER, or the fallback of a name no chapter has"
    } else if recorded.is_some() {
        "the one the recording says the player was in"
    } else {
        "the chapter nearest the original player's first position; the recording names none"
    };
    let nearest_chapters: Vec<(String, f32)> = by_distance
        .iter()
        .take(40)
        .map(|&(c, d)| {
            (
                session.gameplay().entity_name(c).unwrap_or("?").to_string(),
                d,
            )
        })
        .collect();
    let chapter_name = chapter.map(|c| {
        session.gameplay_mut().set_start_chapter(c);
        session.gameplay().entity_name(c).unwrap_or("?").to_string()
    });
    // The pre-roll: the original had already run its level for the join snapshot's time when the
    // recording started, and what its player did then is not in the demo. Our player walks a
    // straight line from the chapter's start to the first recorded position over that time, so
    // the detector areas on the way fire and the enemies they start are there at the first step.
    let idle = PlayInput::default();
    let pre_roll = to_seconds(tl.start_time) as f32;
    if let (Some(c), Some(to)) = (chapter, first_position)
        && pre_roll > 0.0
    {
        let from = session.gameplay().chapter_position(c).unwrap_or(to);
        let mut done = 0.0f32;
        // What the original's player did and suffered in this time is not recorded, and a straight
        // walk is no fight: the enemies of the level would wear it down and (a long pre-roll such
        // as `Demo_0006`'s 1,114 s) kill it for good, so it is topped up at every step and handed
        // over at the health and armour the recording starts with.
        let (health, armor) = first_vitals(tl);
        while done < pre_roll {
            let step = (pre_roll - done).min(MAX_DT);
            done += step;
            session.set_vitals(health, armor);
            session.teleport(from.lerp(to, done / pre_roll));
            session.update(&idle, step);
            log_events(&mut session, &mut events, f64::from(done - pre_roll));
        }
        session.set_vitals(health, armor);
    }
    let reconciled = match first_position {
        Some(at) => reconcile_start(&mut session, tl, at, streaming_distance(tl)),
        None => Vec::new(),
    };
    Ok(Prepared {
        vfs: Box::new(vfs),
        world,
        session,
        chapter_name,
        chapter_source,
        nearest_chapters,
        reconciled,
        pre_roll,
        events,
    })
}

/// How far from its player the original streamed an enemy: the farthest any enemy was ever seen from
/// the player (the original only sends entities relevant to the recorder, within their model's cull
/// distance, `docs/re/replication.md` 3.5), standing in for that distance on our side.
fn streaming_distance(tl: &Timeline) -> f32 {
    let Some(player) = tl.player() else {
        return 0.0;
    };
    tl.puppets()
        .filter(|e| e.role() == Role::Enemy)
        .flat_map(|e| e.track.iter())
        .filter_map(|(t, p)| Some((Vec3::from(*p) - Vec3::from(player.position_at(*t)?)).length()))
        .fold(0.0f32, f32::max)
}

/// What the pre-roll cannot know: which enemies the original's player killed before the recording.
/// The original streams every enemy near its player within a quarter of a second of the join
/// snapshot, so an enemy kind of which ours has more within the streaming distance of the player's
/// first position than the original lists at [`SETTLE_SECONDS`] has had the difference killed
/// already: kill that many of ours, nearest first, through the ordinary death path (the spawners
/// credit them, the level scripts count them). Returns `kind xN` for each kind touched, for the
/// report: it is the harness's one correction of our start state, and it must stay visible.
fn reconcile_start(
    session: &mut PlaySession,
    tl: &Timeline,
    at: Vec3,
    streaming: f32,
) -> Vec<String> {
    let settle = tl.start_time + (SETTLE_SECONDS * ss2_format_dem::TIME_UNITS_PER_SECOND) as i64;
    let mut listed: BTreeMap<String, usize> = BTreeMap::new();
    for e in tl
        .puppets()
        .filter(|e| e.role() == Role::Enemy && e.alive_at(settle))
    {
        *listed
            .entry(e.params_name().unwrap_or("?").to_string())
            .or_default() += 1;
    }
    let mut near: BTreeMap<String, Vec<(EntityId, f32)>> = BTreeMap::new();
    for p in session.gameplay().alive_puppets() {
        if role_of(p.params_path.as_deref()) != Role::Enemy {
            continue;
        }
        let d = (p.position - at).length();
        if d <= streaming {
            near.entry(short(p.params_path.as_deref()))
                .or_default()
                .push((p.entity, d));
        }
    }
    let mut touched = Vec::new();
    for (kind, mut ids) in near {
        let excess = ids
            .len()
            .saturating_sub(listed.get(&kind).copied().unwrap_or(0));
        ids.sort_by(|a, b| a.1.total_cmp(&b.1));
        for &(id, _) in ids.iter().take(excess) {
            if let Some(puppet) = session.gameplay_mut().puppet_mut(id) {
                // A script may have it invulnerable (a ride waiting for its rider): the original's
                // player got through that before the recording, whatever it took.
                puppet.invulnerable = false;
                puppet.receive_damage(DamageHit {
                    impulse: None,
                    amount: 1.0e9,
                    damage_type: DamageType::Piercing,
                    dealer: PLAYER_TARGET,
                    direction: Vec3::ZERO,
                    point: at,
                });
            }
        }
        if excess > 0 {
            touched.push(format!("{kind} x{excess}"));
        }
    }
    let _ = session.gameplay_mut().sync_deaths();
    touched
}

/// The player's health and armour at the recording's first step that has them (the join snapshot's
/// own values); a full-health default when the demo records none.
fn first_vitals(tl: &Timeline) -> (f32, f32) {
    let Some(player) = tl.player() else {
        return (100.0, 0.0);
    };
    let at = tl
        .step_times
        .iter()
        .copied()
        .find(|&t| player.health_at(t).is_some());
    at.map_or((100.0, 0.0), |t| {
        (
            player.health_at(t).unwrap_or(100) as f32,
            player.armor_at(t).unwrap_or(0) as f32,
        )
    })
}

/// The enemies alive per kind at the report's checkpoints: the original's / ours, and in
/// brackets how many of ours are within the original's streaming distance of the player. Read this
/// table first: the original streams nothing beyond that distance, and in its first frames only
/// part of what exists (the "first differ at 0.00 s" lines below mostly show that).
fn kinds_section(by_kind: &[(f64, BTreeMap<String, [usize; 3]>)]) -> String {
    let mut r = String::new();
    if by_kind.is_empty() {
        return r;
    }
    let kinds: std::collections::BTreeSet<&String> =
        by_kind.iter().flat_map(|(_, row)| row.keys()).collect();
    let _ = writeln!(
        r,
        "
## Enemies alive by kind

Cells: original / ours (ours within the streaming distance of the player).
"
    );
    let _ = write!(r, "| Kind |");
    for (t, _) in by_kind {
        let _ = write!(r, " {t:.1} s |");
    }
    let _ = write!(
        r,
        "
|---|"
    );
    for _ in by_kind {
        let _ = write!(r, "---|");
    }
    let _ = writeln!(r);
    let mut totals = vec![[0usize; 3]; by_kind.len()];
    for kind in kinds {
        let _ = write!(r, "| `{kind}` |");
        for (i, (_, row)) in by_kind.iter().enumerate() {
            let c = row.get(kind).copied().unwrap_or_default();
            for (k, v) in c.iter().enumerate() {
                totals[i][k] += v;
            }
            let _ = write!(r, " {} / {} ({}) |", c[0], c[1], c[2]);
        }
        let _ = writeln!(r);
    }
    let _ = write!(r, "| **all** |");
    for c in &totals {
        let _ = write!(r, " **{} / {} ({})** |", c[0], c[1], c[2]);
    }
    let _ = writeln!(r);
    r
}

/// A placed puppet the original streamed in the join snapshot is sent as its level entity id alone
/// (`docs/re/demo-format.md`: an empty create body, since every member equals the level file's):
/// no parameter file and no position. Give each its parameter file and placement from our copy of
/// the level, by that id (the placed entity's `CEntity.1`), so it counts with the other enemies
/// and is drawn where it stands. `Demo_0001`'s two such puppets are the plasma turrets next to the
/// start. Returns how many were resolved.
fn resolve_placed_puppets(tl: &mut Timeline, world: &ss2_game::entities::GameplayWorld) -> usize {
    let mut resolved = 0;
    for e in &mut tl.entities {
        let (Some(level_id), None) = (e.level_id, &e.params) else {
            continue;
        };
        if !e.class_code.is_some_and(ss2_format_dem::classes::is_puppet) {
            continue;
        }
        let Some(ours) = world.alive_puppets().find(|p| {
            matches!(
                world.model().get(p.entity, "serial"),
                Ok(ss2_sim::PropertyValue::U32(serial)) if serial == level_id
            )
        }) else {
            continue;
        };
        e.params = ours.params_path.clone();
        let at = ours.position.to_array();
        e.state.position = at.map(Some);
        if e.track.is_empty() {
            e.track.push((e.created_at, at));
        }
        resolved += 1;
    }
    resolved
}

/// One enemy death of the original to mirror on ours.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Death {
    /// When it died or vanished, in the demo's time units.
    pub at: i64,
    /// Its parameter file's short name.
    pub kind: String,
    /// Where it was last seen.
    pub position: Vec3,
}

/// How far from the player an enemy can vanish without dying and still count as dead, as a share
/// of the streaming distance. The original deletes an enemy that leaves the player's relevance
/// (right at the streaming distance: `Demo_0003`'s cars go at 349 of 349 units, a far-off
/// `Fighter02_Mental` at 500 of 500) and one that dies; a kamikaze that blows up, or a tank that
/// the player finishes, is gone with its health not yet at 0 in the last state sent, but always
/// close to the player: 8 to 103 units in the three demos with a streaming distance of 130 to
/// 500, at most 0.31 of it. The one helicopter that flies off (0.49) stays alive.
const VANISH_SHARE: f32 = 0.35;

/// Every enemy death of the recording to mirror, in time order: the recorded deaths (health 0) and
/// the enemies that vanished close to the player ([`VANISH_SHARE`]), which the spawners and the
/// level scripts count as dead all the same (`OneKilled`).
pub(crate) fn recorded_deaths(tl: &Timeline) -> Vec<Death> {
    let streaming = streaming_distance(tl);
    let player = tl.player();
    let mut out = Vec::new();
    for e in tl.puppets().filter(|e| e.role() == Role::Enemy) {
        let last_seen = |at: i64| {
            e.track
                .iter()
                .rev()
                .find(|(t, _)| *t <= at)
                .or(e.track.first())
                .map(|(_, p)| Vec3::from(*p))
        };
        let (at, position) = match (e.died_at, e.deleted_at) {
            (Some(d), _) => (d, last_seen(d)),
            (None, Some(d)) => {
                let close = last_seen(d)
                    .zip(player.and_then(|p| p.position_at(d)))
                    .is_some_and(|(seen, at)| {
                        (seen - Vec3::from(at)).length() <= streaming * VANISH_SHARE
                    });
                if !close {
                    continue;
                }
                (d, last_seen(d))
            }
            (None, None) => continue,
        };
        if let Some(position) = position {
            out.push(Death {
                at,
                kind: e.params_name().unwrap_or("?").to_string(),
                position,
            });
        }
    }
    out.sort_by_key(|d| d.at);
    out
}

/// The original's enemy deaths in `(since, until]` ([`recorded_deaths`]): kill our nearest live
/// enemy of the same parameter file to where each died. The replay never shoots, and level scripts
/// count kills (`On (20 times (event(Spawner.OneKilled)))`), so without this every kill-driven
/// spawn of the original is missing. Returns how many were mirrored.
pub(crate) fn mirror_deaths(
    session: &mut PlaySession,
    deaths: &[Death],
    since: i64,
    until: i64,
) -> usize {
    let mut mirrored = 0;
    for death in deaths.iter().filter(|d| d.at > since && d.at <= until) {
        let (kind, at) = (death.kind.as_str(), death.position);
        let victim = session
            .gameplay()
            .alive_puppets()
            .filter(|p| short(p.params_path.as_deref()) == kind)
            .map(|p| (p.entity, (p.position - at).length()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        if let Some(puppet) = victim.and_then(|id| session.gameplay_mut().puppet_mut(id)) {
            // The original's death happened, whatever our script state says about invulnerability.
            puppet.invulnerable = false;
            puppet.receive_damage(DamageHit {
                impulse: None,
                amount: 1.0e9,
                damage_type: DamageType::Piercing,
                dealer: PLAYER_TARGET,
                direction: Vec3::ZERO,
                point: at,
            });
            mirrored += 1;
        }
    }
    // Settle the deaths now: the spawners credit them and the scripts count them (`OneKilled`).
    let _ = session.gameplay_mut().sync_deaths();
    mirrored
}

/// A level entity the original deleted during the recording, which may be one of our props that
/// it broke (T09-084).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Deleted {
    /// When it was deleted, in the demo's time units.
    pub at: i64,
    /// Its id in the level file (`CEntity.1`).
    pub serial: u32,
    /// Where the original's player was then.
    pub player: Option<Vec3>,
}

/// Every level entity of the recording that was deleted, in time order (the recording does not
/// say which of them are props: [`mirror_prop_breaks`] matches them against ours).
pub(crate) fn recorded_deletions(tl: &Timeline) -> Vec<Deleted> {
    let player = tl.player();
    let mut out: Vec<Deleted> = tl
        .entities
        .iter()
        .filter(|e| e.role() == Role::Other)
        .filter_map(|e| {
            let (serial, at) = (e.level_id?, e.deleted_at?);
            Some(Deleted {
                at,
                serial,
                player: player.and_then(|p| p.position_at(at)).map(Vec3::from),
            })
        })
        .collect();
    out.sort_by_key(|d| d.at);
    out
}

/// Break our prop for each entity the original deleted in `(since, until]` that is one of ours and
/// was within [`VANISH_SHARE`] of `streaming` units of its player (a prop the original streamed
/// out of relevance is not a broken one): the replay never shoots, so a crate that hid a death
/// spawner's spawnee (`Demo_0001`'s `Lizard`) would never open. Returns how many were broken.
pub(crate) fn mirror_prop_breaks(
    session: &mut PlaySession,
    deleted: &[Deleted],
    streaming: f32,
    since: i64,
    until: i64,
) -> usize {
    let mut broken = 0;
    for d in deleted.iter().filter(|d| d.at > since && d.at <= until) {
        let world = session.gameplay();
        let Some(id) = world.prop_by_serial(d.serial) else {
            continue;
        };
        let close = match (d.player, world.prop(id)) {
            (Some(player), Some(prop)) => {
                (prop.position - player).length() <= streaming * VANISH_SHARE
            }
            _ => false,
        };
        if close && session.gameplay_mut().break_prop(id, false) {
            broken += 1;
        }
    }
    if broken > 0 {
        // Settle the breaks now: the death spawners fire and their spawnees exist at once.
        let _ = session.gameplay_mut().sync_deaths();
    }
    broken
}

/// Append the named events our scripts received since the last call to `events` at time `secs`.
pub(crate) fn log_events(session: &mut PlaySession, events: &mut String, secs: f64) {
    for (event, object) in session.gameplay_mut().take_event_log() {
        let world = session.gameplay();
        let name = object.map_or_else(String::new, |o| {
            world
                .entity_name(o)
                .map_or_else(|| format!("#{}", o.index()), str::to_string)
        });
        let _ = writeln!(events, "{secs:.4},{event},{name}");
    }
}

/// Every spawner of the level with its design numbers and what it did over the run
/// (`spawners.csv`): the first thing to read when an enemy of the original has no counterpart
/// in ours, or the other way round.
fn spawners_csv(world: &ss2_game::entities::GameplayWorld) -> String {
    let mut csv = String::from(
        "id,name,template,x,y,z,group,total,delay_initial,delay_single,delay_group,delay_death,limit_type,run,spawned,killed
",
    );
    for s in world.spawner_infos() {
        let name = world.entity_name(s.entity).unwrap_or("");
        let _ = writeln!(
            csv,
            "{},{name},{},{:.2},{:.2},{:.2},{},{},{:.2},{:.2},{:.2},{:.2},{},{},{},{}",
            s.entity.index(),
            short(s.template_params.as_deref()),
            s.position.x,
            s.position.y,
            s.position.z,
            s.group,
            s.total,
            s.delay_initial,
            s.delay_single,
            s.delay_group,
            s.delay_death,
            s.limit_type,
            s.kind.as_deref().unwrap_or(""),
            s.spawned,
            s.killed,
        );
    }
    csv
}

/// What our level scripts did over the run: the script commands our macro host could not perform
/// (the likeliest reason a scripted spawn never fires) and how many spawners are running.
fn scripts_section(world: &ss2_game::entities::GameplayWorld) -> String {
    let mut r = String::new();
    let macros = world.macros();
    let _ = writeln!(
        r,
        "\n## Our level scripts\n\n- {} macro instances, {} statements run; {} of {} spawners running.",
        macros.instance_count(),
        macros.executed(),
        world.running_spawner_count(),
        world.spawner_count(),
    );
    let mut unsupported: Vec<_> = macros.unsupported().iter().collect();
    unsupported.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    if unsupported.is_empty() {
        let _ = writeln!(r, "- Every script command met was performed.");
    } else {
        let _ = writeln!(
            r,
            "- Script commands met but not performed (times): {}.",
            unsupported
                .iter()
                .map(|(k, v)| format!("`{k}` {v}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    r
}

/// What happened to the player's health on one side, from a per-step series `(time, health, armour)`.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Vitals {
    /// First and last health seen.
    pub first: Option<f64>,
    pub last: Option<f64>,
    /// The lowest health seen.
    pub lowest: Option<f64>,
    /// The sum of every drop of health between two steps (a rise, a pickup or a respawn, is not subtracted).
    pub health_lost: f64,
    /// The sum of every drop of armour between two steps.
    pub armor_lost: f64,
    /// The highest armour seen.
    pub armor_peak: f64,
    /// When health first dropped.
    pub first_hit: Option<f64>,
    /// How many times health went from above 0 to 0 or less.
    pub deaths: u32,
}

/// Fold a series of `(time, health, armour)` into [`Vitals`]; a step without a health (the original had not sent one
/// yet) is skipped.
pub(crate) fn vitals_of(series: impl IntoIterator<Item = (f64, Option<f64>, f64)>) -> Vitals {
    let mut v = Vitals::default();
    let mut prev: Option<(f64, f64)> = None;
    for (t, health, armor) in series {
        let Some(health) = health else { continue };
        v.first.get_or_insert(health);
        v.last = Some(health);
        v.lowest = Some(v.lowest.map_or(health, |l| l.min(health)));
        v.armor_peak = v.armor_peak.max(armor);
        if let Some((ph, pa)) = prev {
            if health < ph {
                v.health_lost += ph - health;
                v.first_hit.get_or_insert(t);
            }
            if armor < pa {
                v.armor_lost += pa - armor;
                v.first_hit.get_or_insert(t);
            }
            if ph > 0.0 && health <= 0.0 {
                v.deaths += 1;
            }
        }
        prev = Some((health, armor));
    }
    v
}

fn describe_vitals(side: &str, v: &Vitals) -> String {
    let (Some(first), Some(last), Some(lowest)) = (v.first, v.last, v.lowest) else {
        return format!(
            "- {side}: no health recorded.
"
        );
    };
    let hit = v.first_hit.map_or("never hurt".to_string(), |t| {
        format!("first hurt at {t:.2} s")
    });
    format!(
        "- {side}: health {first:.0} to {last:.0} (lowest {lowest:.0}); **damage taken {:.0}** health and {:.0} armour (armour peak {:.0}); {hit}; health reached 0 {} time(s).
",
        v.health_lost, v.armor_lost, v.armor_peak, v.deaths
    )
}

/// The player section of the report: damage taken on each side, from the per-step table's health columns.
fn player_section(steps: &str) -> String {
    let mut original = Vec::new();
    let mut ours = Vec::new();
    for line in steps.lines().skip(1) {
        let c: Vec<&str> = line.split(',').collect();
        let t: f64 = c.first().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let num = |i: usize| c.get(i).and_then(|v| v.parse::<f64>().ok());
        original.push((t, num(16), num(17).unwrap_or(0.0)));
        ours.push((t, num(14), 0.0));
    }
    format!(
        "
## Player

Health over the recording (the original's from the demo's player puppet, ours from our session while the player never fires and enemies attack it):

{}{}",
        describe_vitals("Original", &vitals_of(original)),
        describe_vitals("Ours", &vitals_of(ours)),
    )
}

/// The report: totals, the enemy types on each side, and the first divergences.
fn report(
    name: &str,
    world: &str,
    tl: &Timeline,
    ours: &[Ours],
    steps: &str,
    relevance: f32,
    by_kind: &[(f64, BTreeMap<String, [usize; 3]>)],
) -> String {
    let mut r = String::new();
    let enemies: Vec<_> = tl.puppets().filter(|e| e.role() == Role::Enemy).collect();
    let our_enemies: Vec<_> = ours
        .iter()
        .filter(|e| role_of(e.params.as_deref()) == Role::Enemy)
        .collect();
    let _ = writeln!(r, "# Demo comparison: {name}\n");
    let _ = writeln!(
        r,
        "- Level: `{world}`; {:.2} s, {} original steps.",
        tl.seconds(tl.end_time),
        tl.step_times.len()
    );
    let _ = writeln!(
        r,
        "- Original: {} enemies appeared ({} in the join snapshot, {} later), {} died, {} were deleted; {} NPCs.",
        enemies.len(),
        enemies.iter().filter(|e| e.in_snapshot).count(),
        enemies.iter().filter(|e| !e.in_snapshot).count(),
        enemies.iter().filter(|e| e.died_at.is_some()).count(),
        enemies.iter().filter(|e| e.deleted_at.is_some()).count(),
        tl.puppets().filter(|e| e.role() == Role::Npc).count(),
    );
    let _ = writeln!(
        r,
        "- The recording starts {:.2} s into the original's level (its clock at the join snapshot); our level runs that long first (below).",
        to_seconds(tl.start_time)
    );
    let game = tl.game.unwrap_or_default();
    let _ = writeln!(
        r,
        "- The recorded game: difficulty {} (1 Tourist to 5 Serious), enemy multiplier {} (-1: not chosen), enemy max multiplier {} %, extra enemy strength {} %. Ours is played with the same.",
        game.difficulty,
        game.enemy_multiplier,
        game.enemy_max_multiplier,
        game.extra_enemy_strength
    );
    let _ = writeln!(
        r,
        "- Ours: {} enemies seen alive ({} at the start), {} gone before the end; {} NPCs.",
        our_enemies.len(),
        our_enemies
            .iter()
            .filter(|e| e.first_seen <= tl.seconds(tl.step_times[0]) + 1e-9)
            .count(),
        our_enemies.iter().filter(|e| e.died.is_some()).count(),
        ours.iter()
            .filter(|e| role_of(e.params.as_deref()) == Role::Npc)
            .count(),
    );
    let _ = writeln!(
        r,
        "- Our player is placed on the original's path each step and never fires; the original's recorded enemy deaths are mirrored (below).\n"
    );

    // Enemy types: count and first appearance per side.
    let mut types: BTreeMap<String, [(usize, Option<f64>); 2]> = BTreeMap::new();
    for e in &enemies {
        let k = e.params_name().unwrap_or("?").to_string();
        let s = &mut types.entry(k).or_default()[0];
        s.0 += 1;
        let t = tl.seconds(e.created_at);
        s.1 = Some(s.1.map_or(t, |x: f64| x.min(t)));
    }
    for e in &our_enemies {
        let s = &mut types.entry(short(e.params.as_deref())).or_default()[1];
        s.0 += 1;
        s.1 = Some(s.1.map_or(e.first_seen, |x: f64| x.min(e.first_seen)));
    }
    let _ = writeln!(
        r,
        "## Enemy types\n\n| Parameter file | Original: count, first seen (s) | Ours: count, first seen (s) |\n|---|---|---|"
    );
    let fmt = |(n, t): (usize, Option<f64>)| {
        t.map_or_else(|| "0".to_string(), |t| format!("{n}, {t:.2}"))
    };
    for (k, [o, u]) in &types {
        let _ = writeln!(r, "| `{k}` | {} | {} |", fmt(*o), fmt(*u));
    }

    r.push_str(&kinds_section(by_kind));

    // First divergences from the per-step table.
    let _ = writeln!(r, "\n## First divergences\n");
    let mut first_count = None;
    let mut first_appear = None;
    let mut first_far = None;
    let mut first_near = None;
    let mut max_gap = (0i64, 0.0f64);
    // Mean gaps, ours minus the original, over the steps after the original's first frames (it
    // streams what exists over about a quarter of a second, so earlier steps are not a count).
    let (mut gap_all, mut gap_near, mut gap_steps) = (0.0f64, 0.0f64, 0u32);
    for line in steps.lines().skip(1) {
        let c: Vec<&str> = line.split(',').collect();
        let t: f64 = c[0].parse().unwrap_or(0.0);
        let drop: f32 = c[7].parse().unwrap_or(0.0);
        let (oa, ua): (i64, i64) = (c[8].parse().unwrap_or(0), c[9].parse().unwrap_or(0));
        let (op, up): (i64, i64) = (c[12].parse().unwrap_or(0), c[13].parse().unwrap_or(0));
        if first_count.is_none() && oa != ua {
            first_count = Some((t, oa, ua));
        }
        if first_appear.is_none() && op != up {
            first_appear = Some((t, op, up));
        }
        if first_far.is_none() && drop > 0.5 {
            first_far = Some((t, drop));
        }
        let near: i64 = c.get(15).and_then(|v| v.parse().ok()).unwrap_or(0);
        if first_near.is_none() && near != oa {
            first_near = Some((t, oa, near));
        }
        if t >= SETTLE_SECONDS {
            gap_all += (ua - oa) as f64;
            gap_near += (near - oa) as f64;
            gap_steps += 1;
        }
        if (oa - ua).abs() > max_gap.0.abs() {
            max_gap = (oa - ua, t);
        }
    }
    if let Some((t, o, u)) = first_count {
        let _ = writeln!(
            r,
            "- **Enemies alive** first differ at **{t:.2} s**: the original has {o} alive, ours {u}."
        );
    } else {
        let _ = writeln!(r, "- Enemies alive never differ.");
    }
    if max_gap.0 != 0 {
        let (gap, at) = max_gap;
        let side = if gap > 0 { "more" } else { "fewer" };
        let _ = writeln!(
            r,
            "- Largest gap: at {at:.2} s the original has {} {side} enemies alive than ours.",
            gap.abs()
        );
    }
    if gap_steps > 0 {
        let n = f64::from(gap_steps);
        let _ = writeln!(
            r,
            "- **Mean enemies-alive gap** (ours minus original, from {SETTLE_SECONDS} s on): {:+.2} counting all of ours, {:+.2} counting those within the streaming distance of the player.",
            gap_all / n,
            gap_near / n
        );
    }
    if let Some((t, o, u)) = first_near {
        let _ = writeln!(
            r,
            "- Counting only our enemies within {relevance:.0} units of the player (the farthest the original ever streamed an enemy from its player: the original only sends relevant entities), they first differ at **{t:.2} s**: original {o}, ours {u}."
        );
    }
    if let Some((t, o, u)) = first_appear {
        let _ = writeln!(
            r,
            "- **Enemies appeared so far** first differ at **{t:.2} s**: original {o}, ours {u}."
        );
    }
    if let Some((t, d)) = first_far {
        let _ = writeln!(
            r,
            "- **Ground**: placed on the original's path, our player first drops {d:.2} units within one step at {t:.2} s (our ground or collision is lower there, or missing)."
        );
    } else {
        let _ = writeln!(
            r,
            "- **Ground**: placed on the original's path, our player never drops more than 0.5 units within a step: our ground holds the whole path."
        );
    }
    // Per-type spawn timing: for each enemy type present on both sides, first appearance difference.
    let mut timing = Vec::new();
    for (k, [o, u]) in &types {
        if let (Some(a), Some(b)) = (o.1, u.1) {
            timing.push((b - a, k.clone(), a, b));
        }
    }
    timing.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (d, k, a, b) in timing.iter().filter(|x| x.0.abs() > 1.0) {
        let _ = writeln!(
            r,
            "- `{k}` first appears at {b:.2} s in ours vs {a:.2} s in the original ({d:+.2} s)."
        );
    }
    let only_orig: Vec<_> = types
        .iter()
        .filter(|(_, [o, u])| o.0 > 0 && u.0 == 0)
        .map(|(k, _)| k.as_str())
        .collect();
    let only_ours: Vec<_> = types
        .iter()
        .filter(|(_, [o, u])| o.0 == 0 && u.0 > 0)
        .map(|(k, _)| k.as_str())
        .collect();
    if !only_orig.is_empty() {
        let _ = writeln!(r, "- Only in the original: {}.", only_orig.join(", "));
    }
    if !only_ours.is_empty() {
        let _ = writeln!(r, "- Only in ours: {}.", only_ours.join(", "));
    }
    r.push_str(&player_section(steps));
    let _ = writeln!(
        r,
        "\nFiles: `steps.csv` (one row per original step), `original_entities.csv`, `our_entities.csv`."
    );
    r
}

/// The id of the level whose world is at `world`: the folder it lies in.
fn level_id(world: &str) -> &str {
    let mut parts = world.rsplit('/');
    let file = parts.next().unwrap_or(world);
    parts.next().unwrap_or(file)
}

/// Give the session the difficulty and the enemy settings the demo was recorded with.
fn play_with_settings(session: &mut PlaySession, game: GameInfo) {
    let rules = session.game_mode_mut().rules_mut();
    let mut toggles = *rules.toggles();
    toggles.enemy_multiplier = game.enemy_multiplier;
    toggles.enemy_max_multiplier = game.enemy_max_multiplier;
    toggles.extra_enemy_strength = game.extra_enemy_strength;
    rules.set_toggles(toggles);
    // The original counts from 1 (Tourist); 0 is none.
    let level = u8::try_from(game.difficulty - 1).ok();
    if let Some(difficulty) = level.and_then(Difficulty::from_index) {
        session.set_difficulty(difficulty);
    }
}

/// Give the session the "enemy multiplier" that `times` names (the value of `SS2_DEMO_ENEMIES`); without a value, or
/// with one that is no number, the game keeps its own.
fn play_with_enemies(session: &mut PlaySession, times: Option<&str>) {
    let Some(times) = times.and_then(|v| v.trim().parse().ok()) else {
        return;
    };
    let rules = session.game_mode_mut().rules_mut();
    let mut toggles = *rules.toggles();
    toggles.enemy_multiplier = times;
    rules.set_toggles(toggles);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T09-782: `SS2_DEMO_ENEMIES` reaches the rules the spawners read; anything but a number changes nothing.
    #[test]
    fn the_recorded_enemy_multiplier_is_played_with() {
        let mut session = PlaySession::new(
            Arc::new(ss2_world::scene::LevelScene::test_room()),
            ss2_physics::query::QueryWorld::new(),
        );
        let multiplier = |s: &mut PlaySession| s.game_mode_mut().rules_mut().enemy_multiplier(1);
        let own = multiplier(&mut session);
        for nothing in [None, Some(""), Some("many")] {
            play_with_enemies(&mut session, nothing);
            assert_eq!(multiplier(&mut session), own, "{nothing:?}");
        }
        play_with_enemies(&mut session, Some("3"));
        assert_eq!(multiplier(&mut session), 3);
    }

    /// T09-791: the replay is played with the difficulty and the enemy settings of the recording.
    #[test]
    fn the_settings_of_the_recording_are_played_with() {
        let mut session = PlaySession::new(
            Arc::new(ss2_world::scene::LevelScene::test_room()),
            ss2_physics::query::QueryWorld::new(),
        );
        play_with_settings(
            &mut session,
            GameInfo {
                difficulty: 4,
                enemy_multiplier: 4,
                enemy_max_multiplier: 50,
                ..GameInfo::default()
            },
        );
        let rules = session.game_mode_mut().rules_mut();
        assert_eq!(rules.difficulty(), Difficulty::Hard);
        assert_eq!(rules.enemy_multiplier(1), 4);
        assert_eq!(rules.toggles().enemy_max_multiplier, 50);
        assert_eq!(level_id("Content/Levels/1_4_City/1_4_City.wld"), "1_4_City");
        assert_eq!(level_id("Lone.wld"), "Lone.wld");
    }

    #[test]
    fn damage_taken_sums_the_drops_and_counts_deaths() {
        let v = vitals_of([
            (0.0, Some(100.0), 20.0),
            (1.0, Some(80.0), 20.0),
            (2.0, Some(90.0), 0.0),
            (3.0, Some(40.0), 0.0),
            (4.0, Some(0.0), 0.0),
            (5.0, Some(100.0), 0.0),
            (6.0, None, 0.0),
        ]);
        assert_eq!(v.first, Some(100.0));
        assert_eq!(v.last, Some(100.0));
        assert_eq!(v.lowest, Some(0.0));
        assert_eq!(
            v.health_lost,
            20.0 + 50.0 + 40.0,
            "a rise is not subtracted"
        );
        assert_eq!(v.armor_lost, 20.0);
        assert_eq!(v.armor_peak, 20.0);
        assert_eq!(v.first_hit, Some(1.0));
        assert_eq!(v.deaths, 1);
        assert_eq!(vitals_of([]), Vitals::default());
    }

    #[test]
    fn the_player_section_reads_both_sides_from_the_step_table() {
        // columns 14 (ours) and 16, 17 (original); the rest are not read
        let row = |t: f64, ours: f64, orig: &str, armor: f64| {
            format!(
                "{t},0,0,0,0,0,0,0,0,0,0,0,0,0,{ours},0,{orig},{armor}
"
            )
        };
        let mut steps = String::from(
            "header
",
        );
        steps += &row(0.0, 100.0, "100", 0.0);
        steps += &row(1.0, 70.0, "100", 0.0);
        steps += &row(2.0, 70.0, "75", 0.0);
        let text = player_section(&steps);
        assert!(text.contains("Original: health 100 to 75"), "{text}");
        assert!(text.contains("damage taken 25"), "{text}");
        assert!(text.contains("Ours: health 100 to 70"), "{text}");
        assert!(text.contains("damage taken 30"), "{text}");
        assert!(
            text.contains("first hurt at 2.00 s") && text.contains("first hurt at 1.00 s"),
            "{text}"
        );
    }
}
