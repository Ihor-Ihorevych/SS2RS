use super::*;

fn key(k: KeyCode) -> Binding {
    Binding::Key(k)
}

#[test]
fn every_name_reads_back_to_its_key() {
    for (code, name) in KEY_NAMES {
        assert_eq!(binding_named(name), Some(key(code)), "{name}");
        assert_eq!(name_of(key(code)).as_deref(), Some(name));
        assert!(!name.contains(KEY_SEPARATOR));
    }
    for (button, name) in MOUSE_NAMES {
        assert_eq!(binding_named(name), Some(Binding::Mouse(button)));
    }
    assert_eq!(binding_named("left shift"), Some(key(KeyCode::ShiftLeft)));
    assert_eq!(
        binding_named("Left Control"),
        Some(key(KeyCode::ControlLeft))
    );
    assert_eq!(binding_named("Mouse Wheel Up"), None);
    assert_eq!(name_of(Binding::GamepadButton(GamepadButton::South)), None);
}

#[test]
fn the_standard_keys_are_the_ones_the_game_always_had() {
    let map = KeyMap::standard();
    assert!(map.has(MOVE_FORWARD, key(KeyCode::W)));
    assert!(map.has(CROUCH, key(KeyCode::ControlLeft)) && map.has(CROUCH, key(KeyCode::C)));
    assert!(map.has(USE, key(KeyCode::E)) && map.has(USE, key(KeyCode::F)));
    assert!(map.has(FLY, key(KeyCode::L)));
    // T10-008: the profile's "display Netricsa" key.
    assert!(map.has(DISPLAY_NETRICSA, key(KeyCode::Tab)));
    // T10-115: a pad's Back button opens Netricsa and its triggers fire.
    assert!(map.has(
        DISPLAY_NETRICSA,
        Binding::GamepadButton(ss2_platform_api::GamepadButton::Select)
    ));
    assert!(map.has(
        FIRE,
        Binding::GamepadAxis {
            axis: ss2_platform_api::GamepadAxis::RightTrigger,
            positive: true
        }
    ));
    assert!(map.has(FIRE, Binding::Mouse(MouseButton::Left)));
    assert!(map.has("weapon_slot_3", key(KeyCode::Digit3)));
    assert!(map.has(JUMP, Binding::GamepadButton(GamepadButton::South)));
    // Every action has a row and a distinct id.
    assert_eq!(map.rows().len(), ACTIONS.len());
    assert_eq!(map.row_text(MOVE_FORWARD), "W");
    assert_eq!(map.row_text(CROUCH), "Left Ctrl / C");
}

#[test]
fn a_profile_replaces_the_keys_but_keeps_the_pad() {
    let mut profile = BTreeMap::new();
    profile.insert(USE.to_owned(), vec![key(KeyCode::F), key(KeyCode::Enter)]);
    profile.insert(CROUCH.to_owned(), Vec::new());
    let map = KeyMap::standard().with_profile(&profile);
    assert_eq!(map.names(USE), ["F", "Enter"]);
    assert!(map.has(USE, Binding::GamepadButton(GamepadButton::West)));
    assert!(!map.has(USE, key(KeyCode::E)));
    // A profile without a key for an action leaves the standard one.
    assert!(map.has(CROUCH, key(KeyCode::C)));
}

#[test]
fn rows_give_the_keys_back_and_an_empty_row_unbinds() {
    let map = KeyMap::standard();
    let edited = map.clone().with_rows(|id| match id {
        "key_use" => Some("Q / Mouse Button 4".to_owned()),
        "key_fly" => Some(String::new()),
        _ => None,
    });
    assert_eq!(edited.names(USE), ["Q", "Mouse Button 4"]);
    assert!(edited.has(USE, Binding::GamepadButton(GamepadButton::West)));
    assert!(edited.names(FLY).is_empty());
    assert_eq!(edited.names(JUMP), map.names(JUMP));
}

#[test]
fn saved_bindings_load_back_and_an_unbound_action_stays_unbound() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    let edited = KeyMap::standard().with_rows(|id| match id {
        "key_jump" => Some("R".to_owned()),
        "key_toggle_last_weapon" => Some("Q".to_owned()),
        "key_fly" => Some(String::new()),
        _ => None,
    });
    edited.save(&path).unwrap();
    let loaded = KeyMap::standard().load_over(Some(&path));
    assert_eq!(loaded, edited);
    assert!(loaded.names(FLY).is_empty());
    // Over other defaults (a profile) the file still wins action by action.
    let mut profile = BTreeMap::new();
    profile.insert(FLY.to_owned(), vec![key(KeyCode::P)]);
    let over = KeyMap::standard()
        .with_profile(&profile)
        .load_over(Some(&path));
    assert!(over.names(FLY).is_empty());
    // A missing or broken file changes nothing.
    assert_eq!(
        KeyMap::standard().load_over(Some(&dir.path().join("none.toml"))),
        KeyMap::standard()
    );
    std::fs::write(&path, "not [valid").unwrap();
    assert_eq!(
        KeyMap::standard().load_over(Some(&path)),
        KeyMap::standard()
    );
}

#[test]
fn the_ini_gives_the_mouse() {
    let text = "inp_bMouseSmoothing = 1;\ninp_fMouseSensitivity = 1.5;\ninp_bInvertMouseY = 1;\n";
    assert_eq!(ini_value(text, "inp_fMouseSensitivity"), Some("1.5"));
    assert_eq!(ini_value(text, "inp_bInvertMouseY"), Some("1"));
    assert_eq!(ini_value(text, "nothing"), None);
}

#[test]
fn the_players_own_profile_reads() {
    let dir = ss2_testkit::require_game_data!();
    let Ok(game) = crate::level_session::GameData::open(&dir) else {
        return;
    };
    let imported = import_profile(game.vfs());
    // Whatever the install's active profile is, its movement keys are in it.
    if !imported.keys.is_empty() {
        assert!(
            imported.keys.contains_key(MOVE_FORWARD),
            "{:?}",
            imported.keys
        );
        assert!(imported.keys.len() >= 20, "{}", imported.keys.len());
    }
}
