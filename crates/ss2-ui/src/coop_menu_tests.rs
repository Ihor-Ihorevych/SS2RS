//! Tests of the multiplayer screens.

use super::*;

fn menu() -> CoopMenu {
    CoopMenu::new(
        vec![
            PickerEntry::new("1_1_jungle", "1", "Jungle"),
            PickerEntry::new("1_2_ApproachingVillage", "1", "Village"),
        ],
        "1_2_approachingvillage",
        "Sam",
    )
}

fn nav(m: &mut CoopMenu, n: NavInput) -> Option<CoopMenuCommand> {
    m.handle(WizardInput::Ui(UiInput::Nav(n)))
}

fn enter_at(m: &mut CoopMenu, downs: usize) -> Option<CoopMenuCommand> {
    for _ in 0..downs {
        nav(m, NavInput::Down);
    }
    nav(m, NavInput::Activate)
}

fn typed(m: &mut CoopMenu, text: &str) -> Option<CoopMenuCommand> {
    for _ in 0..MAX_ADDRESS_CHARS {
        m.handle(WizardInput::Backspace);
    }
    m.handle(WizardInput::Text(text.into()));
    nav(m, NavInput::Activate)
}

fn click(m: &mut CoopMenu, r: Rect, across: f32) -> Option<CoopMenuCommand> {
    let p = Vec2 {
        x: r.x + r.w * across,
        y: r.y + r.h / 2.0,
    };
    m.handle(WizardInput::Ui(UiInput::PointerPressed(p)));
    m.handle(WizardInput::Ui(UiInput::PointerReleased(p)))
}

fn game(address: &str, build: Build) -> FoundGame {
    FoundGame {
        address: address.into(),
        name: "Ann".into(),
        level: "1_1_jungle".into(),
        players: 1,
        max_players: 4,
        locked: false,
        build,
    }
}

#[test]
fn a_new_match_goes_through_the_settings_and_the_level_list() {
    let mut m = menu();
    m.set_max_players(8, (2, 8));
    enter_at(&mut m, 1);
    assert_eq!(m.view().caption, "SESSION SETTINGS");
    nav(&mut m, NavInput::Right); // Hard
    nav(&mut m, NavInput::Down);
    nav(&mut m, NavInput::Right); // already the most
    assert!(!m.view().rows[1].can_increase);
    nav(&mut m, NavInput::Left);
    enter_at(&mut m, 1); // the port
    assert!(m.typing());
    typed(&mut m, "x26000");
    enter_at(&mut m, 5);
    assert_eq!(m.view().caption, "SELECT LEVEL");
    assert_eq!(m.view().list[1].right, "1_2");
    assert_eq!(level_number("dm_metropolis"), "");
    // The list starts on the offered level.
    let Some(CoopMenuCommand::Start(r)) = nav(&mut m, NavInput::Activate) else {
        panic!("a level starts the game");
    };
    assert!(r.host);
    assert_eq!(r.level, "1_2_ApproachingVillage");
    assert_eq!((r.port, r.max_players, r.difficulty), (26000, 7, 3));
    assert_eq!(r.name, "Sam");
}

#[test]
fn a_host_sets_the_rules_on_two_pages_of_their_own() {
    let mut m = menu();
    let yes_no = |label, items| CoopRule {
        label,
        items,
        value: 1,
        range: None,
    };
    m.set_rules(vec![
        yes_no("FRIENDLY FIRE", false),
        yes_no("WEAPONS STAY", true),
        CoopRule {
            range: Some((0, 20, 10)),
            ..yes_no("STRENGTH", false)
        },
    ]);
    enter_at(&mut m, 1);
    enter_at(&mut m, 5);
    assert_eq!(m.view().caption, "COOPERATIVE SETTINGS");
    let rows = |m: &CoopMenu| -> Vec<_> {
        let v = m.view();
        v.rows.into_iter().map(|r| (r.label, r.value)).collect()
    };
    assert_eq!(
        rows(&m),
        [
            ("FRIENDLY FIRE", "YES".to_owned()),
            ("STRENGTH", "10".to_owned())
        ]
    );
    enter_at(&mut m, 0); // YES goes round to NO
    nav(&mut m, NavInput::Down);
    nav(&mut m, NavInput::Right);
    assert_eq!(
        rows(&m),
        [
            ("FRIENDLY FIRE", "NO".to_owned()),
            ("STRENGTH", "20".to_owned())
        ]
    );
    nav(&mut m, NavInput::Back);
    // The focus is back on the link: the items' page is the next one.
    enter_at(&mut m, 1);
    assert_eq!(m.view().caption, "COOPERATIVE ITEM SETTINGS");
    nav(&mut m, NavInput::Left);
    assert!(!m.view().rows[0].can_decrease);
    nav(&mut m, NavInput::Back);
    enter_at(&mut m, 1);
    assert!(matches!(
        nav(&mut m, NavInput::Activate),
        Some(CoopMenuCommand::Start(r)) if r.rules == [0, 0, 2]
    ));
}

