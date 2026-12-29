use ss2_core::input::NavInput;

use super::*;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_string()).collect()
}

fn nav(screen: &mut ProfileScreen, input: NavInput) -> Option<ProfileCommand> {
    screen.handle(UiInput::Nav(input))
}

fn typed(screen: &mut ProfileScreen, text: &str) -> Option<ProfileCommand> {
    screen.handle_typing(WizardInput::Text(text.to_string()))
}

fn clear(screen: &mut ProfileScreen) {
    for _ in 0..40 {
        screen.handle_typing(WizardInput::Backspace);
    }
}

fn centre(r: Rect) -> Vec2 {
    Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    }
}

#[test]
fn a_name_is_trimmed_not_empty_and_not_taken() {
    let taken = names(&["Serious Sam", "Mia"]);
    assert_eq!(check_name("  Pete ", &taken, None), Ok("Pete".to_string()));
    assert_eq!(
        check_name("   ", &taken, None),
        Err(ProfileProblem::TooShort)
    );
    assert_eq!(
        check_name("mia", &taken, None),
        Err(ProfileProblem::Duplicate)
    );
    // A profile may keep its own name, or change its capitals.
    assert_eq!(check_name("MIA", &taken, Some(1)), Ok("MIA".to_string()));
    assert_eq!(
        check_name("Mia", &taken, Some(0)),
        Err(ProfileProblem::Duplicate)
    );
}

#[test]
fn the_offered_name_is_the_first_free_of_the_originals_then_a_count() {
    assert_eq!(next_name(&[]), "Serious Sam");
    assert_eq!(next_name(&names(&["Serious Sam"])), "Serious Sammy");
    let all: Vec<String> = PROPOSALS.iter().map(|n| (*n).to_string()).collect();
    assert_eq!(next_name(&all), "Serious Sam 1");
    let mut more = all;
    more.push("serious sam 1".to_string());
    assert_eq!(next_name(&more), "Serious Sam 2");
}

#[test]
fn enter_chooses_the_focused_profile_and_the_list_starts_on_the_one_in_use() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia", "Pete"]), 1);
    assert_eq!(screen.focus(), 1);
    assert!(screen.view().rows[1].right.contains("IN USE"));
    nav(&mut screen, NavInput::Down);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Choose(2))
    );
    assert_eq!(nav(&mut screen, NavInput::Back), Some(ProfileCommand::Back));
}

#[test]
fn the_last_row_makes_a_new_profile_under_the_name_on_offer() {
    let mut screen = ProfileScreen::new(names(&["Serious Sam"]), 0);
    nav(&mut screen, NavInput::Down);
    assert_eq!(screen.view().rows[1].label, "NEW PROFILE");
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(screen.naming());
    let popup = screen.view().naming.expect("popup");
    assert_eq!(
        (popup.title, popup.text.as_str()),
        (NEW_TITLE, "Serious Sammy")
    );
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Create("Serious Sammy".to_string()))
    );
    assert!(!screen.popup_open());
}

#[test]
fn a_bad_name_is_told_in_a_message_and_asked_for_again_as_typed() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia"]), 0);
    screen.begin_new();
    clear(&mut screen);
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    let notice = screen.view().notice.expect("message");
    assert_eq!(notice.lines.join(" "), ProfileProblem::TooShort.message());
    // Back is swallowed; Enter answers and the name is asked for again.
    nav(&mut screen, NavInput::Back);
    assert!(screen.view().notice.is_some());
    nav(&mut screen, NavInput::Activate);
    assert!(screen.naming());
    typed(&mut screen, "mia");
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    let notice = screen.view().notice.expect("message");
    assert_eq!(notice.lines.join(" "), ProfileProblem::Duplicate.message());
    nav(&mut screen, NavInput::Activate);
    assert_eq!(screen.view().naming.expect("popup").text, "mia");
    // Cancelling the name closes it all.
    assert_eq!(nav(&mut screen, NavInput::Back), None);
    assert!(!screen.popup_open());
}

#[test]
fn a_profile_is_renamed_from_its_own_name_and_a_same_name_changes_nothing() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia"]), 0);
    nav(&mut screen, NavInput::Down);
    screen.begin_rename();
    let popup = screen.view().naming.expect("popup");
    assert_eq!((popup.title, popup.text.as_str()), (RENAME_TITLE, "Mia"));
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(!screen.popup_open());
    screen.begin_rename();
    clear(&mut screen);
    typed(&mut screen, "Maya");
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Rename(1, "Maya".to_string()))
    );
}

/// T03-146: a popup over the list is not scrolled by a finger: a thumb that rolls on YES must not cancel the tap.
#[test]
fn a_popup_over_the_list_is_not_scrolled_by_a_finger() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia"]), 0);
    assert!(screen.scrollable());
    screen.begin_delete();
    assert!(screen.popup_open() && !screen.scrollable());
    nav(&mut screen, NavInput::Activate);
    assert!(screen.scrollable(), "and it is, the popup gone");
}

