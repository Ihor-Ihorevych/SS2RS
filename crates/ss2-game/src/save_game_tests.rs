use std::sync::Arc;

use ss2_core::math::{Quat, Vec3};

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
        team: vec![("Ann".to_string(), Default::default())],
        carry: None,
        difficulty: Some(Difficulty::Hard),
        level_id: "test_room".to_string(),
        level_name: "Test room".to_string(),
        name: "Before the bridge".to_string(),
        progress: Some(SaveProgress {
            score: 1200,
            kills: [3, 40],
            secrets: [1, 5],
            seconds: 75,
        }),
        mods: vec!["sam2renovation".to_string()],
        totals: None,
        debris: Vec::new(),
        custom: Some(true),
        ..SaveInfo::default()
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
    assert!(PlaySession::read_state(&save.state[..save.state.len() - 1]).is_err());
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

/// A player with no weapon.
fn empty_hands() -> PlayerWeapons {
    use crate::weapon_switch::{AutoChangeWeapon, OwnedWeapons};
    let vfs = ss2_vfs::MemoryVfs::from_files([]).expect("an empty vfs");
    let mut cache = crate::weapon_data::WeaponDataCache::new(false);
    PlayerWeapons::new(
        OwnedWeapons::EMPTY,
        AutoChangeWeapon::Off,
        999,
        &mut cache,
        &vfs,
    )
}

/// The same for what a save holds besides the state: the weapons and the header.
#[test]
fn a_save_without_a_field_of_its_weapons_or_header_still_loads() {
    let weapons = empty_hands();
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
    // The fourteen fields of the header, the six of what a teammate carries and the four of the progress.
    assert_eq!(tried, 24);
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
    assert!(PlaySession::read_state(&packed).is_err());
}

fn save_named(name: &str, state: Vec<u8>) -> SaveGame {
    SaveGame {
        info: SaveInfo {
            name: name.to_string(),
            ..info()
        },
        weapons: None,
        state,
    }
}

/// Bytes that do not pack.
fn noise(len: usize) -> Vec<u8> {
    let mut x = 0x2545_f491_u32;
    std::iter::repeat_with(|| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    })
    .take(len)
    .collect()
}

fn files_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .expect("the folder")
        .map(|e| {
            e.expect("an entry")
                .file_name()
                .into_string()
                .expect("text")
        })
        .collect();
    names.sort();
    names
}

fn name_at(path: &Path) -> String {
    SaveGame::read(path).expect("reads").info.name
}

#[test]
fn the_save_before_the_last_is_kept_as_a_backup() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    assert_eq!(files_in(folder.path()), ["quicksave.ss2save"]);
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    save_named("three", vec![3; 9])
        .write(&path)
        .expect("writes");
    assert_eq!(name_at(&path), "three");
    assert_eq!(name_at(&backup_path(&path)), "two");
    assert_eq!(
        files_in(folder.path()),
        ["quicksave.bak", "quicksave.ss2save"]
    );
}

#[test]
fn a_disk_that_fills_up_leaves_the_last_save_and_its_backup() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    let failed = replace_save(&path, |file| {
        file.write_all(b"SS2RSAVE half a sa")?;
        Err(ErrorKind::StorageFull.into())
    });
    let error = SaveGameError::from(failed.expect_err("the disk is full"));
    assert_eq!(error.to_string(), "the disk is full");
    assert_eq!(name_at(&path), "two");
    assert_eq!(name_at(&backup_path(&path)), "one");
    assert_eq!(
        files_in(folder.path()),
        ["quicksave.bak", "quicksave.ss2save"],
        "half a file is not left"
    );
}

