use super::*;
use ss2_platform_api::GamepadId;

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

/// T10-170: a row's text is its names with a separator between them, so every name has to come back out of it beside any other.
#[test]
fn every_key_survives_a_row_of_two() {
    for (_, name) in KEY_NAMES {
        for row in [["E", name], [name, "E"]] {
            assert_eq!(split_keys(&row.join(KEY_SEPARATOR)), row, "{name}");
        }
    }
}

/// T10-170: the numeric pad's keys, Caps Lock and the like are bound like any other key, are written to the file and read from it, and
/// a profile of the original that names them is understood.
#[test]
fn the_numeric_pad_can_be_bound() {
    let press = |key| InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    };
    for (code, name) in [
        (KeyCode::Numpad8, "Num 8"),
        (KeyCode::NumpadEnter, "Num Enter"),
        (KeyCode::NumpadDivide, "Num Slash"),
        (KeyCode::CapsLock, "Caps Lock"),
    ] {
        assert_eq!(
            capture_of(&press(code), false),
            Capture::Take(Some(name.to_owned()))
        );
    }
    assert_eq!(
        binding_named("Num /"),
        Some(key(KeyCode::NumpadDivide)),
        "as the original spells it"
    );
    let keys = KeyMap::standard().with_rows(|id| {
        (id == row_id(MOVE_FORWARD)).then(|| ["Num 8", "Num Slash"].join(KEY_SEPARATOR))
    });
    assert!(keys.has(MOVE_FORWARD, key(KeyCode::Numpad8)));
    assert!(keys.has(MOVE_FORWARD, key(KeyCode::NumpadDivide)));
    assert!(!keys.has(MOVE_FORWARD, key(KeyCode::Digit8)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    keys.save(&path).unwrap();
    assert_eq!(KeyMap::standard().load_over(Some(&path)), keys);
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
    // Every action has a row of keys and one of pad buttons.
    assert_eq!(map.rows().len(), 2 * ACTIONS.len());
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

/// T10-167: a file from before a standard binding existed is given it, but nothing the player chose is changed for it, and
/// what they take away afterwards stays away.
#[test]
fn an_older_file_gets_the_buttons_that_are_new_where_they_are_free() {
    let standard = KeyMap::standard();
    for (revision, action, binding) in ADDED {
        assert!((1..=REVISION).contains(&revision));
        assert!(
            standard.map.bindings(action).contains(&binding),
            "{action} {binding:?}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    // As a build of before wrote it: jump on another key, the pad's Y for the weapon before, no chat at all.
    let old =
        "[actions]\njump = [{ Key = \"R\" }]\nview_from_behind = [{ Key = \"H\" }]\nchat = []\n\
               fire = [{ Mouse = \"Left\" }, { Key = \"M\" }]\nscoreboard = [{ Key = \"F2\" }]\n\
               toggle_last_weapon = [{ GamepadButton = \"North\" }]\n"
            .replace("view_from_behind", THIRD_PERSON)
            .replace("chat", CHAT)
            .replace("fire =", &format!("{FIRE} ="))
            .replace("scoreboard", SCOREBOARD);
    std::fs::write(&path, old).unwrap();
    let read = standard.clone().load_over(Some(&path));
    assert_eq!(read.names(JUMP), ["R"]);
    let pads = |keys: &KeyMap, action| keys.pad_names(action);
    assert_eq!(pads(&read, SCOREBOARD).len(), 1, "new, and free");
    assert!(pads(&read, THIRD_PERSON).is_empty(), "the weapon has it");
    assert!(pads(&read, CHAT).is_empty(), "no chat was wanted");
    assert_eq!(read.names(FIRE).len(), 2, "its row is full");
    // Saved by this build and with the new button taken away: it does not come back.
    let without = read.with_rows(|id| (id == pad_row_id(SCOREBOARD)).then(String::new));
    without.save(&path).unwrap();
    assert_eq!(standard.load_over(Some(&path)), without);
}

/// T03-120: whoever had bound R or X before the reload key and the sprint switch came (a file of 0.1.1, or the profile of the
/// original) keeps that key to what he bound it to: it does not reload or switch the sprint as well.
#[test]
fn a_key_of_the_player_s_own_does_not_get_a_new_action_too() {
    let standard = KeyMap::standard();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    // As 0.1.1 wrote it: every action it knew, and its number.
    let write_old = |keys: &KeyMap| {
        keys.save(&path).unwrap();
        let mut file: toml::Table = std::fs::read_to_string(&path).unwrap().parse().unwrap();
        file.insert("revision".to_owned(), toml::Value::Integer(1));
        let actions = file["actions"].as_table_mut().unwrap();
        for new in [RELOAD, TOGGLE_SPRINT] {
            actions.remove(new).unwrap();
        }
        std::fs::write(&path, toml::to_string(&file).unwrap()).unwrap();
    };
    let own = standard.clone().with_rows(|id| match id {
        "key_use" => Some("R".to_owned()),
        "key_crouch" => Some("X".to_owned()),
        "key_reload" | "key_toggle_sprint" => Some(String::new()),
        _ => None,
    });
    write_old(&own);
    let read = standard.clone().load_over(Some(&path));
    assert_eq!(
        (read.names(USE), read.names(CROUCH)),
        (own.names(USE), own.names(CROUCH))
    );
    assert!(read.names(RELOAD).is_empty(), "R is for using things");
    assert!(read.names(TOGGLE_SPRINT).is_empty(), "X is for crouching");
    // Whoever had them free gets them.
    write_old(&standard);
    assert_eq!(standard.clone().load_over(Some(&path)), standard);
    // The same with the keys of the original's profile, and over it.
    let profile = BTreeMap::from([(USE.to_owned(), vec![key(KeyCode::R)])]);
    let from_profile = standard.clone().with_profile(&profile);
    assert_eq!(from_profile.names(USE), ["R"]);
    assert!(from_profile.names(RELOAD).is_empty());
    assert_eq!(from_profile.names(TOGGLE_SPRINT), ["X"]);
    // One that gives both the same key is as he had it.
    let profile = BTreeMap::from([
        (USE.to_owned(), vec![key(KeyCode::R)]),
        (RELOAD.to_owned(), vec![key(KeyCode::R)]),
    ]);
    assert_eq!(standard.with_profile(&profile).names(RELOAD), ["R"]);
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

#[test]
fn the_pads_rows_change_the_pads_buttons_and_leave_the_keys() {
    let keys = KeyMap::standard();
    let jump = |k: &KeyMap| k.bindings(JUMP).to_vec();
    let rows = keys.rows();
    let text = |id: String| rows.iter().find(|r| r.id == id).map(|r| r.default.clone());
    assert_eq!(text(row_id(JUMP)).as_deref(), Some("Space"));
    assert_eq!(text(pad_row_id(JUMP)).as_deref(), Some("Pad A"));
    assert_eq!(text(pad_row_id(FIRE)).as_deref(), Some("Right Trigger"));
    assert_eq!(
        text(pad_row_id(DISPLAY_NETRICSA)).as_deref(),
        Some("Pad Back")
    );

    let changed = keys
        .clone()
        .with_rows(|id| (id == pad_row_id(JUMP)).then(|| "Pad Y".to_owned()));
    assert_eq!(
        jump(&changed),
        [
            Binding::Key(KeyCode::Space),
            Binding::GamepadButton(GamepadButton::North)
        ]
    );
    let cleared = changed.with_rows(|id| (id == pad_row_id(JUMP)).then(String::new));
    assert_eq!(jump(&cleared), [Binding::Key(KeyCode::Space)]);
    // And the other way: a new key leaves the pad's button.
    let typed = keys
        .clone()
        .with_rows(|id| (id == row_id(JUMP)).then(|| "J".to_owned()));
    assert_eq!(
        jump(&typed),
        [
            Binding::Key(KeyCode::J),
            Binding::GamepadButton(GamepadButton::South)
        ]
    );
}

#[test]
fn every_pad_name_reads_back_and_is_no_keys_name() {
    let pads = PAD_NAMES
        .iter()
        .map(|(b, _)| Binding::GamepadButton(*b))
        .chain(TRIGGER_NAMES.iter().map(|(axis, _)| Binding::GamepadAxis {
            axis: *axis,
            positive: true,
        }));
    for pad in pads {
        let name = pad_name_of(pad).expect("a name");
        assert_eq!(binding_named(&name), Some(pad), "{name}");
        assert_eq!(name_of(pad), None);
    }
    assert_eq!(pad_name_of(Binding::Key(KeyCode::A)), None);
    assert_eq!(
        pad_name_of(Binding::GamepadButton(GamepadButton::Start)),
        None
    );
}

#[test]
fn a_waiting_row_takes_only_what_its_device_sends() {
    let pad = |button| InputEvent::GamepadButton {
        pad: GamepadId(0),
        button,
        pressed: true,
    };
    let press = |key| InputEvent::Key {
        key,
        pressed: true,
        repeat: false,
    };
    let click = InputEvent::MouseButton {
        button: MouseButton::Left,
        pressed: true,
    };
    let axis = |axis, value| InputEvent::GamepadAxis {
        pad: GamepadId(0),
        axis,
        value,
    };
    let take = |name: &str| Capture::Take(Some(name.to_owned()));
    // A row of pad buttons.
    assert_eq!(capture_of(&pad(GamepadButton::West), true), take("Pad X"));
    assert_eq!(
        capture_of(&axis(GamepadAxis::LeftTrigger, 0.9), true),
        take("Left Trigger")
    );
    assert_eq!(
        capture_of(&axis(GamepadAxis::LeftTrigger, 0.1), true),
        Capture::Pass
    );
    assert_eq!(
        capture_of(&axis(GamepadAxis::LeftStickY, 1.0), true),
        Capture::Pass
    );
    assert_eq!(
        capture_of(&pad(GamepadButton::Start), true),
        Capture::Take(None)
    );
    assert_eq!(capture_of(&pad(GamepadButton::Guide), true), Capture::Wait);
    assert_eq!(capture_of(&press(KeyCode::J), true), Capture::Wait);
    assert_eq!(
        capture_of(&press(KeyCode::Escape), true),
        Capture::Take(None)
    );
    assert_eq!(capture_of(&press(KeyCode::Delete), true), Capture::Clear);
    // T03-175: "delete" on a Mac's keyboard.
    assert!(is_delete(KeyCode::Backspace, true) && !is_delete(KeyCode::Backspace, false));
    assert_eq!(capture_of(&click, true), Capture::Take(None));
    // A row of keys.
    assert_eq!(capture_of(&press(KeyCode::J), false), take("J"));
    assert_eq!(capture_of(&click, false), take("Mouse Button 1"));
    assert_eq!(capture_of(&pad(GamepadButton::West), false), Capture::Pass);
}

#[test]
fn a_pad_row_is_saved_and_read_back() {
    let dir = std::env::temp_dir().join(format!("ss2-pad-bindings-{}", std::process::id()));
    let path = dir.join("bindings.toml");
    let keys = KeyMap::standard()
        .with_rows(|id| (id == pad_row_id(USE)).then(|| "Right Stick Click".to_owned()));
    keys.save(&path).expect("saved");
    let read = KeyMap::standard().load_over(Some(&path));
    assert_eq!(read, keys);
    let _ = std::fs::remove_dir_all(dir);
}

/// T09-219: every weapon key can be rebound on the Controls tab, for the keyboard and for the pad.
#[test]
fn every_weapon_action_has_a_row_of_keys_and_one_of_pad_buttons() {
    use crate::weapon_keys::{LAST_ACTION, NEXT_ACTION, PREVIOUS_ACTION};
    let rows: Vec<String> = KeyMap::standard()
        .rows()
        .into_iter()
        .map(|r| r.id)
        .collect();
    for action in SLOT_ACTIONS
        .into_iter()
        .chain([NEXT_ACTION, PREVIOUS_ACTION, LAST_ACTION])
    {
        assert!(rows.contains(&row_id(action)), "{action}");
        assert!(rows.contains(&pad_row_id(action)), "{action} on the pad");
    }
}

/// T10-166: what a player with a keyboard alone or a pad alone cannot do before he binds something himself; and no key or
/// button does two things.
#[test]
fn the_standard_bindings_leave_neither_the_keyboard_nor_the_pad_without_a_way() {
    let map = KeyMap::standard();
    let without = |has: &dyn Fn(&str) -> bool| -> Vec<&str> {
        (ACTIONS.iter().map(|a| a.id))
            .filter(|id| !has(id))
            .collect()
    };
    let keys = without(&|id| (map.bindings(id).iter()).any(|b| matches!(b, Binding::Key(_))));
    assert_eq!(keys, ["toggle_last_weapon"]);
    let pad = without(&|id| !map.pad_names(id).is_empty());
    let mut known = vec![
        // The sticks move and look.
        MOVE_FORWARD,
        MOVE_BACKWARD,
        MOVE_LEFT,
        MOVE_RIGHT,
        LOOK_LEFT,
        LOOK_RIGHT,
        LOOK_UP,
        LOOK_DOWN,
        // The pause menu saves and loads.
        QUICK_SAVE,
        QUICK_LOAD,
        FLY,
        // The shoulder buttons step through the weapons.
        "toggle_last_weapon",
        CHOOSE_LEFT,
        // A pad's sprint is the click of a stick, and an empty Colt reloads by itself.
        TOGGLE_SPRINT,
        RELOAD,
    ];
    known.extend(SLOT_ACTIONS);
    for id in &pad {
        assert!(known.contains(id), "a pad has no button for {id}");
    }
    assert_eq!(pad.len(), known.len());
    for a in &ACTIONS {
        for b in map.bindings(a.id) {
            assert_eq!(map.action_map().actions_using(*b).len(), 1, "{b:?}");
        }
    }
}

/// T10-168: F12 takes a screenshot wherever the player is and never reaches an action, so no row takes it, and no file gives it to one.
#[test]
fn the_screenshot_key_cannot_be_bound_to_an_action() {
    let f12 = InputEvent::Key {
        key: KeyCode::F12,
        pressed: true,
        repeat: false,
    };
    assert_eq!(capture_of(&f12, false), Capture::Pass, "a row of keys");
    assert_eq!(capture_of(&f12, true), Capture::Pass, "a row of buttons");
    assert!(is_reserved(key(KeyCode::F12)) && !is_reserved(key(KeyCode::F11)));
    // a row that names it
    let rows = KeyMap::standard().with_rows(|id| (id == "key_jump").then(|| "F12 / R".to_owned()));
    assert_eq!(rows.names(JUMP), ["R"]);
    // a file that has it
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    KeyMap::standard().save(&path).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replace(
        "[[actions.jump]]\nKey = \"Space\"\n",
        "[[actions.jump]]\nKey = \"F12\"\n\n[[actions.jump]]\nKey = \"R\"\n",
    );
    assert_ne!(edited, text, "{text}");
    std::fs::write(&path, edited).unwrap();
    let loaded = KeyMap::standard().load_over(Some(&path));
    assert_eq!(loaded.names(JUMP), ["R"]);
    assert!(!loaded.in_use(key(KeyCode::F12)));
    // a profile that has it
    let mut profile = BTreeMap::new();
    profile.insert(FLY.to_owned(), vec![key(KeyCode::F12), key(KeyCode::P)]);
    assert_eq!(KeyMap::standard().with_profile(&profile).names(FLY), ["P"]);
}

/// T10-168: one action the file cannot read keeps its standard keys and costs the other actions nothing.
#[test]
fn a_line_of_the_bindings_file_that_is_not_understood_costs_that_action_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bindings.toml");
    std::fs::write(
        &path,
        "revision = 1\n[actions]\njump = [{ Key = \"R\" }]\nuse = [{ Key = \"NoSuchKey\" }]\nfly = []\ncrouch = \"C\"\n",
    )
    .unwrap();
    let loaded = KeyMap::standard().load_over(Some(&path));
    assert_eq!(loaded.names(JUMP), ["R"], "what is understood is read");
    assert!(loaded.names(FLY).is_empty(), "an unbound action stays so");
    assert_eq!(loaded.names(USE), KeyMap::standard().names(USE));
    assert_eq!(loaded.names(CROUCH), KeyMap::standard().names(CROUCH));
    // text that is not TOML at all changes nothing
    std::fs::write(&path, "[actions\njump = [").unwrap();
    assert_eq!(
        KeyMap::standard().load_over(Some(&path)),
        KeyMap::standard()
    );
}
