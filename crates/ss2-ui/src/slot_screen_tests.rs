use ss2_core::input::NavInput;

use crate::data_wizard::WizardInput;

use super::*;

fn entries(n: usize) -> Vec<SlotEntry> {
    (0..n)
        .map(|i| {
            SlotEntry::new(
                &format!("save_{i:04}.ss2save"),
                &format!("SAVE {i:04}"),
                "1_1_jungle",
                "Jungle",
            )
        })
        .collect()
}

fn nav(screen: &mut SlotScreen, input: NavInput) -> Option<SlotCommand> {
    screen.handle(UiInput::Nav(input))
}

fn centre(r: Rect) -> Vec2 {
    Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }
}

#[test]
fn the_load_screen_loads_the_focused_save() {
    let mut screen = SlotScreen::new(SlotMode::Load, entries(3));
    nav(&mut screen, NavInput::Down);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::Load("save_0001.ss2save".to_string()))
    );
    assert_eq!(nav(&mut screen, NavInput::Back), Some(SlotCommand::Back));
}

#[test]
fn an_empty_load_screen_does_nothing() {
    let mut screen = SlotScreen::new(SlotMode::Load, Vec::new());
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert_eq!(nav(&mut screen, NavInput::Down), None);
    assert!(screen.view().rows.is_empty());
    assert!(screen.view().detail.is_none());
}

/// T03-146: the name popup and the overwrite question are not scrolled by a finger.
#[test]
fn a_popup_over_the_saves_is_not_scrolled_by_a_finger() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    assert!(screen.scrollable());
    nav(&mut screen, NavInput::Activate);
    assert!(screen.naming() && !screen.scrollable());
    nav(&mut screen, NavInput::Back);
    assert!(screen.scrollable());
    nav(&mut screen, NavInput::Down);
    nav(&mut screen, NavInput::Activate);
    assert!(
        screen.asking() && !screen.scrollable(),
        "the overwrite question"
    );
}

#[test]
fn the_save_screen_starts_on_the_new_slot() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    assert_eq!(screen.view().rows[0].label, "NEW SAVE");
    assert!(screen.view().detail.is_none());
    // The new slot asks for a name first, with the level's on offer.
    screen.set_default_name("Jungle");
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(screen.naming());
    assert_eq!(screen.view().naming.expect("popup").text, "Jungle");
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::SaveNew("Jungle".to_string()))
    );
    assert!(!screen.naming());
}

#[test]
fn a_typed_name_is_saved_and_escape_cancels_the_popup() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    screen.set_default_name("Jungle");
    nav(&mut screen, NavInput::Activate);
    for _ in 0..6 {
        screen.handle_typing(WizardInput::Backspace);
    }
    screen.handle_typing(WizardInput::Text("Bridge".to_string()));
    // Back cancels the popup, not the screen; nothing is saved and the list is as it was.
    assert_eq!(nav(&mut screen, NavInput::Back), None);
    assert!(!screen.naming());
    assert_eq!(screen.focus(), 0);
    nav(&mut screen, NavInput::Activate);
    // The name on offer is back, not what was typed before.
    assert_eq!(screen.view().naming.expect("popup").text, "Jungle");
    for _ in 0..6 {
        screen.handle_typing(WizardInput::Backspace);
    }
    screen.handle_typing(WizardInput::Text("Bridge".to_string()));
    assert_eq!(
        screen.handle_typing(WizardInput::Ui(UiInput::Nav(NavInput::Activate))),
        Some(SlotCommand::SaveNew("Bridge".to_string()))
    );
}

#[test]
fn a_save_is_overwritten_only_after_a_yes() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    nav(&mut screen, NavInput::Down);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(screen.asking());
    // The question starts on "yes" and swallows "back".
    assert_eq!(nav(&mut screen, NavInput::Back), None);
    assert!(screen.asking());
    assert!(screen.view().confirm.expect("asks").yes_focused);
    // A yes asks for the name, with the old one in the field.
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(!screen.asking());
    assert_eq!(screen.view().naming.expect("popup").text, "SAVE 0000");
    screen.handle_typing(WizardInput::Text("!".to_string()));
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::Overwrite(
            "save_0000.ss2save".to_string(),
            "SAVE 0000!".to_string()
        ))
    );
    // "No" closes the question, not the screen.
    nav(&mut screen, NavInput::Activate);
    nav(&mut screen, NavInput::Right);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(!screen.asking());
}