#[test]
fn a_damaged_save_is_read_from_its_backup_and_does_not_replace_it() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", noise(3000)).write(&path).expect("writes");
    save_named("two", noise(3000)).write(&path).expect("writes");
    let whole = std::fs::read(&path).expect("reads");
    let mut flipped = whole.clone();
    flipped[whole.len() / 2] ^= 0x55;
    for damaged in [&whole[..whole.len() / 2], &flipped[..], b"", b"junk"] {
        std::fs::write(&path, damaged).expect("writes");
        assert!(SaveGame::read(&path).expect_err("damaged").is_damage());
        let (save, from_backup) = SaveGame::read_or_backup(&path).expect("the backup");
        assert!(from_backup);
        assert_eq!(save.info.name, "one");
    }
    // The next save goes over the damaged one; the good backup stays.
    save_named("three", vec![3; 9])
        .write(&path)
        .expect("writes");
    assert_eq!(name_at(&path), "three");
    assert_eq!(name_at(&backup_path(&path)), "one");
    let (save, from_backup) = SaveGame::read_or_backup(&path).expect("reads");
    assert!(!from_backup);
    assert_eq!(save.info.name, "three");
}

#[test]
fn a_damaged_save_without_a_backup_and_a_removed_one_with_it_are_refused() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("autosave.ss2save");
    std::fs::write(&path, b"SS2RSAVE and junk").expect("writes");
    let error = SaveGame::read_or_backup(&path).expect_err("no backup");
    assert_eq!(error.to_string(), "the saved game is damaged");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    std::fs::remove_file(&path).expect("removes");
    assert!(matches!(
        SaveGame::read_or_backup(&path),
        Err(SaveGameError::Io(_))
    ));
}

/// A whole file whose contents this build does not know: not damage, and the backup is not taken for it.
#[test]
fn a_save_of_another_build_is_called_that_and_not_damaged() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    // The header is a number there.
    let mut packed = GzEncoder::new(MAGIC.to_vec(), Compression::fast());
    packed.write_all(&[7]).expect("packs");
    std::fs::write(&path, packed.finish().expect("packs")).expect("writes");
    let error = SaveGame::read_or_backup(&path).expect_err("another build");
    assert!(!error.is_damage());
    assert!(error.to_string().contains("cannot be read"), "{error}");
    assert!(!SaveInfo::read(&path).expect_err("the header").is_damage());
}

/// Found before the game being played is given up for the save.
#[test]
fn a_state_with_other_entity_classes_is_refused_before_the_level_loads() {
    let state = session().save_state().expect("encodes");
    assert!(PlaySession::read_state(&state).is_ok());
    let mut other: rmpv::Value = rmpv::decode::read_value(&mut state.as_slice()).expect("reads");
    if let rmpv::Value::Map(pairs) = &mut other {
        let schema = pairs
            .iter_mut()
            .find(|(key, _)| key.as_str() == Some("schema"))
            .expect("a schema hash");
        schema.1 = rmpv::Value::from(1_u64);
    }
    let mut packed = Vec::new();
    rmpv::encode::write_value(&mut packed, &other).expect("encodes");
    assert!(matches!(
        PlaySession::read_state(&packed),
        Err(StateError::Schema)
    ));
}

#[test]
fn the_list_reads_only_the_head_of_a_file() {
    struct Counted<'a>(&'a [u8], &'a std::cell::Cell<usize>);
    impl Read for Counted<'_> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(out)?;
            self.1.set(self.1.get() + n);
            Ok(n)
        }
    }
    let bytes = save_named("big", noise(2_000_000))
        .to_bytes()
        .expect("packs");
    let read = std::cell::Cell::new(0);
    let head = SaveInfo::read_from(Counted(&bytes, &read)).expect("the header");
    assert_eq!(head.name, "big");
    assert!(read.get() < bytes.len() / 10, "read {} bytes", read.get());
    // A file cut off after its head is listed, and its load says it is damaged.
    let cut = &bytes[..bytes.len() / 2];
    assert_eq!(SaveInfo::read_from(cut).expect("the header").name, "big");
    assert!(matches!(
        SaveGame::from_bytes(cut),
        Err(SaveGameError::Damaged)
    ));
}

