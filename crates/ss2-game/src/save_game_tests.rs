use std::sync::Arc;

use ss2_core::math::Vec3;

use super::*;
use crate::difficulty::Difficulty;
use crate::play::PlayInput;

fn session() -> PlaySession {
    let room = Arc::new(ss2_world::scene::LevelScene::test_room());
    let physics = ss2_world::collision::build_static(&room).expect("the test room collides");
    PlaySession::new(room, physics)
}

fn play(session: &mut PlaySession, input: &PlayInput, ticks: u32) {
    for _ in 0..ticks {
        session.update(input, 1.0 / 60.0);
    }
}

fn info() -> SaveInfo {
    SaveInfo {
        carry: None,
        difficulty: Some(Difficulty::Hard),
        level_id: "test_room".to_string(),
        level_name: "Test room".to_string(),
        name: "Before the bridge".to_string(),
    }
}

#[test]
fn a_saved_session_comes_back_into_a_fresh_one_and_plays_on_the_same() {
    let walk = PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    };
    let mut played = session();
    play(&mut played, &walk, 45);
    played.set_vitals(37.0, 12.0);
    let folder = std::env::temp_dir().join(format!("ss2rs-save-{}", std::process::id()));
    let path = folder.join("test.ss2save");
    SaveGame::of(info(), &played, None)
        .expect("encodes")
        .write(&path)
        .expect("writes");

    // The header alone is enough for a list of saves.
    assert_eq!(SaveInfo::read(&path).expect("reads the header"), info());
    let save = SaveGame::read(&path).expect("reads");
    std::fs::remove_dir_all(&folder).expect("cleans up");
    assert_eq!(save.info, info());
    let mut loaded = session();
    assert_ne!(loaded.feet(), played.feet());
    loaded.load_state(&save.state).expect("loads");
    assert_eq!(loaded.feet(), played.feet());
    assert_eq!((loaded.health(), loaded.armor()), (37.0, 12.0));

    play(&mut played, &walk, 45);
    play(&mut loaded, &walk, 45);
    assert_eq!(
        loaded.save_state().expect("encodes"),
        played.save_state().expect("encodes")
    );
}

#[test]
fn a_damaged_or_foreign_file_is_refused() {
    let save = SaveGame::of(info(), &session(), None).expect("encodes");
    let bytes = save.to_bytes().expect("packs");
    assert!(SaveGame::from_bytes(&bytes).is_ok());
    assert!(matches!(
        SaveGame::from_bytes(b"not a save at all"),
        Err(SaveGameError::NotASave)
    ));
    assert!(SaveGame::from_bytes(&bytes[..bytes.len() / 2]).is_err());
    let mut flipped = bytes.clone();
    let middle = flipped.len() / 2;
    flipped[middle] ^= 0x55;
    assert!(SaveGame::from_bytes(&flipped).is_err());
    assert!(PlaySession::check_state(&save.state[..save.state.len() - 1]).is_err());
}

#[test]
fn the_header_of_something_that_is_not_a_save_is_refused() {
    let folder = std::env::temp_dir().join(format!("ss2rs-notsave-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("folder");
    let path = folder.join("other.ss2save");
    std::fs::write(&path, b"not a saved game at all").expect("writes");
    let result = SaveInfo::read(&path);
    std::fs::remove_dir_all(&folder).expect("cleans up");
    assert!(matches!(result, Err(SaveGameError::NotASave)));
}

/// Every place in a state where a struct's field names are listed, as the way to it through the
/// tree (an index into the arrays, or into the pairs of a map).
fn struct_maps(value: &rmpv::Value, at: &mut Vec<usize>, found: &mut Vec<Vec<usize>>) {
    match value {
        rmpv::Value::Map(pairs) => {
            // A map of one entry with a capitalised key is an enum's variant: it cannot lose it.
            let variant = pairs.len() == 1
                && pairs[0]
                    .0
                    .as_str()
                    .is_some_and(|key| key.starts_with(|c: char| c.is_ascii_uppercase()));
            if !variant {
                found.push(at.clone());
            }
            for (index, (_, inner)) in pairs.iter().enumerate() {
                at.push(index);
                struct_maps(inner, at, found);
                at.pop();
            }
        }
        rmpv::Value::Array(items) => {
            for (index, inner) in items.iter().enumerate() {
                at.push(index);
                struct_maps(inner, at, found);
                at.pop();
            }
        }
        _ => {}
    }
}

fn value_at<'a>(value: &'a mut rmpv::Value, at: &[usize]) -> &'a mut rmpv::Value {
    let Some((first, rest)) = at.split_first() else {
        return value;
    };
    match value {
        rmpv::Value::Map(pairs) => value_at(&mut pairs[*first].1, rest),
        rmpv::Value::Array(items) => value_at(&mut items[*first], rest),
        _ => unreachable!("the way comes from the same tree"),
    }
}

