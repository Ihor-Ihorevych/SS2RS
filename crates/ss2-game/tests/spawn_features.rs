//! Data-gated (skips without `SS2_DATA_DIR`): how many of the retail worlds' spawners have a
//! formation, a launcher, a multi-spawner template list, a spawn effect configuration and a
//! death-spawner link (roadmap T09-075, `docs/re/spawner-spawn-side.md`), and how many of those the
//! engine resolved into something it runs. Run with `--nocapture` to see the per-level table and
//! the totals.

use ss2_game::entities::{GameplayWorld, SpawnFeatureCounts};
use ss2_sim::{MemberKey, RecordValue};
use ss2_vfs::Vfs;

fn linked(record: &ss2_sim::Record, name: &str) -> bool {
    matches!(
        record.find(&MemberKey::named("SSpawnerEntity", name)),
        Some(RecordValue::Ref(Some(_)))
    )
}

#[test]
fn spawner_features_are_resolved_over_the_retail_worlds() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    assert!(!levels.is_empty(), "the retail install has levels");

    let mut total = SpawnFeatureCounts::default();
    let (mut linked_formations, mut linked_launchers, mut linked_death) = (0usize, 0usize, 0usize);
    let mut multi_in_data = 0usize;
    let mut origin_differs = 0usize;
    let mut death_templates = 0usize;
    for level in &levels {
        let Ok(bytes) = vfs.read(&level.wld) else {
            continue;
        };
        let Ok(records) = ss2_sim::wld_records::world_records(&bytes) else {
            continue;
        };
        let mut world = GameplayWorld::new();
        if world.spawn_level(&bytes).is_err() {
            continue;
        }
        world.resolve_spawn_effects(&vfs);
        let c = world.spawn_feature_counts();
        if c.spawners == 0 {
            continue;
        }
        for r in records.iter().filter(|r| r.class == "SSpawnerEntity") {
            linked_formations += usize::from(linked(r, "54"));
            linked_launchers += usize::from(linked(r, "32"));
        }
        for r in records.iter().filter(|r| r.class == "SMultiSpawnerEntity") {
            let _ = r;
            multi_in_data += 1;
        }
        linked_death += records
            .iter()
            .filter(|r| {
                // T09-084: a placed prop names its death spawner too (`SPropEntity`, 839 of
                // them), and the world links it like a puppet's (18 puppet records name one).
                ["SPuppetEntity", "SPropEntity"].iter().any(|owner| {
                    matches!(
                        r.find(&MemberKey::named(owner, "en_henDeathSpawner")),
                        Some(RecordValue::Ref(Some(_)))
                    )
                })
            })
            .count();
        origin_differs += world.spawner_origin_differs_from_template();
        death_templates += world.death_spawner_templates();
        println!(
            "  {:36} spawners={:4} formations={:?} launchers={:?} multi={}({}) effects={}+{} delaying={} death={}",
            level.id,
            c.spawners,
            c.formations,
            c.launchers,
            c.multi_spawners,
            c.multi_templates,
            c.inline_effects,
            c.file_effects,
            c.delaying_effects,
            c.death_spawner_links
        );
        total.spawners += c.spawners;
        for k in 0..5 {
            total.formations[k] += c.formations[k];
        }
        total.launchers[0] += c.launchers[0];
        total.launchers[1] += c.launchers[1];
        total.auto_fall += c.auto_fall;
        total.multi_spawners += c.multi_spawners;
        total.multi_templates += c.multi_templates;
        total.inline_effects += c.inline_effects;
        total.file_effects += c.file_effects;
        total.delaying_effects += c.delaying_effects;
        total.death_spawner_links += c.death_spawner_links;
    }
    println!("TOTAL auto fall down={}", total.auto_fall);
    println!(
        "TOTAL spawners={} formations (line, V, pie, rect, markers)={:?} of {linked_formations} linked; \
         launchers (cone, markers)={:?} of {linked_launchers} linked; multi-spawners with templates={} \
         ({} templates; {multi_in_data} multi-spawner entities in the data); effects inline={} file={} \
         delaying={}; death-spawner links on live puppets={} and on spawner templates={death_templates} of {linked_death} named; spawner origin differs from \
         the template's placement in {origin_differs}",
        total.spawners,
        total.formations,
        total.launchers,
        total.multi_spawners,
        total.multi_templates,
        total.inline_effects,
        total.file_effects,
        total.delaying_effects,
        total.death_spawner_links,
    );
    let formations: usize = total.formations.iter().sum();
    let launchers: usize = total.launchers.iter().sum();
    assert!(total.spawners > 3000, "the retail data has 3,783 spawners");
    assert_eq!(
        formations, linked_formations,
        "every formation a spawner names is resolved into a shape the engine places by"
    );
    assert_eq!(
        launchers, linked_launchers,
        "every launcher a spawner names is resolved"
    );
    assert_eq!(
        total.auto_fall, 717,
        "the spawners that put their spawnee on the ground (`spawner-spawn-side.md` section 9)"
    );
    assert!(total.multi_spawners > 0 && total.multi_templates >= total.multi_spawners);
    assert!(
        total.delaying_effects > 0,
        "the Materialisation and other configurations delay their spawnee"
    );
    assert_eq!(
        total.death_spawner_links + death_templates,
        linked_death,
        "every puppet and prop record that names a death spawner is linked to it, live or as a template"
    );
}

/// T09-114: the models the spawn sources play their animation on keep its release events.
#[test]
fn spawn_animations_keep_their_release_events() {
    use ss2_game::model_clips::{BlastKind, ModelClips};
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    for (model, clip, events) in [
        ("spidermech/spidermech_mum", "Spawning", 2),
        ("boss_zumzum/boss_zumzum", "Spawning", 1),
        ("tank/tank", "Tank_Spawn", 2),
    ] {
        let path = format!("content/serioussam2/models/enemies/{model}.mdl");
        let clips = ModelClips::load(&vfs, &path).unwrap();
        let (clip, _) = clips
            .clip_info(clip)
            .unwrap_or_else(|| panic!("{model}: {clip}"));
        let release: Vec<_> = clip
            .blasts
            .iter()
            .filter(|e| e.kind == BlastKind::ReleaseSpawnee)
            .collect();
        assert_eq!(release.len(), events, "{model}");
        assert!(
            release
                .iter()
                .all(|e| !e.id.is_empty() && e.seconds < clip.seconds)
        );
        println!(
            "{model}: {} {:.2} s {:?}; Spawn -> {:?}",
            clip.name,
            clip.seconds,
            release
                .iter()
                .map(|e| (&e.id, e.seconds, e.place(&e.id).is_some()))
                .collect::<Vec<_>>(),
            clips
                .resolve("Spawn")
                .alternatives
                .first()
                .map(|a| (&a.clip, a.seconds))
        );
    }
}