#[test]
fn the_pieces_of_broken_models_are_saved() {
    let mut debris = crate::debris::Debris::default();
    debris.fling(
        "a.mdl",
        Vec3::Y,
        Quat::IDENTITY,
        1.0,
        Vec3::X,
        Vec3::ZERO,
        5.0,
        Default::default(),
    );
    let mut save = save_named("pieces", Vec::new());
    save.info.debris = debris.pieces().to_vec();
    let bytes = save.to_bytes().unwrap();
    assert_eq!(
        SaveGame::from_bytes(&bytes).unwrap().info.debris,
        debris.pieces()
    );
}

// ---- T08-022c: saves across builds ----

/// A file whose header is `header`, with no weapons and `state` after them.
fn file_with_header(header: &rmpv::Value, state: &[u8]) -> Vec<u8> {
    let mut packed = GzEncoder::new(MAGIC.to_vec(), Compression::fast());
    rmpv::encode::write_value(&mut packed, header).expect("packs");
    rmpv::encode::write_value(&mut packed, &rmpv::Value::Nil).expect("packs");
    packed.write_all(state).expect("packs");
    packed.finish().expect("packs")
}

/// T09-921: the lists and "Continue" go by the files' times, and a clock is set back, or starts years ago until it is set.
#[test]
fn a_save_is_newer_than_every_one_before_it_whatever_the_clock_says() {
    let folder = tempfile::tempdir().expect("a folder");
    let at = |name: &str| folder.path().join(name);
    let time = |name: &str| std::fs::metadata(at(name)).unwrap().modified().unwrap();
    let tomorrow = std::time::SystemTime::now() + std::time::Duration::from_secs(86_400);
    save_named("one", vec![1; 9])
        .write(&at("a.ss2save"))
        .unwrap();
    let file = File::options().write(true).open(at("a.ss2save")).unwrap();
    file.set_modified(tomorrow).unwrap();
    drop(file);
    save_named("two", vec![2; 9])
        .write(&at("b.ss2save"))
        .unwrap();
    assert!(time("b.ss2save") > time("a.ss2save"));
    save_named("three", vec![3; 9])
        .write(&at("a.ss2save"))
        .unwrap();
    assert!(time("a.ss2save") > time("b.ss2save"));
    // With a clock that is right a save has its own time.
    let other = tempfile::tempdir().expect("a folder");
    let before = std::time::SystemTime::now();
    save_named("one", vec![1; 9])
        .write(&other.path().join("a.ss2save"))
        .unwrap();
    let written = std::fs::metadata(other.path().join("a.ss2save"))
        .unwrap()
        .modified()
        .unwrap();
    assert!(written < before + std::time::Duration::from_secs(60));
}

/// T09-921: a list says of a save what a load of it will do: it takes the backup of a damaged one only.
#[test]
fn a_list_reads_the_backup_of_a_damaged_save_and_not_of_one_of_another_build() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    let foreign = file_with_header(&rmpv::Value::from(7), &[]);
    std::fs::write(&path, &foreign).expect("writes");
    let error = SaveInfo::read_or_backup(&path).expect_err("another build's");
    assert!(matches!(error, SaveGameError::Unreadable), "{error}");
    // The same head on a file that is cut short is damage.
    for damaged in [&foreign[..foreign.len() - 4], b"junk", b""] {
        std::fs::write(&path, damaged).expect("writes");
        assert_eq!(
            SaveInfo::read_or_backup(&path).expect("the backup").name,
            "one"
        );
    }
    // With no backup the error is of the file, not of the backup that is not there.
    std::fs::remove_file(backup_path(&path)).expect("removes");
    let error = SaveInfo::read_or_backup(&path).expect_err("damaged");
    assert!(error.is_damage(), "{error}");
}

/// The header of `info` as a value, to be taken apart.
fn header_value(info: &SaveInfo) -> rmpv::Value {
    let mut bytes = Vec::new();
    rmp_serde::encode::write_named(&mut bytes, info).expect("encodes");
    rmpv::decode::read_value(&mut bytes.as_slice()).expect("reads back")
}