#[test]
fn deleting_asks_first_and_only_yes_deletes() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia"]), 0);
    screen.set_kept(Some(0));
    // The first profile is kept: a message, no question.
    screen.begin_delete();
    assert!(screen.view().notice.is_some());
    nav(&mut screen, NavInput::Activate);
    nav(&mut screen, NavInput::Down);
    screen.begin_delete();
    let ask = screen.view().question.expect("question");
    assert!(ask.lines[0].contains("delete this player"));
    assert!(!ask.yes_focused, "no is focused first");
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    assert!(!screen.popup_open());
    screen.begin_delete();
    nav(&mut screen, NavInput::Left);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Delete(1))
    );
}

#[test]
fn the_full_list_refuses_a_new_profile_with_a_message() {
    let many: Vec<String> = (0..MAX_PROFILES).map(|i| format!("P{i}")).collect();
    let mut screen = ProfileScreen::new(many, 0);
    screen.begin_new();
    assert!(!screen.naming());
    assert!(screen.view().notice.is_some());
}

#[test]
fn the_list_scrolls_with_the_focus_and_the_pointer_chooses() {
    let many: Vec<String> = (0..14).map(|i| format!("P{i}")).collect();
    let mut screen = ProfileScreen::new(many, 0);
    assert!(screen.view().more_below && !screen.view().more_above);
    nav(&mut screen, NavInput::Up);
    assert_eq!(screen.focus(), 14, "up from the first wraps to NEW PROFILE");
    let view = screen.view();
    assert!(view.more_above && !view.more_below);
    assert_eq!(view.rows.len(), VISIBLE_ROWS);
    assert!(view.rows.last().is_some_and(|r| r.focused));
    // Press and release on the second visible row (profile 5, the list being scrolled by 4).
    let row = view.rows[1].rect;
    screen.handle(UiInput::PointerPressed(centre(row)));
    assert_eq!(
        screen.handle(UiInput::PointerReleased(centre(row))),
        Some(ProfileCommand::Choose(5))
    );
    screen.handle(UiInput::PointerPressed(centre(back_rect())));
    assert_eq!(
        screen.handle(UiInput::PointerReleased(centre(back_rect()))),
        Some(ProfileCommand::Back)
    );
}

#[test]
fn new_names_replace_the_list_and_close_what_is_open() {
    let mut screen = ProfileScreen::new(names(&["Sam"]), 0);
    screen.begin_new();
    screen.set_profiles(names(&["Sam", "Mia"]), 1, 1);
    assert!(!screen.popup_open());
    assert_eq!(screen.focus(), 1);
    assert_eq!(screen.names().len(), 2);
}

#[test]
fn a_finger_dragging_the_list_moves_the_rows_with_it() {
    let many: Vec<String> = (0..30).map(|i| format!("Player {i}")).collect();
    let mut screen = ProfileScreen::new(many, 0);
    let pitch = row_rect(1).y - row_rect(0).y;
    assert!(!screen.view().more_above);
    screen.pan(-4.0 * pitch);
    assert!(screen.view().more_above);
    screen.pan(4.0 * pitch);
    assert!(!screen.view().more_above, "and back where it was");
    screen.pan(-1.0e6);
    assert!(!screen.view().more_below, "stops at the end");
}

#[test]
fn a_list_for_the_settings_opens_the_page_of_links_over_itself() {
    let mut screen = ProfileScreen::for_settings(names(&["Sam", "Mia"]), 1);
    assert!(screen.is_for_settings() && !screen.in_settings());
    // Choosing a profile is the host's to answer: it puts the profile in force and then opens the page.
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Choose(1))
    );
    screen.open_settings();
    let view = screen.view();
    assert!(view.rows.is_empty() && !view.more_below);
    let hub = view.hub.expect("the page of links");
    let labels: Vec<_> = hub.iter().map(|r| r.label).collect();
    assert_eq!(
        labels,
        [
            "CHANGE NAME",
            "KEYBOARD & MOUSE CONTROLS",
            "CONTROLLER CONTROLS",
            "ADVANCED OPTIONS",
            "MULTIPLAYER CHARACTERS"
        ]
    );
    assert!(hub[0].focused);
}

#[test]
fn the_links_walk_wrap_and_open_their_pages_and_back_returns_to_the_list() {
    let mut screen = ProfileScreen::new(names(&["Sam"]), 0);
    screen.open_settings();
    nav(&mut screen, NavInput::Up);
    assert_eq!(screen.focus(), 4, "up from the first wraps to the last");
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Open(HubLink::Characters))
    );
    for _ in 0..3 {
        nav(&mut screen, NavInput::Down);
    }
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Open(HubLink::Controller))
    );
    nav(&mut screen, NavInput::Down);
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Open(HubLink::Advanced))
    );
    // Back leaves the page for the list, and from the list it leaves the screen.
    assert_eq!(nav(&mut screen, NavInput::Back), None);
    assert!(!screen.in_settings() && screen.view().hub.is_none());
    assert_eq!(nav(&mut screen, NavInput::Back), Some(ProfileCommand::Back));
}