/// The way `at` leads, as the names of the fields and the places in the arrays.
fn describe(value: &rmpv::Value, at: &[usize]) -> String {
    let mut text = String::new();
    let mut here = value;
    for index in at {
        match here {
            rmpv::Value::Map(pairs) => {
                text.push_str(&format!(
                    ".{}",
                    pairs[*index].0.to_string().trim_matches('"')
                ));
                here = &pairs[*index].1;
            }
            rmpv::Value::Array(items) => {
                text.push_str(&format!("[{index}]"));
                here = &items[*index];
            }
            _ => break,
        }
    }
    text
}

/// The fields that have no value to fall back on, as the way to the struct and the field's name.
/// A save without one of these is refused; a field of a new type is not to be added here but to
/// get a default.
const NOT_GUESSED: &[(&str, &str)] = &[
    // What a world is made of: its entities, their slots and the tick rate.
    (".gameplay.model", "world"),
    (".gameplay.model", "placeholder"),
    (".gameplay.model", "runtime"),
    (".gameplay.model", "tick_hz"),
    // Set again every tick from the player.
    (".projectiles.player", "id"),
    (".projectiles.player", "position"),
    (".projectiles.player", "velocity"),
    // A shape of the view, not a struct of the game's.
    (".camera.projection.Perspective", "fov_y"),
    (".camera.projection.Perspective", "near"),
];

/// The table of entity classes: it is code, a state with a table that differs is refused whatever
/// is missing from it (`StateError::Schema`).
const CLASS_TABLE: &str = ".gameplay.model.world.registry";

/// Take each field of each struct in `bytes` away, one at a time, and `load` what is left. Returns
/// how many loads were tried and what each refused one said, with the way to the field.
fn refused_without_each_field(
    bytes: &[u8],
    load: &dyn Fn(&[u8]) -> Result<(), String>,
) -> (usize, Vec<String>) {
    let whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).expect("reads back");
    let mut maps = Vec::new();
    struct_maps(&whole, &mut Vec::new(), &mut maps);
    let mut tried = 0;
    let mut refused = Vec::new();
    for at in &maps {
        let count = match value_at(&mut whole.clone(), at) {
            rmpv::Value::Map(pairs) => pairs.len(),
            _ => unreachable!("a map was found there"),
        };
        for field in 0..count {
            let mut cut = whole.clone();
            let name = match value_at(&mut cut, at) {
                rmpv::Value::Map(pairs) => pairs.remove(field).0.to_string(),
                _ => unreachable!("a map was found there"),
            };
            let place = describe(&whole, at);
            let name = name.trim_matches('"').to_string();
            if (at.is_empty() && name == "schema")
                || place.starts_with(CLASS_TABLE)
                || NOT_GUESSED.contains(&(place.as_str(), name.as_str()))
            {
                continue;
            }
            let mut packed = Vec::new();
            rmpv::encode::write_value(&mut packed, &cut).expect("encodes");
            tried += 1;
            if let Err(error) = load(&packed) {
                refused.push(format!("{place} without {name}: {error}"));
            }
        }
    }
    (tried, refused)
}

/// Fields are added to the saved types all the time, and a save written before must still load:
/// take each field of each struct in a state away, one at a time, and load what is left.
///
/// This is the guard for a new field: it fails, naming the way to the field, when a saved type
/// has one that is not tolerated (a `#[serde(default)]` on the struct, which needs a `Default`; on
/// the field when the struct has a field that cannot have one). The session is a test room's, so
/// it holds the types of a session and a world, not those of a level's entities (the saves of
/// `ss2-app` round trip a real level).
#[test]
fn a_save_without_a_field_still_loads() {
    let walk = PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    };
    let mut played = session();
    play(&mut played, &walk, 30);
    let bytes = played.save_state().expect("encodes");
    let (tried, refused) = refused_without_each_field(&bytes, &|packed| {
        session().load_state(packed).map_err(|e| e.to_string())
    });
    assert!(tried > 100, "the walk found {tried} fields");
    assert!(
        refused.is_empty(),
        "{} of {tried} loads refused:\n{}",
        refused.len(),
        refused.join("\n")
    );
}

