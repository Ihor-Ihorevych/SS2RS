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
//! named event our level scripts received: detector areas, spawners, chapters) and `report.md`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ss2_core::math::Vec3;
use ss2_format_dem::Demo;
use ss2_format_dem::timeline::{Role, Timeline};
use ss2_game::play::{PLAYER_TARGET, PlayInput, PlaySession};
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType};
use ss2_vfs::{Vfs, VfsPath};
use ss2_world::collision::build_static;
use ss2_world::load::{LoadOptions, load_level};

/// The longest step our session takes at once; a longer gap in the demo is split.
const MAX_DT: f32 = 1.0 / 30.0;

/// Which side a puppet is on, from its parameter file path (the same folders the timeline uses).
fn role_of(params: Option<&str>) -> Role {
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

fn short(params: Option<&str>) -> String {
    let p = params.unwrap_or("?");
    let file = p.rsplit(['/', '\\']).next().unwrap_or(p);
    file.strip_suffix(".ep").unwrap_or(file).to_string()
}

/// A `Time` value in seconds.
fn to_seconds(t: i64) -> f64 {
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
    let tl = Timeline::build(&demo);
    let world = demo
        .world()
        .ok_or("the demo has no connect response")?
        .to_string();
    let name = demo_path
        .file_stem()
        .map_or_else(|| "demo".to_string(), |s| s.to_string_lossy().into_owned());
    let out = out.map_or_else(
        || PathBuf::from("demo-compare").join(&name),
        Path::to_path_buf,
    );
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;

    let vfs = ss2_vfs::mount_install(&data).map_err(|e| e.to_string())?;
    let wld = VfsPath::new(&world).map_err(|e| e.to_string())?;
    let wld_bytes = vfs.read(&wld).map_err(|e| format!("{world}: {e}"))?;
    let options = LoadOptions {
        max_texture_size: 4,
    };
    let scene =
        load_level(&vfs, &wld, &options, &mut |_| {}).map_err(|e| format!("{world}: {e}"))?;
    let physics = build_static(&scene).map_err(|e| format!("{world}: collision: {e}"))?;
    let mut session = PlaySession::new(Arc::new(scene), physics);
    session
        .spawn_gameplay_entities(&wld_bytes)
        .map_err(|e| format!("{world}: entities: {e}"))?;
    let attack_counts = session.resolve_enemy_attacks(&vfs);
    session.resolve_kill_scores(&vfs);
    session.resolve_macro_files(&vfs);
    session.respawn();
    session.gameplay_mut().set_event_log(true);
    let mut events = String::from(
        "t_s,event,object
",
    );

    let player = tl.player().ok_or("the demo has no player puppet")?;
    // The demo does not say which chapter the original was playing; its player starts the
    // recording next to that chapter's start point, so the chapter nearest the player's first
    // recorded position stands for it (all three shipped demos: within 40 units of one chapter,
    // and much farther from every other).
    let first_position = tl
        .step_times
        .iter()
        .find_map(|&t| player.position_at(t))
        .map(Vec3::from);
    let chapter = first_position.and_then(|p| {
        let world = session.gameplay();
        world
            .chapter_chain()
            .into_iter()
            .filter_map(|c| Some((c, (world.chapter_position(c)? - p).length())))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(c, _)| c)
    });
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
        while done < pre_roll {
            let step = (pre_roll - done).min(MAX_DT);
            done += step;
            session.teleport(from.lerp(to, done / pre_roll));
            session.update(&idle, step);
            log_events(&mut session, &mut events, f64::from(done - pre_roll));
        }
    }
    // The original only streams an enemy while it is relevant to the recorder (within its model's
    // cull distance, `docs/re/replication.md` 3.5): the farthest an enemy was ever seen from the
    // player stands in for that distance on our side.
    let relevance = tl
        .puppets()
        .filter(|e| e.role() == Role::Enemy)
        .flat_map(|e| e.track.iter())
        .filter_map(|(t, p)| Some((Vec3::from(*p) - Vec3::from(player.position_at(*t)?)).length()))
        .fold(0.0f32, f32::max);
    let mut ours: Vec<Ours> = Vec::new();
    let mut index = BTreeMap::new();
    let mut steps = String::from(
        "t_s,orig_x,orig_y,orig_z,our_x,our_y,our_z,our_drop,orig_enemies_alive,our_enemies_alive,orig_npcs_alive,our_npcs_alive,orig_enemies_appeared,our_enemies_appeared,our_health\n",
    );
    let mut prev_t = tl.step_times.first().copied().unwrap_or(tl.start_time);
    let mut placed: Option<[f32; 3]> = None;
    let mut mirrored = 0usize;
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
        }
        mirrored += mirror_deaths(&mut session, &tl, since, t);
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
            "{secs:.4},{:.3},{:.3},{:.3},{:.3},{:.3},{:.3},{drop:.3},{},{},{},{},{appeared_orig},{appeared_ours},{:.1},{in_range}",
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

    let mut report = report(&name, &world, &tl, &ours, &steps, relevance);
    let _ = writeln!(
        report,
        "\n{mirrored} of the original's {} enemy deaths were mirrored on ours (our nearest live enemy of the same kind is killed when the original's dies), so the scripts' kill counts can follow the original's.",
        tl.puppets()
            .filter(|e| e.role() == Role::Enemy && e.died_at.is_some())
            .count()
    );
    if let Some(chapter) = &chapter_name {
        let _ = writeln!(
            report,
            "
Our level was started at chapter `{chapter}` (the chapter nearest the original player's first position), and run for the {pre_roll:.2} s the original had run before the recording, our player walking a straight line from the chapter's start to the original's first position."
        );
    }
    let _ = writeln!(
        report,
        "
Of our {} puppets alive at load, {} resolved their own attack records and {} fell back to the shared profile; {} run their real `.cb` behaviour and {} named a `.cb` that did not load. Enemies a spawner makes later are equipped from the same resolution (the spawners' templates are resolved with the rest): of the {} enemies we ever saw alive, {} ran their real `.cb` behaviour.",
        attack_counts.resolved + attack_counts.fallback,
        attack_counts.resolved,
        attack_counts.fallback,
        attack_counts.behaviors,
        attack_counts.behaviors_missing,
        ours.iter()
            .filter(|e| role_of(e.params.as_deref()) == Role::Enemy)
            .count(),
        ours.iter()
            .filter(|e| role_of(e.params.as_deref()) == Role::Enemy && e.brain)
            .count()
    );
    report.push_str(&scripts_section(session.gameplay()));
    for (file, text) in [
        ("steps.csv", &steps),
        ("original_entities.csv", &orig_csv),
        ("our_entities.csv", &ours_csv),
        ("our_events.csv", &events),
        ("report.md", &report),
    ] {
        std::fs::write(out.join(file), text).map_err(|e| format!("{file}: {e}"))?;
    }
    Ok(report)
}

/// The original's enemies that died in `(since, until]`: kill our nearest live enemy of the same
/// parameter file to where each died. The replay never shoots, and level scripts count kills
/// (`On (20 times (event(Spawner.OneKilled)))`), so without this every kill-driven spawn of the
/// original is missing. Returns how many were mirrored.
fn mirror_deaths(session: &mut PlaySession, tl: &Timeline, since: i64, until: i64) -> usize {
    let mut mirrored = 0;
    for e in tl.puppets().filter(|e| e.role() == Role::Enemy) {
        let Some(died) = e.died_at.filter(|&d| d > since && d <= until) else {
            continue;
        };
        let Some(at) = e
            .track
            .iter()
            .rev()
            .find(|(t, _)| *t <= died)
            .or(e.track.first())
            .map(|(_, p)| Vec3::from(*p))
        else {
            continue;
        };
        let kind = e.params_name().unwrap_or("?");
        let victim = session
            .gameplay()
            .alive_puppets()
            .filter(|p| short(p.params_path.as_deref()) == kind)
            .map(|p| (p.entity, (p.position - at).length()))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(id, _)| id);
        if let Some(puppet) = victim.and_then(|id| session.gameplay_mut().puppet_mut(id)) {
            puppet.receive_damage(DamageHit {
                amount: 1.0e9,
                damage_type: DamageType::Piercing,
                dealer: PLAYER_TARGET,
                direction: Vec3::ZERO,
                point: at,
            });
            mirrored += 1;
        }
    }
    mirrored
}

/// Append the named events our scripts received since the last call to `events` at time `secs`.
fn log_events(session: &mut PlaySession, events: &mut String, secs: f64) {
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

/// The report: totals, the enemy types on each side, and the first divergences.
fn report(
    name: &str,
    world: &str,
    tl: &Timeline,
    ours: &[Ours],
    steps: &str,
    relevance: f32,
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

    // First divergences from the per-step table.
    let _ = writeln!(r, "\n## First divergences\n");
    let mut first_count = None;
    let mut first_appear = None;
    let mut first_far = None;
    let mut first_near = None;
    let mut max_gap = (0i64, 0.0f64);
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
    let _ = writeln!(
        r,
        "\nFiles: `steps.csv` (one row per original step), `original_entities.csv`, `our_entities.csv`."
    );
    r
}