fn set(header: &mut rmpv::Value, key: &str, value: rmpv::Value) {
    let rmpv::Value::Map(pairs) = header else {
        panic!("a header is a map")
    };
    match pairs.iter_mut().find(|(k, _)| k.as_str() == Some(key)) {
        Some(pair) => pair.1 = value,
        None => pairs.push((rmpv::Value::from(key), value)),
    }
}

#[test]
fn a_save_carries_the_layout_and_the_version_that_wrote_it() {
    let bytes = save_named("stamped", Vec::new()).to_bytes().expect("packs");
    let read = SaveGame::from_bytes(&bytes).expect("reads");
    assert_eq!(read.info.format, FORMAT);
    assert_eq!(read.info.build, env!("CARGO_PKG_VERSION"));
    assert!(read.info.check_format().is_ok());
    // A header of a build before the stamp has neither, and still reads (the layout is then 0).
    let mut old = header_value(&info());
    let rmpv::Value::Map(pairs) = &mut old else {
        panic!("a map")
    };
    pairs.retain(|(k, _)| !matches!(k.as_str(), Some("format" | "build")));
    let read = SaveGame::from_bytes(&file_with_header(&old, &[])).expect("reads");
    assert_eq!((read.info.format, read.info.build.as_str()), (0, ""));
    assert_eq!(read.info.name, info().name);
}

#[test]
fn a_save_of_a_newer_layout_is_refused_as_that_and_stays_on_the_disk_untouched() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("old good one", vec![1; 9])
        .write(&path)
        .expect("writes");
    let mut newer = save_named("from the future", vec![2; 9]);
    newer.info.format = FORMAT + 1;
    newer.info.build = "99.0.0".to_string();
    let bytes = newer.to_bytes().expect("packs");
    std::fs::write(&path, &bytes).expect("writes");
    let error = SaveGame::read_or_backup(&path).expect_err("refused");
    assert_eq!(
        error.to_string(),
        "this save was made by a newer version of the game"
    );
    // Not damage: the backup is not taken for it, and nothing is rewritten.
    assert!(!error.is_damage());
    assert_eq!(std::fs::read(&path).expect("reads"), bytes);
    // The list can still say what it is.
    let head = SaveInfo::read(&path).expect("the header");
    assert_eq!(head.name, "from the future");
    assert!(matches!(head.check_format(), Err(SaveGameError::Newer)));
}

#[test]
fn a_save_whose_header_or_state_is_not_understood_says_which_way_it_differs() {
    let state = session().save_state().expect("encodes");
    let this = env!("CARGO_PKG_VERSION");
    // The header holds a difficulty this build has no name for.
    let header = |format: u32, build: &str| {
        let mut header = header_value(&info());
        set(&mut header, "format", rmpv::Value::from(format));
        set(&mut header, "build", rmpv::Value::from(build));
        set(&mut header, "difficulty", rmpv::Value::from("Nightmare"));
        file_with_header(&header, &state)
    };
    let said = |bytes: &[u8]| {
        SaveGame::from_bytes(bytes)
            .expect_err("refused")
            .to_string()
    };
    let newer = "this save was made by a newer version of the game";
    let older = "this save was made by an older version of the game that can no longer be read";
    assert_eq!(said(&header(FORMAT, "99.0.0")), newer);
    assert_eq!(said(&header(FORMAT, "99.0.0-beta.2")), newer);
    assert_eq!(said(&header(FORMAT, "0.0.1")), older);
    assert_eq!(said(&header(0, "")), older);
    assert_eq!(
        said(&header(FORMAT, this)),
        "this save cannot be read by this version of the game"
    );
    // The same for a state: other entity classes, or a state that does not read.
    let mut wrong_schema: rmpv::Value =
        rmpv::decode::read_value(&mut state.as_slice()).expect("reads");
    set(&mut wrong_schema, "schema", rmpv::Value::from(1_u64));
    let mut other_classes = Vec::new();
    rmpv::encode::write_value(&mut other_classes, &wrong_schema).expect("encodes");
    let mut save = save_named("x", other_classes);
    save.info.build = "99.0.0".to_string();
    assert_eq!(save.read_state().expect_err("refused").to_string(), newer);
    save.info.build = "0.0.1".to_string();
    assert_eq!(save.read_state().expect_err("refused").to_string(), older);
    save.state = vec![0xc1];
    assert!(save.read_state().is_err());
    save.state = state;
    assert!(save.read_state().is_ok());
}