#[test]
fn the_pointer_picks_rows_and_answers() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(3));
    let row = centre(screen.view().rows[2].rect);
    screen.handle(UiInput::PointerMoved(row));
    assert!(screen.view().rows[2].focused);
    screen.handle(UiInput::PointerPressed(row));
    assert_eq!(screen.handle(UiInput::PointerReleased(row)), None);
    let view = screen.view();
    let confirm = view.confirm.expect("asks");
    assert_eq!(confirm.name, "SAVE 0001");
    let yes = centre(confirm.yes);
    screen.handle(UiInput::PointerPressed(yes));
    assert_eq!(screen.handle(UiInput::PointerReleased(yes)), None);
    let ok = centre(screen.view().naming.expect("asks the name").ok);
    screen.handle(UiInput::PointerPressed(ok));
    assert_eq!(
        screen.handle(UiInput::PointerReleased(ok)),
        Some(SlotCommand::Overwrite(
            "save_0001.ss2save".to_string(),
            "SAVE 0001".to_string()
        ))
    );
    let back = centre(SlotScreen::back_rect());
    screen.handle(UiInput::PointerPressed(back));
    assert_eq!(
        screen.handle(UiInput::PointerReleased(back)),
        Some(SlotCommand::Back)
    );
}

#[test]
fn a_long_list_scrolls_with_the_focus_and_the_wheel() {
    let mut screen = SlotScreen::new(SlotMode::Load, entries(20));
    for _ in 0..VISIBLE_ROWS {
        nav(&mut screen, NavInput::Down);
    }
    let view = screen.view();
    assert_eq!(view.rows.len(), VISIBLE_ROWS);
    assert!(view.more_above && view.more_below);
    assert!(view.rows.iter().any(|r| r.focused));
    screen.wheel(100.0);
    assert!(!screen.view().more_above);
    screen.wheel(-1000.0);
    assert!(!screen.view().more_below);
    // Up from the first row wraps to the last.
    let mut screen = SlotScreen::new(SlotMode::Load, entries(20));
    nav(&mut screen, NavInput::Up);
    assert_eq!(screen.focused().map(|e| e.name.as_str()), Some("SAVE 0019"));
}

#[test]
fn a_finger_dragging_the_list_moves_the_rows_with_it() {
    let mut screen = SlotScreen::new(SlotMode::Load, entries(20));
    let pitch = row_rect(1).y - row_rect(0).y;
    assert!(!screen.view().more_above);
    // The finger moves up the screen: the list goes on down, a row for every row-height of the finger's travel.
    screen.pan(-3.0 * pitch);
    assert!(screen.view().more_above);
    screen.pan(3.0 * pitch);
    assert!(!screen.view().more_above, "and back where it was");
    screen.pan(-1.0e6);
    assert!(!screen.view().more_below, "stops at the end");
}

#[test]
fn back_from_a_page_below_returns_to_the_list() {
    // T10-157: the movies' episode page.
    let top = vec![SlotEntry::new("episode:a", "A", "", "")];
    let mut screen = SlotScreen::new(SlotMode::Movies, top);
    screen.open_sub(vec![SlotEntry::new("m.ogv", "M", "", "")]);
    assert_eq!(screen.focused().map(|e| e.name.as_str()), Some("M"));
    assert_eq!(screen.handle(UiInput::Nav(NavInput::Back)), None);
    assert_eq!(screen.focused().map(|e| e.name.as_str()), Some("A"));
    assert_eq!(
        screen.handle(UiInput::Nav(NavInput::Back)),
        Some(SlotCommand::Back)
    );
}

#[test]
fn left_and_right_move_the_focused_mod_and_still_page_the_other_lists() {
    let entry = |id: &str| SlotEntry::new(id, id, "", "");
    let mut screen = SlotScreen::new(SlotMode::Mods, vec![entry("a"), entry("b")]);
    screen.focus_file("b");
    assert_eq!(
        screen.handle(UiInput::Nav(NavInput::Left)),
        Some(SlotCommand::Move("b".to_owned(), false))
    );
    assert_eq!(
        screen.handle(UiInput::Nav(NavInput::Right)),
        Some(SlotCommand::Move("b".to_owned(), true))
    );
    assert_eq!(screen.focus(), 1);
    let mut load = SlotScreen::new(SlotMode::Load, vec![entry("a"), entry("b")]);
    load.focus_file("b");
    assert_eq!(load.handle(UiInput::Nav(NavInput::Left)), None);
}

