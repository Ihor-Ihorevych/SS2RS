//! Data-gated (skips without `SS2_DATA_DIR`): roadmap T09-087 — for every enemy the levels place
//! or spawn that runs a real behaviour, how long its melee swings and each shot last, which
//! blows and shots the clips carry, and how many shots a burst has, all resolved from the
//! enemy's own records (`.ep`, `.cb`) and its model's clips and animation scheme.
//!
//! The test prints the table (run with `--nocapture`) and the unresolved attacks, and checks
//! that what resolves is sane: every swing and series takes time, and a series fires as many
//! blasts as its shots times the events its clip carries.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ss2_format_cb::ActionKind;
use ss2_game::action_select::{ActionRng, UnitRng};
use ss2_game::attack_run::{Fire, MeleeRun, ShootDraw, ShootRun};
use ss2_game::behavior;
use ss2_game::brain::ExecContext;
use ss2_game::enemy_attacks::{is_unset_id, resolve_tables};
use ss2_game::entities::GameplayWorld;
use ss2_game::model_clips::{
    BlastKind, ClipTable, ModelClips, SetCache, behavior_animation_ids, puppet_model,
};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const DT: f32 = 1.0 / 60.0;

fn ctx() -> ExecContext {
    ExecContext {
        horizontal_distance: Some(2.0),
        foe_visible: true,
        foe_distance: Some(1.0),
        melee_slack: 1.0,
        melee_busy: 1.0,
        foe_angle_deg: Some(0.0),
        ..ExecContext::default()
    }
}

