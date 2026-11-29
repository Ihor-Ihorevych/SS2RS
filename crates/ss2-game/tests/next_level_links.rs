//! Data-gated (skips without `SS2_DATA_DIR`): T09-025b priority slice 1 — read each campaign
//! level's own next-level link straight from its `.wld` (the "Next Level Link" `CChapterInfoEntity`,
//! `docs/re/mechanism-classes-world-info.md` section 2: `en_strNextLevel`, the record's own `"4"`
//! member, never resolved to that name by the data's own naming pass) and check it against the
//! campaign list order `ss2_game::campaign::list::LevelList` (and `ss2-app`'s `Levels` picker)
//! already build from `ss2_vfs::levels::discover_levels` (`docs/CAMPAIGN.md`'s own "the order is
//! the numbering of the ids" rule). Run with `--nocapture` to see the table.

use ss2_game::entities::{GameplayWorld, level_id_from_next_level_path};
use ss2_vfs::Vfs;
use ss2_vfs::levels::discover_levels;

/// `1_5_city_suburbs` -> (1, 5), the same reading `campaign::data_tests::number` uses to order
/// the real install's levels.
fn number(id: &str) -> (u32, u32) {
    let mut it = id.split('_').map(|s| s.parse::<u32>().unwrap());
    (it.next().unwrap(), it.next().unwrap())
}

#[test]
fn every_level_s_next_level_link_matches_the_campaign_order() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();

    let mut ids: Vec<String> = discover_levels(&vfs)
        .unwrap()
        .into_iter()
        .filter(|l| l.has_map_type("SINGLE"))
        .map(|l| l.id)
        .collect();
    ids.sort_by_key(|id| number(id));
    assert_eq!(ids.len(), 42, "game-modes.md: 42 single-player levels");

    let mut links_found = 0;
    let mut mismatches: Vec<String> = Vec::new();
    let mut no_link: Vec<String> = Vec::new();

    for (i, id) in ids.iter().enumerate() {
        let level = discover_levels(&vfs)
            .unwrap()
            .into_iter()
            .find(|l| &l.id == id)
            .unwrap();
        let bytes = vfs.read(&level.wld).unwrap();
        let mut world = GameplayWorld::new();
        let report = world.spawn_level(&bytes).unwrap();
        assert_eq!(report.refused, 0, "{id}: every record spawns");

        // A level's own chapter chain has at most one "Next Level Link" chapter in the retail
        // data (`mechanism-classes-world-info.md`'s own worked examples); collect every one this
        // level's chapters name, in case more than one ever does.
        let own_links: Vec<&str> = world
            .player_starts()
            .iter()
            .filter_map(|p| p.next_level.as_deref())
            .collect();

        if own_links.is_empty() {
            no_link.push(id.clone());
            continue;
        }
        links_found += 1;
        let expected = ids.get(i + 1).map(String::as_str);
        for link in &own_links {
            let resolved = level_id_from_next_level_path(link);
            if resolved.as_deref() != expected {
                mismatches.push(format!(
                    "{id}: links to {link:?} (resolved {resolved:?}), campaign order says {expected:?}"
                ));
            }
        }
    }

    println!(
        "next-level links: {links_found} of {} levels have one; {} have none: {:?}",
        ids.len(),
        no_link.len(),
        no_link
    );
    for m in &mismatches {
        println!("MISMATCH: {m}");
    }

    // docs/re/mechanism-classes-world-info.md section 2.9's own count: "41 chapters with a next
    // level path" over the 59 worlds, i.e. every single-player/co-op level but the campaign's
    // very last one (`7_7_mental`, which ends the campaign and has no next-level chapter at all).
    assert_eq!(no_link, ["7_7_mental"], "only the last level has no link");
    assert_eq!(links_found, 41);
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}