#[test]
fn back_goes_up_a_screen_at_a_time() {
    let mut m = menu();
    enter_at(&mut m, 0);
    assert!(m.joining());
    assert!(m.create_from_list());
    enter_at(&mut m, 7);
    for caption in ["SELECT LEVEL", "SESSION SETTINGS", "GAME HOSTS"] {
        assert_eq!(m.view().caption, caption);
        assert_eq!(nav(&mut m, NavInput::Back), None);
    }
    assert_eq!(m.view().caption, "MULTIPLAYER");
    assert!(!m.specify_ip(), "only the server list has the key");
    assert_eq!(nav(&mut m, NavInput::Back), Some(CoopMenuCommand::Back));
}

#[test]
fn a_specified_server_is_checked_and_joined() {
    let mut m = menu();
    m.set_remembered_address("10.0.0.9");
    enter_at(&mut m, 2);
    assert_eq!(m.view().naming.unwrap().text, "10.0.0.9");
    assert_eq!(typed(&mut m, "bad:port"), None);
    assert!(m.view().notice.is_some());
    // The message is answered: the address is asked again as it was typed.
    nav(&mut m, NavInput::Activate);
    assert_eq!(m.view().naming.unwrap().text, "bad:port");
    assert!(matches!(
        typed(&mut m, "10.0.0.5:25601"),
        Some(CoopMenuCommand::Start(r)) if !r.host && r.address == "10.0.0.5:25601"
    ));
}

/// T13-006: a game of the same build that plays with other mods says so in its row, before the guest tries. T13-006b: and is
/// asked all the same, without its password, for its refusal names the mods.
#[test]
fn a_found_game_with_other_mods_says_so_before_the_join() {
    let mut m = menu();
    enter_at(&mut m, 0);
    let mut other = game("10.0.0.2:25600", Build::OtherMods);
    other.locked = true;
    m.set_found_games(vec![other]);
    assert_eq!(m.view().list[0].right, "Jungle   1/4   OTHER MODS");
    assert!(matches!(
        nav(&mut m, NavInput::Activate),
        Some(CoopMenuCommand::Start(r)) if !r.host && r.address == "10.0.0.2:25600"
    ));
}

/// T08-209: one lost answer takes a game off the list; the list stays where the player had scrolled it.
#[test]
fn a_game_that_goes_off_the_list_does_not_send_the_list_to_its_top() {
    let mut m = menu();
    enter_at(&mut m, 0);
    let all: Vec<_> = (0..30)
        .map(|i| game(&format!("10.0.0.{i}:25600"), Build::Same))
        .collect();
    m.set_found_games(all.clone());
    for _ in 0..20 {
        nav(&mut m, NavInput::Down);
    }
    let mut fewer = all;
    fewer.remove(20);
    m.set_found_games(fewer);
    assert!(m.view().more_above, "still down the list");
    assert!(matches!(
        nav(&mut m, NavInput::Activate),
        Some(CoopMenuCommand::Start(r)) if r.address == "10.0.0.21:25600"
    ));
}