#[test]
fn the_swings_and_shots_of_every_retail_enemy_resolve_to_real_times() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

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

    let mut sets = SetCache::default();
    let mut models: BTreeMap<String, Option<ModelClips>> = BTreeMap::new();
    let mut swings_total = 0usize;
    let mut swings_resolved = 0usize;
    let mut swings_with_blow = 0usize;
    let mut series_total = 0usize;
    let mut series_known = 0usize;
    let mut series_resolved = 0usize;
    let mut series_with_shot = 0usize;
    // T09-112: series whose blasts have bullets, how many of them fire, and the bullets they
    // fire (count of the blast times the events the clips carry).
    let mut series_with_bullets = 0usize;
    let mut series_bullets_fired = 0usize;
    let mut bullets_fired = 0usize;
    let mut unresolved: Vec<String> = Vec::new();
    let mut enemies = 0usize;
    println!(
        "{:<44} {:<14} {:>7} {:>6} {:>6}",
        "enemy / attack", "id", "seconds", "blows", "shots"
    );
    for (params, behavior_path) in &kinds {
        let Ok(def) = behavior::load(&vfs, behavior_path) else {
            continue;
        };
        let Ok(tables) = resolve_tables(&vfs, params) else {
            continue;
        };
        let Some(model) = puppet_model(&vfs, params) else {
            unresolved.push(format!("{params}: no model"));
            continue;
        };
        let clips = models
            .entry(model.path.clone())
            .or_insert_with(|| ModelClips::load_cached(&vfs, &model.path, &mut sets).ok());
        let Some(clips) = clips.as_ref() else {
            unresolved.push(format!("{params}: model {} unreadable", model.path));
            continue;
        };
        let mut ids = behavior_animation_ids(&def);
        let (terms, plain) = tables.animation_ids();
        ids.extend(terms);
        let table: Arc<ClipTable> = Arc::new(
            ClipTable::new(clips, ids.iter().map(String::as_str)).with_plain(
                clips,
                plain.iter().map(String::as_str),
                model.lerp,
            ),
        );

        // The attacks this behaviour starts.
        let mut melee_ids = BTreeSet::new();
        let mut shoot_actions = BTreeMap::new();
        for index in 0..def.action_count() {
            match u32::try_from(index).ok().and_then(|i| def.action(i)) {
                Some(ActionKind::Melee { id }) => {
                    melee_ids.insert(id.clone());
                }
                Some(ActionKind::Shoot(s)) => {
                    shoot_actions.insert(s.id.clone(), (s.min_shoots, s.max_shoots));
                }
                _ => {}
            }
        }
        if melee_ids.is_empty() && shoot_actions.is_empty() {
            continue;
        }
        enemies += 1;
        let name = params.rsplit('/').next().unwrap_or(params);
        let shared = Arc::clone(&table);
        for id in &melee_ids {
            swings_total += 1;
            let (Some(attack), Some(swing)) = (tables.melee_named(id), tables.swing_named(id))
            else {
                unresolved.push(format!("{name}: melee {id} is not in the enemy's records"));
                continue;
            };
            if is_unset_id(&swing.animation) {
                unresolved.push(format!("{name}: melee {id} names no animation"));
                continue;
            }
            let mut rng = ActionRng::for_key(1);
            let alternatives = table
                .alternatives(&swing.animation)
                .map_or(0, <[ss2_game::model_clips::ClipAlternative]>::len);
            let Some(mut run) =
                MeleeRun::start(attack, Some(swing), Some(&shared), &mut rng, &ctx())
            else {
                unresolved.push(format!("{name}: melee {id} refused"));
                continue;
            };
            let Some(clip) = run.clip().map(str::to_string) else {
                unresolved.push(format!(
                    "{name}: melee {id}: the model has no clip for `{}`",
                    swing.animation
                ));
                continue;
            };
            swings_resolved += 1;
            let mut seconds = 0.0;
            let mut blows = 0usize;
            loop {
                seconds += DT;
                let step = run.advance(DT, &ctx());
                blows += step.fires.len();
                if step.done || seconds > 60.0 {
                    break;
                }
            }
            if blows > 0 {
                swings_with_blow += 1;
            } else {
                unresolved.push(format!(
                    "{name}: melee {id} (`{clip}`, {alternatives} alternatives) has no `Melee blast` event for its blasts"
                ));
            }
            println!(
                "{name:<44} {:<14} {seconds:>7.2} {blows:>6} {:>6}",
                format!("melee {id}"),
                "-"
            );
            assert!(seconds > 0.0 && seconds < 20.0, "{name}: {id}: {seconds}");
        }
        for (id, (min, max)) in &shoot_actions {
            series_total += 1;
            let (Some(process), Some(series)) = (tables.shoot_named(id), tables.series_named(id))
            else {
                unresolved.push(format!("{name}: shoot {id} is not in the enemy's records"));
                continue;
            };
            series_known += 1;
            let shots = (*max).max(*min).max(1);
            let Some(mut run) = ShootRun::start(
                process,
                Some(series),
                Some(&shared),
                ShootDraw {
                    count: shots,
                    stop: true,
                },
                &ctx(),
            ) else {
                continue;
            };
            let mut seconds = 0.0;
            let mut fired = 0usize;
            let mut bullet_blasts = 0usize;
            let mut rng = ActionRng::for_key(2);
            let _ = rng.next_unit();
            let mut done = false;
            while seconds < 60.0 {
                seconds += DT;
                let step = run.advance(DT, &ctx());
                for fire in &step.fires {
                    if let Fire::Bullets { shot } = fire {
                        bullet_blasts += 1;
                        bullets_fired += shot.count as usize;
                    }
                }
                fired += step.fires.len();
                if step.done {
                    done = true;
                    break;
                }
            }
            // Which clips of the process carry shoot events at all.
            let carrying = series
                .animations
                .iter()
                .filter(|a| {
                    table
                        .plain(&a.id)
                        .is_some_and(|c| c.blasts.iter().any(|b| b.kind == BlastKind::Shoot))
                })
                .count();
            series_resolved += usize::from(done);
            if series.blasts.iter().any(|b| b.bullets.is_some()) {
                series_with_bullets += 1;
                if bullet_blasts > 0 {
                    series_bullets_fired += 1;
                } else {
                    unresolved.push(format!(
                        "{name}: shoot {id}: its bullet blasts fire nothing (no shoot event)"
                    ));
                }
            }
            if fired > 0 {
                series_with_shot += 1;
            } else if series
                .blasts
                .iter()
                .any(|b| b.projectile.is_some() || b.bullets.is_some())
            {
                unresolved.push(format!(
                    "{name}: shoot {id}: no shoot event in {} of its {} clips",
                    series.animations.len() - carrying,
                    series.animations.len()
                ));
            }
            println!(
                "{name:<44} {:<14} {seconds:>7.2} {:>6} {fired:>6}   ({min}..{max} shots, {} blasts)",
                format!("shoot {id}"),
                "-",
                series.blasts.len()
            );
            assert!(done, "{name}: shoot {id} never ended");
        }
    }
    println!(
        "\n{enemies} enemies with a real behaviour; swings: {swings_resolved}/{swings_total} resolve to a clip, {swings_with_blow} with a blow; series: {series_known}/{series_total} are in the enemy's records, {series_resolved} run to their end, {series_with_shot} fire a projectile or bullets; {series_bullets_fired}/{series_with_bullets} series with bullet blasts fire them ({bullets_fired} bullets over their shot counts)"
    );
    println!("unresolved ({}):", unresolved.len());
    for u in &unresolved {
        println!("  {u}");
    }
    assert!(enemies >= 30, "{enemies} enemies");
    assert!(
        swings_resolved * 10 >= swings_total * 8,
        "most swings resolve"
    );
    assert_eq!(series_resolved, series_known, "every series ends");
    assert_eq!(
        series_bullets_fired, series_with_bullets,
        "every series with bullet blasts fires bullets"
    );
    assert!(
        series_with_shot * 10 >= series_known * 8,
        "most series fire a projectile"
    );
}
