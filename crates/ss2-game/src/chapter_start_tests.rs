use super::*;
use ss2_sim::RecordMember;

fn chapter(weapons: u32, ratio: f32) -> ChapterStart {
    ChapterStart {
        weapons,
        ammo_ratio: ratio,
        ..ChapterStart::default()
    }
}

fn keys(start: &PlayerCarry) -> Vec<u16> {
    let mut out: Vec<u16> = start.weapons.keys().map(|k| k.parse().unwrap()).collect();
    out.sort_unstable();
    out
}

#[test]
fn the_record_is_read_and_its_list_sets_the_counts() {
    let entry = |index, quantity| {
        RecordValue::Struct(vec![
            RecordMember::new("CAmmoItem", "ai_aiAmmoIndex", RecordValue::Int(index)),
            RecordMember::new("CAmmoItem", "ai_slQuantity", RecordValue::Int(quantity)),
        ])
    };
    let list = RecordValue::Struct(vec![RecordMember::new(
        "CAmmoItemContainer",
        "1",
        RecordValue::List(vec![entry(9, 30), entry(4, 0)]),
    )]);
    let c = "CChapterInfoEntity";
    let record = Record::new(1, c)
        .member(c, "en_slHealth", RecordValue::Int(150))
        .member(c, "en_slArmor", RecordValue::Int(20))
        .member(c, "en_ulWeaponsAddedToPlayer", RecordValue::Int(0b100))
        .member(c, "9", RecordValue::Float(0.25))
        .member(c, "10", RecordValue::Int(1))
        .member(c, "en_wiPreferredWeapon", RecordValue::Int(2))
        .member(c, "en_hcaiCustomAmmoItemsAddedToPlayer", list);
    assert_eq!(
        ChapterStart::read(&record),
        ChapterStart {
            health: 150,
            armor: 20,
            weapons: 0b100,
            ammo_ratio: 0.25,
            lose_weapons: true,
            preferred_weapon: Some(2),
            ammo: vec![(AmmoKind::Shells, 30), (AmmoKind::HandGrenades, 0)],
            enemies: 1,
        }
    );
    // "No preferred weapon" is stored as all ones.
    let none = Record::new(2, c).member(
        c,
        "en_wiPreferredWeapon",
        RecordValue::Int(i64::from(u32::MAX)),
    );
    assert_eq!(ChapterStart::read(&none), ChapterStart::default());
}

#[test]
fn a_level_on_its_own_gives_the_default_weapons_the_chapters_and_the_ratio_of_each_cap() {
    let start = chapter(1 << 2 | 1 << 8, 0.35).level_start(None);
    assert_eq!(keys(&start), [0, 1, 2, 8, 12]);
    // Truncated: 0.35 as a float is a little below 0.35.
    assert_eq!(ammo_in(&start, AmmoKind::Plasma), 174);
    assert_eq!(ammo_in(&start, AmmoKind::Shells), 69);
    assert_eq!(ammo_in(&start, AmmoKind::HandGrenades), 10);
    assert_eq!(ammo_in(&start, AmmoKind::Rockets), 0);

    let set = ChapterStart {
        ammo: vec![(AmmoKind::Shells, 80), (AmmoKind::HandGrenades, 0)],
        ..chapter(1 << 2, 0.25)
    };
    let start = set.level_start(None);
    assert_eq!(ammo_in(&start, AmmoKind::Shells), 80);
    assert!(!start.ammo.contains_key("HandGrenades"));
    start.validate().unwrap();
}

#[test]
fn a_level_reached_from_the_one_before_keeps_the_larger_of_both() {
    let next = ChapterStart {
        health: 100,
        armor: 50,
        ammo: vec![(AmmoKind::Shells, 80)],
        ..chapter(1 << 2, 0.5)
    };
    let carried = PlayerCarry {
        health: 160,
        armor: 10,
        preferred_weapon: Some("5".into()),
        weapons: [("5".to_string(), 1)].into(),
        ammo: [("Shells".to_string(), 150), ("Rockets".to_string(), 7)].into(),
        ..PlayerCarry::default()
    };
    let start = next.level_start(Some(&carried));
    assert_eq!((start.health, start.armor), (160, 50));
    assert_eq!(keys(&start), [0, 1, 2, 5, 12]);
    assert_eq!(ammo_in(&start, AmmoKind::Shells), 150);
    assert_eq!(ammo_in(&start, AmmoKind::Rockets), 7);
    // The ratio counts for a carried weapon too.
    assert_eq!(ammo_in(&start, AmmoKind::Bullets), 500);
    // No preferred weapon in the chapter: the one carried in stays up.
    assert_eq!(weapon_in_hand(&start), Some(5));
    let preferring = ChapterStart {
        preferred_weapon: Some(2),
        ..next
    };
    assert_eq!(
        weapon_in_hand(&preferring.level_start(Some(&carried))),
        Some(2)
    );
}