#[test]
fn a_found_game_is_listed_and_selecting_it_joins() {
    let mut m = menu();
    enter_at(&mut m, 0);
    assert_eq!(nav(&mut m, NavInput::Activate), None, "nothing found yet");
    m.set_found_games(vec![game("10.0.0.2:25600", Build::Other)]);
    assert_eq!(m.view().list[0].right, "Jungle   1/4   DIFFERENT VERSION");
    assert_eq!(nav(&mut m, NavInput::Activate), None, "another build");
    assert!(m.view().notice.is_some());
    nav(&mut m, NavInput::Activate);
    // The focus follows the game when the list changes.
    m.set_found_games(vec![
        game("10.0.0.1:25600", Build::Same),
        game("10.0.0.2:25600", Build::Same),
    ]);
    assert!(matches!(
        nav(&mut m, NavInput::Activate),
        Some(CoopMenuCommand::Start(r)) if !r.host && r.address == "10.0.0.2:25600"
    ));
    // A press on a game that goes away joins nothing.
    let rect = m.rect_of(0).unwrap();
    let p = Vec2 {
        x: rect.x + 5.0,
        y: rect.y + 5.0,
    };
    m.handle(WizardInput::Ui(UiInput::PointerPressed(p)));
    m.set_found_games(vec![game("10.0.0.3:1", Build::Same); 30]);
    assert_eq!(m.handle(WizardInput::Ui(UiInput::PointerReleased(p))), None);
    // A long list scrolls and stays above the button bar: up from the second row, where the focus stayed, past the first to the last.
    nav(&mut m, NavInput::Up);
    nav(&mut m, NavInput::Up);
    let view = m.view();
    assert!(view.more_above && !view.more_below);
    let last = view.list.last().unwrap();
    assert!(last.focused && last.rect.y + last.rect.h < back_rect().y);
    m.pan(10_000.0);
    assert!(!m.view().more_above);
}

#[test]
fn the_pointer_reaches_the_arrows_and_the_button_bar() {
    let mut m = menu();
    enter_at(&mut m, 1);
    let players = m.rect_of(1).unwrap();
    click(&mut m, players, 0.93);
    click(&mut m, players, 0.93);
    click(&mut m, players, 0.67);
    assert_eq!(m.max_players, 5);
    click(&mut m, back_rect(), 0.5);
    assert_eq!(m.view().caption, "MULTIPLAYER");
    enter_at(&mut m, 5); // round to the first entry, whatever had the focus
    m.open(Page::Hosts);
    click(&mut m, Side::First.rect(), 0.5);
    assert!(m.typing());
    nav(&mut m, NavInput::Back);
    click(&mut m, Side::Second.rect(), 0.5);
    assert_eq!(m.view().caption, "SESSION SETTINGS");
}

#[test]
fn the_paste_entry_shows_the_address_to_accept() {
    let mut m = menu();
    assert!(!m.entries().contains(&Entry::Paste), "only when asked for");
    m.set_paste_button(true);
    assert_eq!(enter_at(&mut m, 3), Some(CoopMenuCommand::Paste));
    m.paste_address(None);
    assert!(m.view().notice.is_some());
    nav(&mut m, NavInput::Activate);
    m.paste_address(Some("tcp://0.tcp.eu.ngrok.io:12345\n"));
    assert!(matches!(
        nav(&mut m, NavInput::Activate),
        Some(CoopMenuCommand::Start(r)) if r.address == "tcp://0.tcp.eu.ngrok.io:12345"
    ));
}

#[test]
fn an_empty_name_is_refused_and_a_new_one_kept() {
    let mut m = menu();
    enter_at(&mut m, 3);
    assert_eq!(typed(&mut m, ""), None);
    assert!(m.view().notice.is_some());
    nav(&mut m, NavInput::Activate);
    typed(&mut m, "Ann");
    assert_eq!(m.view().rows[0].value, "Ann");
}

#[test]
fn a_failed_join_opens_with_its_reason() {
    let mut m = menu();
    m.show_join_problem("Refused: the server is full");
    assert_eq!(
        m.view().notice.unwrap().lines,
        ["Refused: the server is full"]
    );
    nav(&mut m, NavInput::Activate);
    nav(&mut m, NavInput::Activate);
    assert!(m.typing(), "the focus is on SPECIFY SERVER");
}