/// T10-224: a page further ends at the last row and a page back at the first, in a list shorter than a page too.
#[test]
fn left_and_right_stop_at_the_ends_of_a_list() {
    let entry = |n: usize| SlotEntry::new(&n.to_string(), "", "", "");
    for len in [3, 30] {
        let mut load = SlotScreen::new(SlotMode::Load, (0..len).map(entry).collect());
        nav(&mut load, NavInput::Down);
        for _ in 0..len {
            let before = load.focus();
            nav(&mut load, NavInput::Right);
            assert!(
                load.focus() >= before,
                "{len}: {before} to {}",
                load.focus()
            );
        }
        assert_eq!(load.focus(), len - 1);
        for _ in 0..len {
            nav(&mut load, NavInput::Left);
        }
        assert_eq!(load.focus(), 0);
    }
}

#[test]
fn a_player_is_thrown_out_only_after_a_yes() {
    let player = |file: &str, name: &str| SlotEntry::new(file, name, "", "");
    let mut screen = SlotScreen::new(
        SlotMode::Players,
        vec![player("1:Ann", "Ann"), player("2:Bo", "Bo")],
    );
    nav(&mut screen, NavInput::Down);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert_eq!(screen.view().confirm.unwrap().name, "Bo");
    assert_eq!(nav(&mut screen, NavInput::Activate), None, "no comes first");
    nav(&mut screen, NavInput::Activate);
    nav(&mut screen, NavInput::Left);
    // Ann leaves while it is asked: the question stays with Bo.
    screen.set_entries(vec![player("2:Bo", "Bo")]);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::Load("2:Bo".to_string()))
    );
}

/// T10-151: a level is voted for after a question that opens on "yes": nothing is lost by a vote.
#[test]
fn a_level_is_voted_for_after_a_question() {
    let level = |id: &str, name: &str| SlotEntry::new(id, name, id, name);
    let levels = vec![level("1_1", "Jungle"), level("1_2", "Village")];
    let mut screen = SlotScreen::new(SlotMode::Levels, levels);
    nav(&mut screen, NavInput::Down);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert_eq!(screen.view().confirm.unwrap().name, "Village");
    let chosen = nav(&mut screen, NavInput::Activate);
    assert_eq!(chosen, Some(SlotCommand::Load("1_2".to_string())));
    assert!(!screen.asking());
}

#[test]
fn the_question_goes_when_the_player_it_is_about_leaves() {
    let player = |file: &str, name: &str| SlotEntry::new(file, name, "", "");
    let mut screen = SlotScreen::new(SlotMode::Players, vec![player("1:Ann", "Ann")]);
    nav(&mut screen, NavInput::Activate);
    nav(&mut screen, NavInput::Left);
    // Another player takes the seat.
    screen.set_entries(vec![player("1:Cy", "Cy")]);
    assert!(!screen.asking());
    screen.set_entries(Vec::new());
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
}

/// T09-855: a list redone every frame (the players of a co-op game) stays where the wheel left it.
#[test]
fn a_redone_list_keeps_its_scroll_and_its_focus() {
    let mut screen = SlotScreen::new(SlotMode::Players, entries(VISIBLE_ROWS + 5));
    screen.wheel(-2.0);
    let scrolled = screen.scroll;
    assert!(scrolled > 0);
    screen.refresh_entries(entries(VISIBLE_ROWS + 5));
    assert_eq!((screen.scroll, screen.focus()), (scrolled, 0));
    // The focus follows its player when one above him leaves, and a shorter list is not scrolled past its end.
    nav(&mut screen, NavInput::Down);
    nav(&mut screen, NavInput::Down);
    screen.wheel(-10.0);
    screen.refresh_entries(entries(VISIBLE_ROWS + 5).split_off(1));
    assert_eq!(screen.focused().unwrap().file, "save_0002.ss2save");
    assert_eq!(screen.scroll, screen.max_scroll());
}