#[test]
fn a_header_that_is_not_a_map_is_unreadable_and_not_damage() {
    let bytes = file_with_header(&rmpv::Value::from(7), &[]);
    let error = SaveGame::from_bytes(&bytes).expect_err("refused");
    assert!(matches!(error, SaveGameError::Unreadable), "{error}");
    assert!(!error.is_damage());
}

#[test]
fn a_save_that_cannot_be_written_leaves_the_one_before_it_and_no_half_file() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    save_named("two", vec![2; 9]).write(&path).expect("writes");
    // A folder stands where the file beside the save has to go: nothing can be written there.
    std::fs::create_dir(path.with_extension("new")).expect("a blocker");
    let error = save_named("three", vec![3; 9])
        .write(&path)
        .expect_err("cannot be written");
    assert!(matches!(error, SaveGameError::Io(_)), "{error}");
    assert_eq!(name_at(&path), "two");
    assert_eq!(name_at(&backup_path(&path)), "one");
    std::fs::remove_dir(path.with_extension("new")).expect("removes");
    assert_eq!(
        files_in(folder.path()),
        ["quicksave.bak", "quicksave.ss2save"]
    );
    // The words the player reads.
    for (kind, text) in [
        (ErrorKind::StorageFull, "the disk is full"),
        (
            ErrorKind::PermissionDenied,
            "the system denied access to the save file",
        ),
        (
            ErrorKind::ReadOnlyFilesystem,
            "the save folder is read-only",
        ),
    ] {
        assert_eq!(
            SaveGameError::from(std::io::Error::from(kind)).to_string(),
            text
        );
    }
}

#[test]
fn a_save_file_that_may_not_be_changed_keeps_its_content_whatever_the_system_does() {
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("quicksave.ss2save");
    save_named("one", vec![1; 9]).write(&path).expect("writes");
    let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions.clone()).expect("read-only");
    // Some systems replace a read-only file by a rename, some refuse: either way a whole save is there.
    let result = save_named("two", vec![2; 9]).write(&path);
    let name = name_at(&path);
    assert!(
        (result.is_ok() && name == "two") || (result.is_err() && name == "one"),
        "{result:?} {name}"
    );
    assert!(
        !files_in(folder.path()).iter().any(|f| f.ends_with(".new")),
        "{:?}",
        files_in(folder.path())
    );
    #[allow(clippy::permissions_set_readonly_false)]
    permissions.set_readonly(false);
    // The folder's cleanup has to be able to remove it.
    let _ = std::fs::set_permissions(&path, permissions);
}

// ---- the fixture: a save an earlier build made must still load ----

/// Where the committed saves are, each of a synthetic level (the test room of our own code), no game content:
/// `test_room_format_1` of 2026-12-24 and `test_room_<version>` of each released version.
fn fixtures() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/saves")
}

/// The session the fixture was saved from.
fn fixture_session() -> PlaySession {
    let walk = PlayInput {
        movement: Vec3::new(0.0, 0.0, 1.0),
        ..PlayInput::default()
    };
    let mut played = session();
    play(&mut played, &walk, 45);
    played.set_vitals(37.0, 12.0);
    played
}

/// Every place of a value that has a name, as one text each: the names of a struct's fields and of an enum's variant,
/// `[]` for the items of an array and `{}` for the entries of a map that has no names (numbers and pairs as keys).
fn name_paths(value: &rmpv::Value, here: &str, into: &mut std::collections::BTreeSet<String>) {
    match value {
        rmpv::Value::Map(pairs) => {
            for (key, inner) in pairs {
                let at = match key.as_str() {
                    Some(name)
                        if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') =>
                    {
                        format!("{here}.{name}")
                    }
                    _ => format!("{here}.{{}}"),
                };
                into.insert(at.clone());
                name_paths(inner, &at, into);
            }
        }
        rmpv::Value::Array(items) => {
            let at = format!("{here}[]");
            for inner in items {
                name_paths(inner, &at, into);
            }
        }
        _ => {}
    }
}