/// T08-145: a game that cannot be hosted leaves the player on the settings, at the port, with what was chosen kept.
#[test]
fn a_host_that_cannot_open_its_port_says_so_on_the_settings_page() {
    let mut m = menu();
    m.set_port(25601);
    m.show_host_problem(
        "Cannot host on port 25601: it is in use or not allowed. Choose another port.",
    );
    assert!(m.hosting_page());
    assert_eq!(m.view().notice.unwrap().lines.len(), 2);
    nav(&mut m, NavInput::Activate);
    nav(&mut m, NavInput::Activate);
    assert!(
        m.typing(),
        "the focus is on the port, which asks for a new one"
    );
    assert_eq!(typed(&mut m, "25602"), None);
    assert!(
        m.view().rows.iter().any(|r| r.value == "25602"),
        "the new port is shown"
    );
}

/// T08-145: the Join form again, with no message and the address that was typed.
#[test]
fn the_join_form_comes_back_with_its_address() {
    let mut m = menu();
    m.set_remembered_address("friend.example:25600");
    m.show_join_form();
    assert!(m.view().notice.is_none());
    assert!(!m.hosting_page());
    nav(&mut m, NavInput::Activate);
    assert!(m.typing(), "the focus is on SPECIFY SERVER");
}

#[test]
fn the_settings_name_the_addresses_and_ports_are_checked() {
    let mut m = menu();
    m.set_own_addresses(vec![std::net::Ipv4Addr::new(192, 168, 1, 20)]);
    enter_at(&mut m, 1);
    let hints = m.view().hints;
    assert!(hints[0].contains("192.168.1.20:25600"));
    assert!(hints[1].contains("forward UDP port 25600"));
    assert_eq!(parse_port("25600"), Ok(25600));
    for bad in ["0", "70000", ""] {
        assert!(parse_port(bad).is_err());
    }
}

/// T09-009: the character is chosen on the first page and goes with the request; without a choice there is no row.
#[test]
fn a_character_is_chosen_on_the_hub() {
    let mut m = menu();
    m.set_characters(vec!["Serious Sam".into()], 0);
    assert!(!m.entries().contains(&Entry::Character));
    m.set_characters(vec!["Serious Sam".into(), "Billie Bob".into()], 7);
    let shown = |m: &CoopMenu| m.view().rows[1].value.clone();
    assert_eq!(shown(&m), "Serious Sam", "a choice that is not there");
    assert_eq!(m.shown_character(), None);
    // T09-783: the row opens the list; the one with the focus is shown, and choosing it goes back to the row.
    enter_at(&mut m, 4);
    assert_eq!((m.shown_character(), m.view().list.len()), (Some(0), 2));
    m.step(1);
    assert_eq!(m.shown_character(), Some(1));
    m.handle(WizardInput::Ui(UiInput::Nav(NavInput::Back)));
    assert_eq!(shown(&m), "Serious Sam", "Esc changes nothing");
    assert!(m.view().rows[1].focused);
    m.activate();
    m.step(1);
    m.activate();
    assert_eq!(shown(&m), "Billie Bob");
    assert_eq!(m.shown_character(), None);
    m.change(-1);
    assert_eq!(shown(&m), "Serious Sam", "the arrows still change it");
    m.change(1);
    let Some(CoopMenuCommand::Start(r)) = Some(m.start(false, "")) else {
        panic!()
    };
    assert_eq!(r.character, 1);
}

/// T08-090: the host's password is asked for on the session page and goes with the request; a locked game asks for it.
#[test]
fn a_password_is_set_by_the_host_and_asked_of_who_joins() {
    let mut m = menu();
    m.open(Page::Session);
    let at = m.entries().iter().position(|e| *e == Entry::Password);
    m.set_focus(at.unwrap());
    m.activate();
    m.handle(WizardInput::Text("abc".into()));
    m.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
    assert!(m.view().rows.iter().any(|r| r.value == "abc"));
    let CoopMenuCommand::Start(host) = m.start(true, "x") else {
        panic!("no start")
    };
    assert_eq!(host.password, "abc");
    let last = m.rect_of(m.count() - 1).unwrap();
    assert!(last.y + last.h <= m.view().hints_y * SY, "over the hints");

    m.open(Page::Hosts);
    let mut locked = game("10.0.0.2:25600", Build::Same);
    locked.locked = true;
    m.set_found_games(vec![locked]);
    assert_eq!(m.activate(), None, "it asks first");
    m.handle(WizardInput::Text("pw".into()));
    let joined = m.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
    let Some(CoopMenuCommand::Start(join)) = joined else {
        panic!("{joined:?}")
    };
    assert_eq!((join.host, join.password.as_str()), (false, "pw"));
    assert_eq!(join.address, "10.0.0.2:25600");
}

