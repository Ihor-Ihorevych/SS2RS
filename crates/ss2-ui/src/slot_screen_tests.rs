use ss2_core::input::NavInput;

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

#[test]
fn the_save_screen_starts_on_the_new_slot() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    assert_eq!(screen.view().rows[0].label, "NEW SAVE");
    assert!(screen.view().detail.is_none());
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::SaveNew)
    );
}

#[test]
fn a_save_is_overwritten_only_after_a_yes() {
    let mut screen = SlotScreen::new(SlotMode::Save, entries(2));
    nav(&mut screen, NavInput::Down);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(screen.asking());
    // The question starts on "no".
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(!screen.asking());
    nav(&mut screen, NavInput::Activate);
    nav(&mut screen, NavInput::Left);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(SlotCommand::Overwrite("save_0000.ss2save".to_string()))
    );
    assert!(!screen.asking());
    // Back closes the question, not the screen.
    nav(&mut screen, NavInput::Activate);
    assert_eq!(nav(&mut screen, NavInput::Back), None);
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
    assert_eq!(
        screen.handle(UiInput::PointerReleased(yes)),
        Some(SlotCommand::Overwrite("save_0001.ss2save".to_string()))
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
