use super::*;

/// `power_up` with a material of `rank`, worn instead of the player's own or over it.
fn look(power_up: PowerUpIndex, rank: i64, instead: bool) -> PowerUpLook {
    PowerUpLook {
        power_up,
        material: Some(WornMaterial {
            path: format!("{power_up:?}.mtr"),
            instead,
            rank,
        }),
        effect: None,
        shadow: power_up != PowerUpIndex::Invisibility,
    }
}

/// The looks as the retail file has them, in another order.
fn looks() -> Vec<PowerUpLook> {
    vec![
        look(PowerUpIndex::Damage, 130, false),
        look(PowerUpIndex::Invisibility, 120, true),
        look(PowerUpIndex::Invulnerability, 110, true),
        PowerUpLook {
            power_up: PowerUpIndex::Speed,
            material: None,
            effect: Some("fast.pfx".to_owned()),
            shadow: true,
        },
    ]
}

#[test]
fn a_look_is_worn_over_the_own_one_or_instead_of_it() {
    let looks = looks();
    assert!(worn(&looks, &[]).is_nothing());
    // An effect alone and one the file does not have change nothing of the body.
    assert!(worn(&looks, &[PowerUpIndex::Speed, PowerUpIndex::Score]).is_nothing());
    let over = worn(&looks, &[PowerUpIndex::Damage]);
    assert_eq!((over.instead, over.layers), (false, vec![0]));
    let instead = worn(&looks, &[PowerUpIndex::Invulnerability]);
    assert_eq!((instead.instead, instead.layers), (true, vec![2]));
}

#[test]
fn the_highest_look_worn_instead_hides_those_below_it() {
    use PowerUpIndex::{Damage, Invisibility, Invulnerability};
    let looks = looks();
    let both = worn(&looks, &[Damage, Invulnerability]);
    assert_eq!((both.instead, both.layers), (true, vec![2, 0]));
    let all = worn(&looks, &[Invulnerability, Invisibility, Damage]);
    assert_eq!((all.instead, all.layers), (true, vec![1, 0]));
}

#[test]
fn an_invisible_player_has_no_shadow() {
    use PowerUpIndex::{Damage, Invisibility};
    let looks = looks();
    assert!(casts_shadow(&looks, &[]));
    assert!(casts_shadow(&looks, &[Damage]));
    assert!(!casts_shadow(&looks, &[Damage, Invisibility]));
}

#[test]
fn power_ups_are_named_by_their_numbers() {
    use PowerUpIndex::{Damage, Invulnerability};
    assert_eq!(numbered("3, 5"), [Damage, Invulnerability]);
    assert!(numbered("7,x,").is_empty());
}

#[test]
fn a_game_without_the_file_shows_nothing() {
    let vfs = ss2_vfs::MemoryVfs::new();
    assert!(read(&vfs).is_err());
    assert!(read_or_none(&vfs).is_empty());
    assert!(effect_files(&vfs).is_empty());
}

#[test]
fn the_retail_file_is_read() {
    let dir = ss2_testkit::require_game_data!();
    let vfs = ss2_vfs::mount_install(&dir).expect("the real install mounts");
    let looks = read(&vfs).expect("the looks are in the file");
    let of = |p| looks.iter().find(|l| l.power_up == p).expect("in the file");
    use PowerUpIndex::{Damage, Invisibility, Invulnerability, Speed};
    assert_eq!(looks.len(), 4);
    let material = |p| of(p).material.as_ref().map(|m| (m.instead, m.rank));
    assert_eq!(material(Invulnerability), Some((true, 110)));
    assert_eq!(material(Invisibility), Some((true, 120)));
    assert_eq!(material(Damage), Some((false, 130)));
    assert_eq!(material(Speed), None);
    assert!(!of(Invisibility).shadow && of(Damage).shadow);
    assert!(of(Speed).effect.is_some() && of(Damage).effect.is_some());
}