#[test]
fn a_chapter_that_loses_weapons_drops_them_but_not_their_ammunition() {
    let next = ChapterStart {
        lose_weapons: true,
        ..chapter(0, 0.25)
    };
    let carried = PlayerCarry {
        preferred_weapon: Some("6".into()),
        weapons: [("6".to_string(), 1), ("11".to_string(), 1)].into(),
        ammo: [("Rockets".to_string(), 40), ("SeriousBombs".to_string(), 1)].into(),
        ..PlayerCarry::default()
    };
    let start = next.level_start(Some(&carried));
    assert_eq!(keys(&start), [0, 1, 12]);
    assert_eq!(ammo_in(&start, AmmoKind::Rockets), 40);
    assert_eq!(ammo_in(&start, AmmoKind::SeriousBombs), 0);
    assert_eq!(start.preferred_weapon, None);
    start.validate().unwrap();
}

#[test]
fn a_death_gives_the_chapters_ammunition_for_the_weapons_held() {
    // Held: the default three and the double shotgun (3) in hand, with too much ammunition and
    // a Serious Bomb. The chapter adds the minigun (5), which a death does not give.
    let mut before = chapter(1 << 3, 1.0).level_start(None);
    before.ammo.insert("SeriousBombs".into(), 1);
    before.preferred_weapon = Some("3".into());
    let now = ChapterStart {
        health: 100,
        armor: 25,
        preferred_weapon: Some(5),
        ..chapter(1 << 5, 0.5)
    };
    let after = now.reboot(PlayerBoot::Respawn, &before, 1 << 6);
    assert_eq!((after.health, after.armor), (100, 25));
    assert_eq!(keys(&after), keys(&before));
    assert_eq!(after.preferred_weapon.as_deref(), Some("3"));
    let shells = ammo_cap(AmmoKind::Shells) / 2;
    assert_eq!(ammo_in(&after, AmmoKind::Shells), shells);
    assert_eq!(ammo_in(&after, AmmoKind::SeriousBombs), 0);
}

#[test]
fn a_continue_adds_the_chapters_weapons_and_the_earlier_ones() {
    let before = chapter(1 << 3, 1.0).level_start(None);
    let now = ChapterStart {
        preferred_weapon: Some(5),
        ..chapter(1 << 5, 0.5)
    };
    let after = now.reboot(PlayerBoot::Continue, &before, 1 << 6);
    let mut want = keys(&before);
    want.extend([5, 6]);
    want.sort_unstable();
    assert_eq!(keys(&after), want);
    assert_eq!(after.preferred_weapon.as_deref(), Some("5"));
    let rockets = ammo_cap(AmmoKind::Rockets) / 2;
    assert_eq!(ammo_in(&after, AmmoKind::Rockets), rockets);
}

#[test]
fn without_a_preferred_weapon_the_first_favourite_that_can_fire_is_held() {
    // Only the default weapons: the zap gun comes before the Colt.
    assert_eq!(weapon_in_hand(&chapter(0, 0.0).level_start(None)), Some(1));
    // An empty double shotgun is passed over.
    assert_eq!(
        weapon_in_hand(&chapter(1 << 3, 0.0).level_start(None)),
        Some(1)
    );
    assert_eq!(
        weapon_in_hand(&chapter(1 << 3 | 1 << 2, 0.5).level_start(None)),
        Some(3)
    );
    // A preferred weapon that is not owned counts for nothing.
    let absent = ChapterStart {
        preferred_weapon: Some(13),
        ..chapter(1 << 3, 0.5)
    };
    assert_eq!(weapon_in_hand(&absent.level_start(None)), Some(3));
}