fn paths_of(state: &[u8]) -> std::collections::BTreeSet<String> {
    let value: rmpv::Value = rmpv::decode::read_value(&mut &*state).expect("reads");
    let mut paths = std::collections::BTreeSet::new();
    name_paths(&value, "", &mut paths);
    paths
}

const WHAT_TO_DO: &str = "A save an earlier build wrote can no longer be read as it was. A player's save of the \
beta would be refused or misread. Read \"When you change a saved type\" in docs/SAVES.md: a renamed \
field needs `#[serde(alias = \"old name\")]`, a new field a default, a removed one loses what players had; if the old \
file cannot be kept readable, raise `FORMAT` (and `OLDEST_FORMAT`) in save_game.rs and make a new fixture with \
SS2_BLESS_SAVE=1.";

/// `SS2_BLESS_SAVE=1 cargo test -p ss2-game --lib an_earlier_build_s_save` writes the fixture of this version.
#[test]
fn an_earlier_build_s_save_of_a_synthetic_level_still_loads() {
    if std::env::var_os("SS2_BLESS_SAVE").is_some() {
        let path = fixtures().join(concat!("test_room_", env!("CARGO_PKG_VERSION"), ".ss2save"));
        let weapons = empty_hands();
        let save = SaveGame::of(info(), &fixture_session(), Some(&weapons)).expect("encodes");
        save.write(&path).expect("writes");
        let _ = std::fs::remove_file(backup_path(&path));
    }
    let saves: Vec<_> = files_in(&fixtures())
        .into_iter()
        .filter(|name| name.ends_with(".ss2save"))
        .collect();
    assert!(saves.len() >= 2, "{saves:?}");
    for name in saves {
        the_fixture_loads(&fixtures().join(name));
    }
}

fn the_fixture_loads(path: &Path) {
    let save = SaveGame::read(path).unwrap_or_else(|e| {
        panic!(
            "the committed save {} does not read: {e}\n{WHAT_TO_DO}",
            path.display()
        )
    });
    assert_eq!(save.info.name, "Before the bridge");
    assert!(save.info.format <= FORMAT);
    save.read_state()
        .unwrap_or_else(|e| panic!("the committed save is refused: {e}\n{WHAT_TO_DO}"));
    let mut loaded = session();
    assert_ne!(loaded.feet(), fixture_session().feet());
    loaded
        .load_state(&save.state)
        .map_err(|e| save.explain(e))
        .unwrap_or_else(|e| panic!("the committed save does not load: {e}\n{WHAT_TO_DO}"));
    assert_eq!((loaded.health(), loaded.armor()), (37.0, 12.0));
    // Nothing the old file named is gone from what this build writes: a field renamed or removed would load as
    // its default and lose what the player had.
    let then = paths_of(&save.state);
    let now = paths_of(&loaded.save_state().expect("encodes"));
    let lost: Vec<_> = then.difference(&now).collect();
    assert!(lost.is_empty(), "no longer saved: {lost:?}\n{WHAT_TO_DO}");
}

#[test]
fn a_frozen_state_encodes_to_the_bytes_of_the_state_it_was_taken_from() {
    fn assert_send<T: Send + 'static>() {}
    assert_send::<crate::play::FrozenState>();
    let mut played = fixture_session();
    let frozen = played.freeze_state();
    let before = played.save_state().expect("encodes");
    // The session plays on; the frozen state is of the moment it was taken.
    play(&mut played, &PlayInput::default(), 30);
    assert_eq!(frozen.encode().expect("encodes"), before);
    assert_ne!(played.save_state().expect("encodes"), before);
}
