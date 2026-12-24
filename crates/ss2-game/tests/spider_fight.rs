//! Data-gated (skips without `SS2_DATA_DIR`), roadmap T09-256: the spider fight of `2_5`'s
//! chapter 7 runs on the engine's own rules. The big spider is spawned with 4000 health; when
//! it has taken enough hits its health is under 3700 and the spawner of the small spiders is
//! told to spawn its group (each further 500 points lost spawns another); a one-shot kill (the
//! census walker's) skips all of that. The script of the level does it, with `ReportDamage`,
//! `Damaged`, `macGetHealth`, `SetSpawnSource` and `SpawnGroup`.

use ss2_core::math::Vec3;
use ss2_game::ai::AiProfile;
use ss2_game::entities::GameplayWorld;
use ss2_game::projectile::{DamageHit, DamageTarget, DamageType, TargetId};
use ss2_game::triggers::GameEvent;
use ss2_physics::query::QueryWorld;
use ss2_sim::EntityId;
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

const DT: f32 = 1.0 / 20.0;

/// 25 s. The small spiders come from the big one, which first finishes the series it is shooting
/// (`docs/re/puppet-spawning.md` section 2: it becomes a spawn source only from its default
/// state; some 7 s), then lets one go 2.25 s into its spawning clip, and the next ones later.
const ALL_HAVE_COME: usize = 500;

fn step(world: &mut GameplayWorld, physics: &QueryWorld, profile: &AiProfile, at: Vec3) {
    world.sync_player(0, at, true, 100.0);
    world.think_triggers(DT, at);
    world.think_mechanisms(DT);
    let _ = world.think_spawners(DT);
    world.step_items(physics, DT);
    let _ = world.think_ai(physics, &[at], profile, DT);
    world.step_flights(physics, DT);
    world.sync_deaths();
}

#[test]
fn the_big_spider_that_loses_health_brings_the_small_ones() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let level = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .find(|l| l.id.contains("2_5"))
        .expect("the level");
    let bytes = vfs.read(&level.wld).unwrap();
    let mut world = GameplayWorld::new();
    world.spawn_level(&bytes).expect("the level spawns");
    let chapter = world
        .chapter_chain()
        .into_iter()
        .find(|&c| world.entity_name(c) == Some("Chapter007"))
        .expect("chapter 7");
    assert!(world.set_start_chapter(chapter));
    let profile = AiProfile::default();
    world.resolve_enemy_attacks(&vfs, &profile);
    world.resolve_macro_files(&vfs);
    world.resolve_animation_lengths(&vfs);
    let physics = QueryWorld::new();
    let at = world.entity_position(chapter).unwrap_or(Vec3::ZERO);
    for _ in 0..40 {
        step(&mut world, &physics, &profile, at);
    }
    // The script brings the big spider when the chapter says so.
    world.send_event_after(
        GameEvent::Named {
            name: "SpawnSpierMum".into(),
            object: Some(chapter),
        },
        0.0,
    );
    for _ in 0..80 {
        step(&mut world, &physics, &profile, at);
    }
    let big: Vec<(EntityId, f32)> = world
        .alive_puppets()
        .filter(|p| p.max_health >= 4000.0)
        .map(|p| (p.entity, p.health))
        .collect();
    let [(spider, health)] = big[..] else {
        panic!("one big spider, found {big:?}");
    };
    assert_eq!(health, 4000.0);
    let before = world.alive_puppets().count();
    let hurt = |world: &mut GameplayWorld, amount: f32| {
        let id = world
            .alive_puppets()
            .find(|p| p.entity == spider)
            .map(DamageTarget::target_id)
            .expect("a target");
        for target in world.damage_targets_mut() {
            if target.target_id() == id {
                let point = target.position();
                target.receive_damage(DamageHit {
                    impulse: None,
                    amount,
                    damage_type: DamageType::Piercing,
                    dealer: TargetId(0),
                    direction: Vec3::Y,
                    point,
                });
            }
        }
    };
    // 200 points: still at 3800, nothing comes.
    hurt(&mut world, 200.0);
    for _ in 0..40 {
        step(&mut world, &physics, &profile, at);
    }
    assert_eq!(world.alive_puppets().count(), before, "not hurt enough");
    // 200 more, 3600: the small spiders come.
    hurt(&mut world, 200.0);
    for _ in 0..ALL_HAVE_COME {
        step(&mut world, &physics, &profile, at);
    }
    let after = world.alive_puppets().count();
    assert!(after > before, "{before} -> {after}: no small spiders came");
    // The script asks again each 500 points further down (3200), not for every hit.
    hurt(&mut world, 100.0);
    for _ in 0..ALL_HAVE_COME {
        step(&mut world, &physics, &profile, at);
    }
    assert_eq!(world.alive_puppets().count(), after, "3500: not yet");
    hurt(&mut world, 400.0);
    for _ in 0..ALL_HAVE_COME {
        step(&mut world, &physics, &profile, at);
    }
    assert!(world.alive_puppets().count() > after, "3100: more come");
}
