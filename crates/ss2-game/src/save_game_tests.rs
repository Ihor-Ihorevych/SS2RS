use std::sync::Arc;

use ss2_core::math::Vec3;

use super::*;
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
        level_id: "test_room".to_string(),
        level_name: "Test room".to_string(),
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
