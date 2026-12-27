use super::*;

fn map(pairs: &[(&str, u32)]) -> BTreeMap<String, u32> {
    pairs.iter().map(|(k, v)| ((*k).to_string(), *v)).collect()
}

fn pc(health: u32, armor: u32) -> PlayerCarry {
    PlayerCarry {
        health,
        armor,
        ..PlayerCarry::default()
    }
}

fn rich() -> PlayerCarry {
    PlayerCarry {
        health: 73,
        armor: 12,
        preferred_weapon: Some("shotgun".into()),
        weapons: map(&[("colt", 2), ("shotgun", 1)]),
        ammo: map(&[("bullets", 120), ("shells", 14)]),
        items: map(&[("key_red", 1)]),
    }
}

fn start() -> PlayerCarry {
    PlayerCarry {
        health: 100,
        armor: 0,
        preferred_weapon: Some("colt".into()),
        weapons: map(&[("colt", 1), ("knife", 1)]),
        ammo: map(&[("bullets", 50)]),
        items: BTreeMap::new(),
    }
}

// ---- the merge rule ------------------------------------------------------------------------------------------

#[test]
fn carried_health_and_armor_are_raised_to_the_start_never_lowered() {
    let m = |h, a| pc(h, a).merged_with_floor(&pc(100, 10));
    assert_eq!((m(5, 0).health, m(5, 0).armor), (100, 10));
    assert_eq!((m(100, 10).health, m(100, 10).armor), (100, 10));
    assert_eq!((m(150, 40).health, m(150, 40).armor), (150, 40));
    assert_eq!(m(101, 11).health, 101);
    assert_eq!(m(99, 9).armor, 10);
}

#[test]
fn each_key_takes_the_larger_count_and_keys_from_either_side_are_kept() {
    let merged = rich().merged_with_floor(&start());
    assert_eq!(
        merged.weapons,
        map(&[("colt", 2), ("knife", 1), ("shotgun", 1)])
    );
    assert_eq!(merged.ammo, map(&[("bullets", 120), ("shells", 14)]));
    assert_eq!(merged.items, map(&[("key_red", 1)]));
    // A key that only the start has is added, a smaller carried count is raised.
    let low = PlayerCarry {
        ammo: map(&[("bullets", 10)]),
        ..PlayerCarry::default()
    };
    assert_eq!(
        low.merged_with_floor(&start()).ammo,
        map(&[("bullets", 50)])
    );
}

#[test]
fn the_preferred_weapon_is_the_starts_else_stays_the_players() {
    assert_eq!(
        rich()
            .merged_with_floor(&start())
            .preferred_weapon
            .as_deref(),
        Some("colt")
    );
    assert_eq!(
        rich()
            .merged_with_floor(&PlayerCarry::default())
            .preferred_weapon
            .as_deref(),
        Some("shotgun")
    );
    let none = PlayerCarry::default();
    assert_eq!(
        none.merged_with_floor(&start()).preferred_weapon.as_deref(),
        Some("colt")
    );
    assert_eq!(none.merged_with_floor(&none).preferred_weapon, None);
}

#[test]
fn merging_with_nothing_changes_nothing() {
    assert_eq!(rich().merged_with_floor(&PlayerCarry::default()), rich());
}