/// Data-gated: three levels' own first chapters, one of them losing weapons.
#[test]
fn the_retail_levels_start_with_their_first_chapters_gear() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).unwrap();
    let levels = ss2_vfs::levels::discover_levels(&vfs).unwrap();
    let start = |id: &str| {
        let level = levels.iter().find(|l| l.id == id).expect(id);
        let mut world = crate::entities::GameplayWorld::new();
        world.spawn_level(&vfs.read(&level.wld).unwrap()).unwrap();
        world.chapter_start().expect(id).level_start(None)
    };

    let jungle = start("1_1_jungle");
    assert_eq!(keys(&jungle), [0, 1, 12]);
    assert!(jungle.ammo.is_empty(), "{:?}", jungle.ammo);
    assert_eq!(weapon_in_hand(&jungle), Some(1));

    let village = start("1_2_approachingvillage");
    assert_eq!(keys(&village), [0, 1, 2, 12]);
    assert_eq!(ammo_in(&village, AmmoKind::Shells), 50);
    assert_eq!(ammo_in(&village, AmmoKind::HandGrenades), 7);
    assert_eq!(weapon_in_hand(&village), Some(2));

    let zumzum = start("2_6_bossarena");
    assert_eq!(keys(&zumzum), [0, 1, 2, 3, 4, 6, 8, 12]);
    for (kind, count) in [
        (AmmoKind::Bullets, 100),
        (AmmoKind::Shells, 200),
        (AmmoKind::Rockets, 20),
        (AmmoKind::Plasma, 100),
        (AmmoKind::HandGrenades, 9),
    ] {
        assert_eq!(ammo_in(&zumzum, kind), count, "{kind:?}");
    }
    assert_eq!((zumzum.health, zumzum.armor), (100, 0));
    assert_eq!(weapon_in_hand(&zumzum), Some(8));
}

#[test]
fn the_chapter_s_ammunition_grows_with_the_enemies_and_is_not_held_to_the_cap() {
    let shells = ammo_cap(AmmoKind::Shells);
    let one = chapter(1 << 3, 0.5).level_start(None);
    assert_eq!(ammo_in(&one, AmmoKind::Shells), shells / 2);
    let three = chapter(1 << 3, 0.5).for_enemies(3).level_start(None);
    assert_eq!(ammo_in(&three, AmmoKind::Shells), shells * 3 / 2);
    // The list's count is taken as it is, and a ratio above 1 is not cut.
    let over = ChapterStart {
        ammo: vec![(AmmoKind::Rockets, 999)],
        ..chapter(1 << 3, 2.0)
    };
    let start = over.level_start(None);
    assert_eq!(ammo_in(&start, AmmoKind::Rockets), 999);
    assert_eq!(ammo_in(&start, AmmoKind::Shells), shells * 2);
    let vfs = ss2_vfs::MemoryVfs::new();
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    let weapons = armed(&start, 1, AutoChangeWeapon::Off, &mut cache, &vfs);
    assert_eq!(weapons.ammo().count(AmmoKind::Rockets), 999);
}

/// A file system with nothing in it that notes what was asked for.
#[derive(Default)]
struct Asked(std::sync::Mutex<Vec<String>>);

impl Vfs for Asked {
    fn stat(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<ss2_vfs::Stat> {
        ss2_vfs::MemoryVfs::new().stat(path)
    }

    fn open(&self, path: &ss2_vfs::VfsPath) -> ss2_core::Result<Box<dyn ss2_vfs::ReadSeek>> {
        self.0.lock().unwrap().push(path.as_str().to_owned());
        ss2_vfs::MemoryVfs::new().open(path)
    }

    fn list(&self, dir: &ss2_vfs::VfsPath) -> ss2_core::Result<Vec<ss2_vfs::DirEntry>> {
        ss2_vfs::MemoryVfs::new().list(dir)
    }
}

#[test]
fn every_owned_weapon_is_read_when_the_player_is_armed_and_not_at_the_first_change() {
    let start = chapter(1 << 2 | 1 << 3 | 1 << 6, 0.5).level_start(None);
    let vfs = Asked::default();
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    let _weapons = armed(&start, 1, AutoChangeWeapon::Off, &mut cache, &vfs);
    let asked = vfs.0.lock().unwrap();
    for index in [2, 3, 6] {
        let file = crate::weapon_data::weapon_params_path(index, false).unwrap();
        assert!(
            asked.iter().any(|a| a == file.as_str()),
            "weapon {index} was not read: {asked:?}"
        );
    }
}

#[test]
fn a_level_change_drops_the_chapter_s_serious_bombs_but_keeps_those_held() {
    let next = ChapterStart {
        ammo: vec![(AmmoKind::SeriousBombs, 2)],
        ..chapter(0, 0.0)
    };
    let mut carried = PlayerCarry::default();
    let start = next.level_start(Some(&carried));
    assert_eq!(ammo_in(&start, AmmoKind::SeriousBombs), 0);
    carried.ammo.insert("SeriousBombs".into(), 1);
    let start = next.level_start(Some(&carried));
    assert_eq!(ammo_in(&start, AmmoKind::SeriousBombs), 1);
}