#[test]
fn change_name_asks_for_the_name_of_the_profile_in_use_and_renames_it() {
    let mut screen = ProfileScreen::new(names(&["Sam", "Mia"]), 1);
    screen.open_settings();
    assert_eq!(nav(&mut screen, NavInput::Activate), None);
    let popup = screen.view().naming.expect("the name popup");
    assert_eq!((popup.title, popup.text.as_str()), (RENAME_TITLE, "Mia"));
    clear(&mut screen);
    typed(&mut screen, "Maya");
    assert_eq!(
        nav(&mut screen, NavInput::Activate),
        Some(ProfileCommand::Rename(1, "Maya".to_string()))
    );
    // The page is still up under the popup, and the host's new names keep it.
    assert!(screen.in_settings());
    screen.set_profiles(names(&["Sam", "Maya"]), 1, 1);
    assert!(screen.in_settings() && !screen.popup_open());
}

#[test]
fn the_pointer_hits_the_links_and_the_back_entry() {
    let mut screen = ProfileScreen::new(names(&["Sam"]), 0);
    screen.open_settings();
    let click = |screen: &mut ProfileScreen, at: Vec2| {
        screen.handle(UiInput::PointerPressed(at));
        screen.handle(UiInput::PointerReleased(at))
    };
    let at = centre(profile_hub::link_rect(1));
    assert_eq!(
        click(&mut screen, at),
        Some(ProfileCommand::Open(HubLink::Controls))
    );
    assert_eq!(screen.focus(), 1);
    // A press that moves off its link before the release does nothing.
    screen.handle(UiInput::PointerPressed(at));
    assert_eq!(
        screen.handle(UiInput::PointerReleased(centre(profile_hub::link_rect(3)))),
        None
    );
    assert_eq!(click(&mut screen, centre(back_rect())), None);
    assert!(!screen.in_settings());
}

#[test]
fn the_page_of_settings_by_itself_leaves_on_back_and_keeps_the_profiles() {
    let mut screen = ProfileScreen::for_settings(names(&["Sam", "Mia"]), 1);
    screen.open_settings_only();
    // The list is not behind the page: neither of its keys acts on it.
    screen.begin_delete();
    screen.begin_new();
    assert!(!screen.naming());
    assert_eq!(nav(&mut screen, NavInput::Back), Some(ProfileCommand::Back));
    assert!(screen.in_settings(), "the list never comes up");
}

// T03-072: a tap just beside a profile's row counts for it.
#[test]
fn a_tap_just_off_a_profile_counts_for_it() {
    let screen = ProfileScreen::new(names(&["Serious Sam", "Mia"]), 0);
    let row = row_rect(1);
    let near = Vec2 {
        x: row.x + row.w + 3.0,
        y: row.y + row.h / 2.0,
    };
    assert_eq!(screen.row_at(near), None);
    assert_eq!(screen.row_at(screen.snap_tap(near, 100.0)), Some(1));
}

/// T10-166: a profile could be made with every device but deleted with the Delete key alone. The pad's Y deletes the
/// focused one, and "delete" in the bar takes the profile clicked next: on its way there the pointer moves the focus.
#[test]
fn a_profile_is_made_and_deleted_with_the_pad_alone_and_with_the_mouse_alone() {
    let mut pad = ProfileScreen::new(names(&["Sam", "Mia", "Pete"]), 0);
    nav(&mut pad, NavInput::Down);
    pad.side(Side::Second);
    assert!(pad.view().question.is_some());
    assert_eq!(nav(&mut pad, NavInput::Left), None); // from "no" to "yes"
    if !pad.view().question.unwrap().yes_focused {
        nav(&mut pad, NavInput::Right);
    }
    assert_eq!(
        nav(&mut pad, NavInput::Activate),
        Some(ProfileCommand::Delete(1))
    );
    pad.side(Side::First);
    assert!(pad.naming());

    let click = |screen: &mut ProfileScreen, at: Vec2| {
        screen.handle(UiInput::PointerMoved(at));
        screen.handle(UiInput::PointerPressed(at));
        screen.handle(UiInput::PointerReleased(at))
    };
    let mut mouse = ProfileScreen::new(names(&["Sam", "Mia", "Pete"]), 0);
    mouse.handle(UiInput::PointerMoved(centre(row_rect(2))));
    click(&mut mouse, centre(Side::Second.rect()));
    assert!(mouse.view().deleting && mouse.view().question.is_none());
    assert_eq!(click(&mut mouse, centre(row_rect(1))), None);
    let yes = centre(mouse.view().question.expect("asked").yes);
    assert_eq!(click(&mut mouse, yes), Some(ProfileCommand::Delete(1)));
    assert!(!mouse.view().deleting);
    // Back leaves the choice, not the screen.
    click(&mut mouse, centre(Side::Second.rect()));
    assert_eq!(nav(&mut mouse, NavInput::Back), None);
    assert_eq!(
        click(&mut mouse, centre(row_rect(1))),
        Some(ProfileCommand::Choose(1))
    );
    click(&mut mouse, centre(Side::First.rect()));
    assert!(mouse.naming());
}