// T03-072: a tap just beside the list counts for the row, one by "back" does not.
#[test]
fn a_tap_just_off_a_save_counts_for_it() {
    let screen = SlotScreen::new(SlotMode::Save, Vec::new());
    let row = row_rect(0);
    let near = Vec2 {
        x: row.x - 2.0,
        y: row.y + 5.0,
    };
    assert_eq!(screen.row_at(near), None);
    assert_eq!(screen.row_at(screen.snap_tap(near, 100.0)), Some(0));
    let back = SlotScreen::back_rect();
    let on_back = Vec2 {
        x: back.x + 1.0,
        y: back.y + 1.0,
    };
    assert_eq!(screen.snap_tap(on_back, 100.0), on_back);
}

/// T08-099: the note stands under the list; a message takes its place until the next key.
#[test]
fn a_note_stands_whenever_there_is_no_message() {
    let mut screen = SlotScreen::new(SlotMode::Players, entries(2));
    assert_eq!(screen.view().message, None);
    screen.set_note(Some("Others join at X".into()));
    screen.set_message("Ann was thrown out.");
    assert_eq!(screen.view().message, Some("Ann was thrown out."));
    nav(&mut screen, NavInput::Down);
    assert_eq!(screen.view().message, Some("Others join at X"));
}

/// T10-166: a demo of the list plays; nothing happened when one was chosen.
#[test]
fn a_demo_is_chosen_from_its_list() {
    let mut screen = SlotScreen::new(SlotMode::Demos, entries(2));
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::Load("save_0000.ss2save".to_string()))
    );
}

/// What a thumb needs, in canvas units, on the phone of T03-106 (7.5 mm at 395 pixels to the inch).
const THUMB: f32 = 116.6;

#[test]
fn with_a_finger_the_saves_are_rows_a_thumb_presses_and_a_drag_scrolls_them() {
    crate::finger::with_press(Some(THUMB), || {
        let mut screen = SlotScreen::new(SlotMode::Load, entries(12));
        let view = screen.view();
        let shown = view.rows.len();
        assert!((3..VISIBLE_ROWS).contains(&shown), "{shown}");
        for row in &view.rows {
            assert!(row.rect.h >= THUMB * 0.96, "{:?}", row.rect);
            assert!(row.rect.y + row.rect.h <= 900.0, "{:?}", row.rect);
        }
        let before = screen.view().rows[0].label.clone();
        screen.pan(-3.0 * THUMB);
        assert_ne!(
            screen.view().rows[0].label,
            before,
            "the rows follow the finger"
        );
        assert!(SlotScreen::back_rect().h >= THUMB);
    });
}

/// T03-061: an empty mod page says what to do, and it is not the same on a phone (the import copies the mods: choose the folder
/// again) as on a PC (the files go into `Content`). No other empty page has a hint.
#[test]
fn the_empty_mod_page_says_how_a_mod_gets_in() {
    let phone = crate::finger::with_press(Some(60.0), || SlotMode::Mods.nothing_to_do());
    let pc = crate::finger::with_press(None, || SlotMode::Mods.nothing_to_do());
    let (phone, pc) = (phone.unwrap(), pc.unwrap());
    assert!(
        phone.contains("Choose Game Folder") && phone.contains("phone"),
        "{phone}"
    );
    assert!(
        pc.contains("Content") && pc.contains(".gro") && !pc.contains("Choose Game Folder"),
        "{pc}"
    );
    for mode in [
        SlotMode::Save,
        SlotMode::Load,
        SlotMode::Movies,
        SlotMode::Demos,
        SlotMode::Players,
        SlotMode::Levels,
    ] {
        assert_eq!(mode.nothing_to_do(), None);
    }
    // Both are sentences of the catalog, with a line in German and in Russian that keeps the label of the menu entry and the file kinds.
    for text in [phone, pc] {
        assert!(crate::own_text::is_known(text), "{text}");
        for folder in ["deu", "rus"] {
            let said = crate::own_text::say(&crate::l10n::own_table(folder), text);
            assert_ne!(said, text, "{folder}");
            for kept in [".mod", ".nfo", "Content"]
                .into_iter()
                .filter(|k| text.contains(k))
            {
                assert!(said.contains(kept), "{folder}: {kept} in {said}");
            }
            // The entry of the main menu is said in the language too, as the menu says it (`SS2RSMenu.ChooseFolder`).
            if text.contains("Choose Game Folder") {
                let entry = if folder == "deu" {
                    "Spielordner w"
                } else {
                    "папку с игрой"
                };
                assert!(
                    !said.contains("Choose Game Folder") && said.contains(entry),
                    "{folder}: {said}"
                );
            }
        }
    }
}