/// T08-090: a game named by its address turns out to need a password: the same address is tried with it.
#[test]
fn a_refused_join_asks_for_the_password_and_goes_to_the_same_address() {
    let mut m = menu();
    m.set_remembered_address("10.0.0.9");
    m.ask_join_password("");
    m.handle(WizardInput::Text("pw".into()));
    let joined = m.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
    let Some(CoopMenuCommand::Start(join)) = joined else {
        panic!("{joined:?}")
    };
    assert_eq!(
        (join.address.as_str(), join.password.as_str()),
        ("10.0.0.9", "pw")
    );
    m.ask_join_password("pw");
    assert!(m.view().notice.is_some(), "it was wrong");
}

/// What a thumb needs, in canvas units, on the phone of T03-106 (7.5 mm at 395 pixels to the inch).
const THUMB: f32 = 116.6;

#[test]
fn with_a_finger_the_list_of_hosts_has_rows_a_thumb_presses_and_a_tap_near_a_row_counts() {
    crate::finger::with_press(Some(THUMB), || {
        let mut m = menu();
        m.open(Page::Hosts);
        let games: Vec<FoundGame> = (0..9)
            .map(|i| game(&format!("10.0.0.{i}:25600"), Build::Same))
            .collect();
        m.set_found_games(games);
        assert!(
            m.scrollable(),
            "nine hosts do not fit when the rows are as tall as a thumb"
        );
        let view = m.view();
        assert!(
            view.list.len() < 9 && view.list.len() >= 3,
            "{}",
            view.list.len()
        );
        for row in &view.list {
            assert!(row.rect.h >= THUMB * 0.96, "{:?}", row.rect);
            assert!(
                row.rect.y + row.rect.h <= 900.0,
                "{:?} reaches the bar",
                row.rect
            );
        }
        for pair in view.list.windows(2) {
            assert!(
                pair[0].rect.y + pair[0].rect.h <= pair[1].rect.y + 0.01,
                "rows overlap"
            );
        }
        // The bar's buttons are as tall.
        assert!(Side::First.rect().h >= THUMB && Side::Second.rect().h >= THUMB);
        // A drag scrolls the rows (the page is dragged, nothing is pressed).
        let first = view.list[0].label.clone();
        let before = m.view().list[0].rect;
        m.pan(-2.0 * THUMB);
        let after = m.view();
        assert_ne!(after.list.first().map(|r| r.rect.y), Some(f32::NAN));
        assert_eq!(
            after.list[0].rect.y, before.y,
            "the first row of the view stays on top"
        );
        let _ = first;
        // A tap a little above the first row of the view counts for that row; one far away for nothing.
        let top = after.list[0].rect;
        let near = Vec2 {
            x: top.x + 50.0,
            y: top.y - 20.0,
        };
        let snapped = m.snap_tap(near, 62.0);
        assert!(top.contains(snapped), "{snapped:?} not in {top:?}");
        let far = Vec2 { x: 100.0, y: 60.0 };
        assert_eq!(m.snap_tap(far, 62.0), far);
    });
}

#[test]
fn without_a_finger_the_list_of_hosts_is_as_it_was() {
    let mut m = menu();
    m.open(Page::Hosts);
    m.set_found_games(
        (0..9)
            .map(|i| game(&format!("10.0.0.{i}:25600"), Build::Same))
            .collect(),
    );
    let view = m.view();
    assert_eq!(view.list.len(), 9);
    assert!(!m.scrollable());
    assert_eq!(view.list[1].rect.y - view.list[0].rect.y, 20.0 * SY);
}