/// T09-566: a field the player's walk config lacks in an old save takes the player's own value,
/// not a zero: a zero air-control period turns the window off and the player steers in the air
/// the whole time (and a zero brake never slows him there).
#[test]
fn a_walk_config_without_its_air_numbers_keeps_the_players() {
    let mut played = session();
    play(&mut played, &PlayInput::default(), 5);
    let bytes = played.save_state().expect("encodes");
    let mut whole: rmpv::Value = rmpv::decode::read_value(&mut &*bytes).expect("reads back");
    let rmpv::Value::Map(pairs) = &mut whole else {
        panic!("a state is a map");
    };
    let walk = pairs
        .iter_mut()
        .find(|(key, _)| key.as_str() == Some("walk"))
        .map(|(_, value)| value)
        .expect("the walk config is saved");
    let rmpv::Value::Map(fields) = walk else {
        panic!("a config is a map");
    };
    let before = fields.len();
    fields.retain(|(key, _)| !matches!(key.as_str(), Some("air_control_period" | "air_brake")));
    assert_eq!(fields.len(), before - 2, "both fields were there");
    let mut older = Vec::new();
    rmpv::encode::write_value(&mut older, &whole).expect("encodes");

    let mut loaded = session();
    loaded.load_state(&older).expect("an older save loads");
    let resaved: rmpv::Value =
        rmpv::decode::read_value(&mut &*loaded.save_state().expect("encodes")).expect("reads");
    let number = |name: &str| {
        let rmpv::Value::Map(pairs) = &resaved else {
            panic!("a state is a map");
        };
        let walk = &pairs
            .iter()
            .find(|(k, _)| k.as_str() == Some("walk"))
            .unwrap()
            .1;
        let rmpv::Value::Map(fields) = walk else {
            panic!("a config is a map");
        };
        fields
            .iter()
            .find(|(k, _)| k.as_str() == Some(name))
            .and_then(|(_, v)| v.as_f64())
            .unwrap_or_else(|| panic!("{name} is saved"))
    };
    assert_eq!(number("air_control_period"), 0.5);
    assert_eq!(number("air_brake"), 22.5);
}

/// The same for what a save holds besides the state: the weapons and the header.
#[test]
fn a_save_without_a_field_of_its_weapons_or_header_still_loads() {
    use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons, PlayerWeapons};
    let vfs = ss2_vfs::MemoryVfs::from_files([]).expect("an empty vfs");
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    let weapons = PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        999,
        &mut cache,
        &vfs,
    );
    let bytes = rmp_serde::to_vec_named(&weapons).expect("encodes");
    let (tried, refused) = refused_without_each_field(&bytes, &|packed| {
        rmp_serde::from_slice::<PlayerWeapons>(packed)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    assert!(tried > 5, "the walk found {tried} fields");
    assert!(refused.is_empty(), "refused:\n{}", refused.join("\n"));

    let bytes = rmp_serde::to_vec_named(&info()).expect("encodes");
    let (tried, refused) = refused_without_each_field(&bytes, &|packed| {
        rmp_serde::from_slice::<SaveInfo>(packed)
            .map(|_| ())
            .map_err(|e| e.to_string())
    });
    assert_eq!(tried, 5);
    assert!(refused.is_empty(), "refused:\n{}", refused.join("\n"));
}

#[test]
fn a_state_that_is_not_one_is_still_refused() {
    let state = session().save_state().expect("encodes");
    let mut cut: rmpv::Value = rmpv::decode::read_value(&mut state.as_slice()).expect("reads");
    // A number where the walker's struct is.
    if let rmpv::Value::Map(pairs) = &mut cut {
        let walker = pairs
            .iter_mut()
            .find(|(key, _)| key.as_str() == Some("walker"))
            .expect("a walker");
        walker.1 = rmpv::Value::from(7);
    }
    let mut packed = Vec::new();
    rmpv::encode::write_value(&mut packed, &cut).expect("encodes");
    assert!(session().load_state(&packed).is_err());
    assert!(PlaySession::check_state(&packed).is_err());
}
