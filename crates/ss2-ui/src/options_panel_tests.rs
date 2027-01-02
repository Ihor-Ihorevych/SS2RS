use super::*;
use crate::menu::{Menu, MenuCommand, ScreenId};
use crate::settings_model::{RowSpec, TabSpec};
use ss2_core::settings::Settings;

fn nav(n: NavInput) -> UiInput {
    UiInput::Nav(n)
}

fn screen() -> SettingsScreen {
    let volume = RowKind::Range {
        min: 0.0,
        max: 1.0,
        step: 0.1,
    };
    let toggle = || RowKind::Toggle;
    let video = vec![
        RowSpec::new(
            "size",
            "Resolution",
            RowKind::Choice(vec!["800x600".into(), "1280x720".into()]),
            "800x600",
        )
        .risky(),
        RowSpec::new("vsync", "Vertical sync", toggle(), "on"),
    ];
    let audio = vec![
        RowSpec::new("master", "Master volume", volume.clone(), "0.8"),
        RowSpec::new("music", "Music volume", volume, "0.5"),
    ];
    SettingsScreen::new(
        vec![TabSpec::new("Video", video), TabSpec::new("Audio", audio)],
        15.0,
    )
    .unwrap()
}

fn panel() -> OptionsPanel {
    OptionsPanel::new(screen())
}

fn press(p: &mut OptionsPanel, n: NavInput) -> PanelOutcome {
    p.handle(nav(n))
}

/// Answer the open question with "yes" (the focus starts on "no"; Left moves it, Enter answers).
fn answer_yes(p: &mut OptionsPanel) -> PanelOutcome {
    press(p, NavInput::Left);
    press(p, NavInput::Activate)
}

/// Press the footer button with this label (`footer_label`), by its slot.
fn press_button(p: &mut OptionsPanel, label: &str) -> PanelOutcome {
    let i = (0..p.footer_count())
        .find(|&i| p.footer_label(i) == label)
        .expect("the button is there");
    p.slot = Slot::Footer(i);
    press(p, NavInput::Activate)
}

fn texts(p: &OptionsPanel) -> Vec<String> {
    let mut list = DrawList::default();
    p.draw_into(&mut list);
    list.texts.iter().map(|t| t.text.to_string()).collect()
}

#[test]
fn the_focus_walks_the_tabs_the_rows_and_the_buttons_and_wraps() {
    let mut p = panel();
    assert_eq!(p.slot, Slot::Tabs);
    press(&mut p, NavInput::Right);
    assert_eq!(p.screen().tab(), 1, "right on the tabs changes the tab");
    press(&mut p, NavInput::Left);
    assert_eq!(p.screen().tab(), 0);
    press(&mut p, NavInput::Down);
    assert_eq!((p.slot, p.screen().focused()), (Slot::Row, "size"));
    press(&mut p, NavInput::Down);
    assert_eq!(p.screen().focused(), "vsync");
    press(&mut p, NavInput::Down);
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Right);
    press(&mut p, NavInput::Right);
    press(&mut p, NavInput::Right);
    assert_eq!(p.slot, Slot::Footer(2), "the buttons stop at the ends");
    press(&mut p, NavInput::Down);
    assert_eq!(
        p.slot,
        Slot::Tabs,
        "down from the buttons wraps to the tabs"
    );
    press(&mut p, NavInput::Up);
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Up);
    assert_eq!((p.slot, p.screen().focused()), (Slot::Row, "vsync"));
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Up);
    assert_eq!(p.slot, Slot::Tabs);
}

#[test]
fn an_ordinary_edit_is_applied_at_once_and_reported() {
    let mut p = panel();
    press(&mut p, NavInput::Right); // Audio
    press(&mut p, NavInput::Down);
    let out = press(&mut p, NavInput::Left);
    assert_eq!(out, PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("master"), Some("0.7"));
    assert!(!p.screen().has_changes());
    // at the end of its range nothing changes and nothing is reported
    for _ in 0..20 {
        press(&mut p, NavInput::Left);
    }
    assert_eq!(p.screen().applied("master"), Some("0"));
    assert_eq!(press(&mut p, NavInput::Left), PanelOutcome::NONE);
    // a toggle flips with activate
    press(&mut p, NavInput::Back);
    let mut p = panel();
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Down);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("vsync"), Some("off"));
}

#[test]
fn a_risky_edit_waits_for_apply_while_an_ordinary_one_goes_through() {
    let mut p = panel();
    press(&mut p, NavInput::Down); // size
    assert_eq!(press(&mut p, NavInput::Right), PanelOutcome::NONE);
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    assert_eq!(p.screen().pending("size"), Some("1280x720"));
    assert!(
        texts(&p).contains(&"Video *".to_owned()),
        "the tab is marked"
    );
    assert!(
        texts(&p).contains(&"1280x720 *".to_owned()),
        "the value is marked"
    );
    // an ordinary edit applies itself and leaves the risky one pending
    press(&mut p, NavInput::Down); // vsync
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("vsync"), Some("off"));
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    assert_eq!(p.screen().pending("size"), Some("1280x720"));
    assert!(!p.is_confirming());
    // Apply uses the resolution and asks
    press(&mut p, NavInput::Down); // buttons
    assert_eq!(p.slot, Slot::Footer(0));
    assert!(texts(&p).contains(&"Apply (1)".to_owned()));
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(answer_yes(&mut p), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("size"), Some("1280x720"));
    assert!(p.is_confirming());
    assert!(
        texts(&p)
            .iter()
            .any(|t| t.starts_with("Keep these settings?"))
    );
}

#[test]
fn the_countdown_keeps_on_enter_and_puts_back_on_escape_or_when_it_runs_out() {
    let ask = |p: &mut OptionsPanel| {
        press(p, NavInput::Down);
        press(p, NavInput::Right);
        press(p, NavInput::Down);
        press(p, NavInput::Down);
        press(p, NavInput::Activate);
        answer_yes(p);
        assert!(p.is_confirming());
    };
    // keep
    let mut p = panel();
    p.tick(10.0);
    ask(&mut p);
    // nothing else is accepted while the question is open
    assert_eq!(press(&mut p, NavInput::Down), PanelOutcome::NONE);
    assert_eq!(press(&mut p, NavInput::Left), PanelOutcome::NONE);
    assert_eq!(
        p.handle(UiInput::PointerPressed(Vec2 { x: 960.0, y: 260.0 })),
        PanelOutcome::NONE
    );
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
    assert!(!p.is_confirming());
    assert_eq!(p.screen().applied("size"), Some("1280x720"));
    assert!(!p.tick(1000.0), "nothing is left to put back");
    // escape
    let mut p = panel();
    ask(&mut p);
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    assert!(!p.is_confirming());
    // time out: 15 s after the apply at t = 10
    let mut p = panel();
    p.tick(10.0);
    ask(&mut p);
    assert!(texts(&p).contains(&"Keep these settings? Reverting in 15 s".to_owned()));
    assert!(!p.tick(24.9));
    assert!(texts(&p).contains(&"Keep these settings? Reverting in 1 s".to_owned()));
    assert!(p.tick(25.0));
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    assert!(!p.is_confirming());
}

#[test]
fn the_countdown_is_answered_with_the_pointer_by_its_yes_and_no_buttons() {
    for original in [false, true] {
        for (keep, size) in [(true, "1280x720"), (false, "800x600")] {
            let mut p = panel();
            p.set_original(original);
            press(&mut p, NavInput::Down);
            press(&mut p, NavInput::Right);
            press(&mut p, NavInput::Down);
            press(&mut p, NavInput::Down);
            press(&mut p, NavInput::Activate);
            answer_yes(&mut p);
            assert!(p.is_confirming());
            let label = if keep { "YES" } else { "NO" };
            let mut list = DrawList::default();
            p.draw_into(&mut list);
            let at = list
                .texts
                .iter()
                .find(|t| t.text == label)
                .expect("the button is drawn")
                .pos;
            let at = Vec2 {
                x: at.x,
                y: at.y + 10.0,
            };
            assert_eq!(p.handle(UiInput::PointerPressed(at)), PanelOutcome::APPLIED);
            assert!(!p.is_confirming());
            assert_eq!(p.screen().applied("size"), Some(size));
        }
    }
}

#[test]
fn back_drops_what_is_pending_and_leaves() {
    let mut p = panel();
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Right);
    assert!(p.screen().has_changes());
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::CLOSE);
    assert!(!p.screen().has_changes());
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    // the Back button does the same
    let mut p = panel();
    press(&mut p, NavInput::Up); // the last button
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Right);
    press(&mut p, NavInput::Right);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::CLOSE);
}

#[test]
fn defaults_puts_every_row_back_and_applies_it() {
    let mut p = panel();
    press(&mut p, NavInput::Right);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Right);
    assert_eq!(p.screen().applied("master"), Some("0.9"));
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Right); // Footer(1)
    assert_eq!(p.slot, Slot::Footer(1));
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(answer_yes(&mut p), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("master"), Some("0.8"));
    assert!(!p.screen().has_changes());
}

#[test]
fn a_click_focuses_and_edits_what_it_hits() {
    let mut p = panel();
    // the second tab
    let tab = p.tab_rect(1);
    p.handle(UiInput::PointerPressed(Vec2 {
        x: tab.x + 5.0,
        y: tab.y + 5.0,
    }));
    assert_eq!(p.screen().tab(), 1);
    // the music row: its right arrow area raises, the left one lowers, the label flips or steps up
    let row = p.row_rect(1);
    let at = |dx: f32| Vec2 {
        x: row.x + dx,
        y: row.y + 10.0,
    };
    let out = p.handle(UiInput::PointerPressed(at(RIGHT_ARROW_X)));
    assert_eq!(out, PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("music"), Some("0.6"));
    assert_eq!((p.slot, p.screen().focused()), (Slot::Row, "music"));
    p.handle(UiInput::PointerPressed(at(LEFT_ARROW_X)));
    p.handle(UiInput::PointerPressed(at(LEFT_ARROW_X)));
    assert_eq!(p.screen().applied("music"), Some("0.4"));
    p.handle(UiInput::PointerPressed(at(LABEL_X + 5.0)));
    assert_eq!(p.screen().applied("music"), Some("0.5"));
    // hovering moves the focus, and hitting nothing does nothing
    let first = p.row_rect(0);
    p.handle(UiInput::PointerMoved(Vec2 {
        x: first.x + 5.0,
        y: first.y + 5.0,
    }));
    assert_eq!(p.screen().focused(), "master");
    assert_eq!(
        p.handle(UiInput::PointerPressed(Vec2 { x: 5.0, y: 5.0 })),
        PanelOutcome::NONE
    );
    // the buttons
    let back = p.footer_rect(2);
    let out = p.handle(UiInput::PointerPressed(Vec2 {
        x: back.x + 5.0,
        y: back.y + 5.0,
    }));
    assert_eq!(out, PanelOutcome::CLOSE);
}

#[test]
fn everything_drawn_is_inside_the_canvas_and_rows_do_not_overlap_the_buttons() {
    // eleven rows, as the Graphics tab has
    let rows: Vec<RowSpec> = (0..11)
        .map(|i| RowSpec::new(&format!("r{i}"), &format!("Row {i}"), RowKind::Toggle, "on"))
        .collect();
    let p = OptionsPanel::new(SettingsScreen::new(vec![TabSpec::new("Many", rows)], 15.0).unwrap());
    let last = p.row_rect(10);
    assert!(
        last.y + last.h < FOOTER_Y,
        "the 11th row ends at {}",
        last.y + last.h
    );
    assert!(p.tab_rect(0).y + p.tab_rect(0).h < ROWS_Y);
    let mut list = DrawList::default();
    p.draw_into(&mut list);
    for q in &list.quads {
        let r = q.rect;
        assert!(
            r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= CANVAS_W && r.y + r.h <= CANVAS_H,
            "{r:?}"
        );
    }
}

#[test]
fn the_screen_draws_the_title_tabs_rows_values_and_a_track_for_ranges() {
    let p = panel();
    let t = texts(&p);
    for want in [
        "Options",
        "Video",
        "Audio",
        "Resolution",
        "800x600",
        "Vertical sync",
        "On",
        "Apply",
        "Defaults",
        "Back",
    ] {
        assert!(t.contains(&want.to_owned()), "{want} in {t:?}");
    }
    let mut list = DrawList::default();
    p.draw_into(&mut list);
    let tracks = list
        .quads
        .iter()
        .filter(|q| q.color == theme::TRACK)
        .count();
    assert_eq!(tracks, 0, "the video tab has no range");
    let mut p = p;
    press(&mut p, NavInput::Right);
    p.draw_into(&mut list);
    assert_eq!(
        list.quads
            .iter()
            .filter(|q| q.color == theme::TRACK)
            .count(),
        2
    );
    let fill = list
        .quads
        .iter()
        .find(|q| q.color == theme::TRACK_FILL)
        .unwrap();
    assert!(
        (fill.rect.w - TRACK_W * 0.8).abs() < 0.01,
        "80 % of the track"
    );
    // the focus is orange on exactly one tab or row or button
    assert_eq!(
        list.quads
            .iter()
            .filter(|q| q.color == theme::FOCUSED)
            .count(),
        1
    );
}

#[test]
fn the_menu_opens_the_panel_and_reports_what_it_applied() {
    let mut m = Menu::new(Settings::default());
    // the built-in rows show until a panel is attached
    let cmds = m.handle(nav(NavInput::Down));
    assert!(cmds.is_empty());
    let cmds = m.handle(nav(NavInput::Activate));
    assert_eq!(cmds, vec![MenuCommand::OpenOptions]);
    assert_eq!(m.screen(), ScreenId::Options);
    assert!(!m.shows_options_panel());
    m.set_options_panel(panel());
    assert!(m.shows_options_panel());
    let before = m.draw();
    assert!(before.texts.iter().any(|t| t.text == "Resolution"));
    // an edit comes back as `OptionsApplied`
    m.handle(nav(NavInput::Right)); // Audio tab
    m.handle(nav(NavInput::Down));
    assert_eq!(
        m.handle(nav(NavInput::Right)),
        vec![MenuCommand::OptionsApplied]
    );
    assert_eq!(m.options_screen().unwrap().applied("master"), Some("0.9"));
    // Back goes to the main menu and a new visit asks for a new panel
    assert!(m.handle(nav(NavInput::Back)).is_empty());
    assert_eq!(m.screen(), ScreenId::Main);
    m.handle(nav(NavInput::Down));
    assert_eq!(
        m.handle(nav(NavInput::Activate)),
        vec![MenuCommand::OpenOptions]
    );
    assert!(m.options_screen().is_none(), "the stale panel is gone");
}

#[test]
fn from_the_pause_menu_back_returns_to_it_and_the_clock_runs_out_a_countdown() {
    let mut m = Menu::new(Settings::default());
    m.open_pause();
    // Resume, Save Game, Load Game, then Options.
    for _ in 0..3 {
        m.handle(nav(NavInput::Down));
    }
    assert_eq!(
        m.handle(nav(NavInput::Activate)),
        vec![MenuCommand::OpenOptions]
    );
    m.set_options_panel(panel());
    assert!(m.tick(5.0).is_empty());
    for n in [
        NavInput::Down,
        NavInput::Right,
        NavInput::Down,
        NavInput::Down,
        NavInput::Activate,
    ] {
        m.handle(nav(n));
    }
    m.handle(nav(NavInput::Left));
    m.handle(nav(NavInput::Activate));
    assert!(m.options.as_ref().unwrap().is_confirming());
    assert!(m.tick(19.0).is_empty());
    assert_eq!(m.tick(20.0), vec![MenuCommand::OptionsApplied]);
    assert_eq!(m.options_screen().unwrap().applied("size"), Some("800x600"));
    m.handle(nav(NavInput::Back));
    assert_eq!(m.screen(), ScreenId::Pause);
}

// ------------------------------------------------------------------ T10-049: key rows and scrolling

fn keys_panel() -> OptionsPanel {
    let mut rows: Vec<RowSpec> = (0..15)
        .map(|i| {
            RowSpec::new(
                &format!("key_{i}"),
                &format!("Action {i}"),
                RowKind::Key,
                "",
            )
        })
        .collect();
    rows[0] = RowSpec::new("key_0", "Action 0", RowKind::Key, "W");
    rows[1] = RowSpec::new("key_1", "Action 1", RowKind::Key, "Space / Enter");
    OptionsPanel::new(SettingsScreen::new(vec![TabSpec::new("Controls", rows)], 15.0).unwrap())
}

fn into_rows(p: &mut OptionsPanel) {
    press(p, NavInput::Down);
}

#[test]
fn activating_a_key_row_waits_for_a_key_and_the_key_goes_first() {
    let mut p = keys_panel();
    into_rows(&mut p);
    assert_eq!(p.capturing(), None);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(p.capturing(), Some("key_0"));
    assert!(texts(&p).iter().any(|t| t == "Press a key..."));
    let outcome = p.capture(Some("Q"));
    assert!(outcome.applied);
    assert_eq!(p.capturing(), None);
    // The new key is first and the one before is kept as the second.
    assert_eq!(p.screen().applied("key_0"), Some("Q / W"));
    // A third key pushes the oldest out.
    press(&mut p, NavInput::Activate);
    p.capture(Some("E"));
    assert_eq!(p.screen().applied("key_0"), Some("E / Q"));
}

#[test]
fn a_key_is_taken_from_the_other_rows_and_escape_or_delete_end_the_wait() {
    let mut p = keys_panel();
    into_rows(&mut p);
    press(&mut p, NavInput::Activate);
    p.capture(Some("Space"));
    assert_eq!(p.screen().applied("key_0"), Some("Space / W"));
    assert_eq!(
        p.screen().applied("key_1"),
        Some("Enter"),
        "Space left row 1"
    );
    // Esc keeps the keys.
    press(&mut p, NavInput::Activate);
    assert!(!p.capture(None).applied);
    assert_eq!(p.screen().applied("key_0"), Some("Space / W"));
    // Delete takes them all.
    press(&mut p, NavInput::Activate);
    assert!(p.capture_clear().applied);
    assert_eq!(p.screen().applied("key_0"), Some(""));
    assert!(texts(&p).iter().any(|t| t == "Not set"));
    // Left and right do nothing to a key row.
    assert_eq!(press(&mut p, NavInput::Left), PanelOutcome::NONE);
    assert_eq!(p.capturing(), None);
}

#[test]
fn a_long_tab_scrolls_with_the_focus() {
    let mut p = keys_panel();
    into_rows(&mut p);
    let shown = |p: &OptionsPanel| {
        texts(p)
            .iter()
            .filter(|t| t.starts_with("Action "))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(shown(&p).len(), VISIBLE_ROWS);
    assert_eq!(shown(&p)[0], "Action 0");
    for _ in 0..13 {
        press(&mut p, NavInput::Down);
    }
    let rows = shown(&p);
    assert_eq!(rows.len(), VISIBLE_ROWS);
    assert_eq!(
        rows.last().unwrap(),
        "Action 13",
        "the focused row is last in view"
    );
    assert_eq!(rows[0], "Action 3");
    assert!(texts(&p).iter().any(|t| t == "^"));
    // The pointer finds the rows where they are drawn now.
    let at = p.row_rect(0);
    p.handle(UiInput::PointerMoved(Vec2 {
        x: at.x + 10.0,
        y: at.y + 10.0,
    }));
    assert_eq!(p.screen().focused(), "key_3");
    // A click on a key row starts the wait whatever side it is on.
    p.handle(UiInput::PointerPressed(Vec2 {
        x: at.x + at.w - 10.0,
        y: at.y + 10.0,
    }));
    assert_eq!(p.capturing(), Some("key_3"));
}

#[test]
fn key_names_split_on_the_separator() {
    assert_eq!(
        split_keys("Left Shift / Mouse Button 3"),
        ["Left Shift", "Mouse Button 3"]
    );
    assert!(split_keys("").is_empty());
}

// ------------------------------------------------------------------ T10-092: the hub of pages

use crate::options_hub::{OptionsHub, OptionsPage};

/// A screen of three tabs (video with a risky row, audio, extra) and a hub: Audio then Video as links, the extra page opening from the video page.
fn hub_panel() -> OptionsPanel {
    let mut tabs = vec![];
    let volume = || RowKind::Range {
        min: 0.0,
        max: 1.0,
        step: 0.1,
    };
    tabs.push(TabSpec::new(
        "Video",
        vec![
            RowSpec::new(
                "size",
                "Resolution",
                RowKind::Choice(vec!["800x600".into(), "1280x720".into()]),
                "800x600",
            )
            .risky(),
            RowSpec::new("vsync", "Vertical sync", RowKind::Toggle, "on"),
        ],
    ));
    tabs.push(TabSpec::new(
        "Audio",
        vec![
            RowSpec::new("master", "Master volume", volume(), "0.8"),
            RowSpec::new("music", "Music volume", volume(), "0.5"),
        ],
    ));
    tabs.push(TabSpec::new(
        "Extra",
        vec![RowSpec::new("fog", "Fog", RowKind::Toggle, "off")],
    ));
    let page = |title: &str, tab, links: &[usize]| OptionsPage {
        title: title.to_owned(),
        tab,
        links: links.to_vec(),
    };
    let hub = OptionsHub::new(
        vec![1, 0],
        vec![
            page("VIDEO OPTIONS", 0, &[2]),
            page("AUDIO OPTIONS", 1, &[]),
            page("EXTRA", 2, &[]),
        ],
    )
    .unwrap();
    let mut p = OptionsPanel::new(SettingsScreen::new(tabs, 15.0).unwrap()).with_hub(hub);
    p.set_original(true);
    p
}

fn entry_labels(p: &OptionsPanel) -> Vec<String> {
    p.view().entries.into_iter().map(|e| e.label).collect()
}

fn button_labels(p: &OptionsPanel) -> Vec<String> {
    p.view().buttons.into_iter().map(|b| b.label).collect()
}

#[test]
fn the_panel_with_a_hub_starts_on_its_links_with_no_strip_of_tabs() {
    let mut p = hub_panel();
    assert!(p.on_hub());
    let view = p.view();
    assert_eq!(view.caption, "OPTIONS");
    assert_eq!(entry_labels(&p), ["AUDIO OPTIONS", "VIDEO OPTIONS"]);
    assert!(view.tabs.is_empty() && view.rows.is_empty() && view.buttons.is_empty());
    assert!(view.entries[0].focused && !view.entries[1].focused);
    // up and down walk the links and wrap
    press(&mut p, NavInput::Down);
    assert!(p.view().entries[1].focused);
    press(&mut p, NavInput::Down);
    assert!(p.view().entries[0].focused);
    press(&mut p, NavInput::Up);
    assert!(p.view().entries[1].focused);
    // left and right do nothing here
    assert_eq!(press(&mut p, NavInput::Left), PanelOutcome::NONE);
    assert!(p.on_hub());
}

#[test]
fn a_link_opens_its_page_and_back_returns_to_the_link_and_then_leaves() {
    let mut p = hub_panel();
    press(&mut p, NavInput::Activate);
    assert!(!p.on_hub());
    let view = p.view();
    assert_eq!(view.caption, "AUDIO OPTIONS");
    assert!(view.tabs.is_empty() && view.entries.is_empty());
    let labels: Vec<_> = view.rows.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(labels, ["Master volume", "Music volume"]);
    assert_eq!(p.screen().tab(), 1);
    assert_eq!(p.screen().focused(), "master");
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::NONE);
    assert!(p.on_hub());
    assert!(p.view().entries[0].focused);
    // from the second link too, with the focus where it was
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    press(&mut p, NavInput::Back);
    assert!(p.view().entries[1].focused);
    // Back on the hub leaves the options
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::CLOSE);
}

#[test]
fn a_page_has_its_own_buttons_and_the_one_that_opens_a_page_comes_back() {
    let mut p = hub_panel();
    // audio: only Defaults (no row waits for Apply)
    press(&mut p, NavInput::Activate);
    assert_eq!(button_labels(&p), ["DEFAULT SETTINGS"]);
    press(&mut p, NavInput::Back);
    // video: the page it opens, Defaults and Apply, in the original's order
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert_eq!(button_labels(&p), ["EXTRA", "DEFAULT SETTINGS", "APPLY"]);
    // down from the last row goes to the first button
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Down);
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Activate);
    assert_eq!(p.view().caption, "EXTRA");
    assert_eq!(p.screen().focused(), "fog");
    // Back goes to the video page with the focus on the button that opened this one
    press(&mut p, NavInput::Back);
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    assert_eq!(p.slot, Slot::Footer(0));
    // and once more to the hub, on the link of the video page
    press(&mut p, NavInput::Back);
    assert!(p.on_hub() && p.view().entries[1].focused);
}

#[test]
fn the_placeholder_look_has_a_back_button_the_original_looks_has_a_back_in_its_bar() {
    let mut p = hub_panel();
    press(&mut p, NavInput::Activate);
    assert_eq!(button_labels(&p), ["DEFAULT SETTINGS"]);
    assert!(p.view().back.is_some());
    p.set_original(false);
    assert_eq!(button_labels(&p), ["DEFAULT SETTINGS", "BACK"]);
    assert!(p.view().back.is_none());
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Down);
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Right);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert!(p.on_hub(), "the Back button returns to the hub");
}

#[test]
fn an_edit_on_a_page_applies_a_risky_one_waits_and_back_drops_it() {
    let mut p = hub_panel();
    press(&mut p, NavInput::Activate);
    assert_eq!(press(&mut p, NavInput::Right), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("master"), Some("0.9"));
    press(&mut p, NavInput::Back);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert_eq!(p.screen().focused(), "size");
    assert_eq!(press(&mut p, NavInput::Right), PanelOutcome::NONE);
    assert!(
        p.screen().is_changed("size"),
        "the resolution waits for Apply"
    );
    assert_eq!(button_labels(&p)[2], "APPLY (1)");
    // Back asks first (T10-092); No drops it and leaves
    press(&mut p, NavInput::Back);
    assert!(p.question().is_some());
    press(&mut p, NavInput::Activate);
    assert!(p.question().is_none() && p.on_hub());
    assert!(!p.screen().has_changes());
    assert_eq!(p.screen().applied("size"), Some("800x600"));
}

/// The panel on its video page with the resolution edited and waiting for Apply.
fn video_page_with_a_change() -> OptionsPanel {
    let mut p = hub_panel();
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert_eq!(p.screen().focused(), "size");
    press(&mut p, NavInput::Right);
    assert!(p.screen().is_changed("size"));
    p
}

#[test]
fn leaving_a_page_with_a_change_waiting_asks_with_no_focused_and_swallows_back() {
    let mut p = video_page_with_a_change();
    assert!(p.question().is_none());
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::NONE);
    let question = p.question().expect("the question is open");
    assert_eq!(
        question.lines,
        [
            "A change has been detected.",
            "Do you want to apply these settings now?"
        ]
    );
    assert_eq!(p.view().question, Some(question));
    assert_eq!(p.question_focus(), Some(false), "No has the focus");
    // the page stays as it was, and Back only swallowed
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    press(&mut p, NavInput::Back);
    assert!(p.question().is_some() && !p.on_hub());
    assert!(p.screen().is_changed("size"), "nothing is dropped yet");
    // a direction moves between the buttons
    press(&mut p, NavInput::Left);
    assert_eq!(p.question_focus(), Some(true));
}

#[test]
fn no_drops_the_change_and_leaves() {
    let mut p = video_page_with_a_change();
    press(&mut p, NavInput::Back);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert!(p.question().is_none() && p.on_hub());
    assert!(p.view().entries[1].focused, "on the link of the page");
    assert!(!p.screen().has_changes());
    assert_eq!(p.screen().applied("size"), Some("800x600"));
}

#[test]
fn yes_applies_and_the_page_is_left_once_the_display_change_is_answered() {
    // Kept with Enter
    let mut p = video_page_with_a_change();
    press(&mut p, NavInput::Back);
    press(&mut p, NavInput::Left);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("size"), Some("1280x720"));
    assert!(p.is_confirming() && p.question().is_none());
    assert!(!p.on_hub(), "the page stays under the countdown");
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
    assert!(p.on_hub() && !p.is_confirming());
    assert_eq!(p.screen().applied("size"), Some("1280x720"));
    // Put back with Esc: the old value returns and the page is left all the same
    let mut p = video_page_with_a_change();
    press(&mut p, NavInput::Back);
    press(&mut p, NavInput::Left);
    press(&mut p, NavInput::Activate);
    press(&mut p, NavInput::Back);
    assert!(p.on_hub());
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    // The time running out does the same
    let mut p = video_page_with_a_change();
    press(&mut p, NavInput::Back);
    press(&mut p, NavInput::Left);
    press(&mut p, NavInput::Activate);
    assert!(!p.tick(1.0));
    assert!(p.tick(100.0));
    assert!(p.on_hub());
    assert_eq!(p.screen().applied("size"), Some("800x600"));
}

#[test]
fn a_page_opened_from_a_page_with_a_change_waiting_asks_first_and_opens_either_way() {
    // The video page's button that opens the extra page is the first one.
    for yes in [false, true] {
        let mut p = video_page_with_a_change();
        press(&mut p, NavInput::Down);
        press(&mut p, NavInput::Down);
        assert_eq!(p.slot, Slot::Footer(0));
        press(&mut p, NavInput::Activate);
        assert!(p.question().is_some());
        assert_eq!(p.view().caption, "VIDEO OPTIONS");
        if yes {
            press(&mut p, NavInput::Left);
        }
        press(&mut p, NavInput::Activate);
        if yes {
            assert!(p.is_confirming());
            assert_eq!(p.screen().applied("size"), Some("1280x720"));
            press(&mut p, NavInput::Activate);
        } else {
            assert_eq!(p.screen().applied("size"), Some("800x600"));
        }
        assert_eq!(p.view().caption, "EXTRA");
        assert!(!p.screen().is_changed("size"));
    }
}

#[test]
fn a_page_without_a_change_waiting_leaves_without_asking() {
    let mut p = hub_panel();
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    press(&mut p, NavInput::Back);
    assert!(p.question().is_none() && p.on_hub());
    // an ordinary edit applied at once is nothing that waits
    press(&mut p, NavInput::Activate);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Right);
    assert_eq!(p.screen().applied("vsync"), Some("off"));
    press(&mut p, NavInput::Back);
    assert!(p.question().is_none() && p.on_hub());
}

#[test]
fn the_pointer_answers_the_question_and_it_is_drawn_in_the_placeholder_look() {
    let mut p = video_page_with_a_change();
    press(&mut p, NavInput::Back);
    let view = p.question().unwrap();
    let centre = |r: Rect| Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    };
    p.set_original(false);
    let drawn = texts(&p);
    assert!(drawn.iter().any(|t| t == "A change has been detected."));
    assert!(drawn.iter().any(|t| t == "Yes") && drawn.iter().any(|t| t == "No"));
    // a click elsewhere does nothing, a click on a button answers on release
    p.handle(UiInput::PointerPressed(Vec2 { x: 5.0, y: 5.0 }));
    p.handle(UiInput::PointerReleased(Vec2 { x: 5.0, y: 5.0 }));
    assert!(p.question().is_some());
    p.handle(UiInput::PointerPressed(centre(view.no)));
    p.handle(UiInput::PointerReleased(centre(view.no)));
    assert!(p.question().is_none() && p.on_hub());
}

#[test]
fn the_menu_keeps_the_options_screen_while_the_question_is_open() {
    let mut m = Menu::new(Settings::default());
    m.handle(nav(NavInput::Down));
    m.handle(nav(NavInput::Activate));
    m.set_options_panel(video_page_with_a_change());
    assert_eq!(m.question_focus(), None);
    assert!(m.handle(nav(NavInput::Back)).is_empty());
    assert_eq!(m.question_focus(), Some(false));
    assert!(m.handle(nav(NavInput::Back)).is_empty());
    assert_eq!(m.screen(), ScreenId::Options);
    assert_eq!(m.question_focus(), Some(false), "Back is swallowed");
    m.handle(nav(NavInput::Left));
    assert_eq!(m.question_focus(), Some(true));
    assert_eq!(
        m.handle(nav(NavInput::Activate)),
        vec![MenuCommand::OptionsApplied]
    );
}

#[test]
fn apply_on_a_page_opens_the_countdown_and_defaults_resets_only_that_page() {
    let mut p = hub_panel();
    // edit audio and vsync, then reset the video page only
    press(&mut p, NavInput::Activate);
    press(&mut p, NavInput::Right);
    assert_eq!(p.screen().applied("master"), Some("0.9"));
    press(&mut p, NavInput::Back);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Right);
    assert_eq!(p.screen().applied("vsync"), Some("off"));
    // Defaults is the second button of the video page
    press(&mut p, NavInput::Down);
    assert_eq!(p.slot, Slot::Footer(0));
    press(&mut p, NavInput::Right);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(answer_yes(&mut p), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("vsync"), Some("on"));
    assert_eq!(p.screen().applied("master"), Some("0.9"), "audio untouched");
    // Apply with a resolution waiting asks
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Up);
    assert_eq!(p.screen().focused(), "size");
    press(&mut p, NavInput::Right);
    assert!(p.screen().is_changed("size"));
    p.slot = Slot::Footer(2);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(answer_yes(&mut p), PanelOutcome::APPLIED);
    assert!(p.is_confirming());
    assert_eq!(
        p.view().confirm.as_deref().map(|c| c.starts_with("Keep")),
        Some(true)
    );
}

#[test]
fn the_pointer_opens_links_clicks_back_in_the_bar_and_buttons() {
    let mut p = hub_panel();
    let at = |r: Rect| Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    };
    // hovering a link focuses it; a click opens it
    let second = p.view().entries[1].rect;
    p.handle(UiInput::PointerMoved(at(second)));
    assert!(p.view().entries[1].focused);
    p.handle(UiInput::PointerPressed(at(second)));
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    // the button that opens a page, then the "back" of the bar twice
    let button = p.view().buttons[0].rect;
    p.handle(UiInput::PointerPressed(at(button)));
    assert_eq!(p.view().caption, "EXTRA");
    let back = p.view().back.expect("the original's bar has a back");
    p.handle(UiInput::PointerPressed(at(back)));
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    p.handle(UiInput::PointerPressed(at(back)));
    assert!(p.on_hub());
    assert_eq!(
        p.handle(UiInput::PointerPressed(at(back))),
        PanelOutcome::CLOSE
    );
}

#[test]
fn the_hub_and_its_pages_draw_in_the_placeholder_look_inside_the_canvas() {
    let mut p = hub_panel();
    p.set_original(false);
    let mut list = DrawList::default();
    p.draw_into(&mut list);
    let words: Vec<String> = list.texts.iter().map(|t| t.text.to_string()).collect();
    assert_eq!(words, ["Options", "AUDIO OPTIONS", "VIDEO OPTIONS"]);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    p.draw_into(&mut list);
    let words: Vec<String> = list.texts.iter().map(|t| t.text.to_string()).collect();
    assert_eq!(words[0], "VIDEO OPTIONS");
    for needle in [
        "Resolution",
        "Vertical sync",
        "EXTRA",
        "DEFAULT SETTINGS",
        "APPLY",
        "BACK",
    ] {
        assert!(words.iter().any(|w| w == needle), "{needle} in {words:?}");
    }
    for quad in &list.quads {
        let r = quad.rect;
        assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= CANVAS_W && r.y + r.h <= CANVAS_H);
    }
}

#[test]
fn the_menu_back_from_the_hub_leaves_the_options_screen() {
    let mut m = Menu::new(Settings::default());
    m.handle(nav(NavInput::Down));
    assert_eq!(
        m.handle(nav(NavInput::Activate)),
        vec![MenuCommand::OpenOptions]
    );
    m.set_options_panel(hub_panel());
    assert!(m.shows_options_panel());
    m.handle(nav(NavInput::Activate));
    assert_eq!(
        m.screen(),
        ScreenId::Options,
        "a page is still the options screen"
    );
    assert!(m.handle(nav(NavInput::Back)).is_empty());
    assert_eq!(
        m.screen(),
        ScreenId::Options,
        "back from a page shows the hub"
    );
    assert!(m.handle(nav(NavInput::Back)).is_empty());
    assert_eq!(m.screen(), ScreenId::Main);
}

#[test]
fn apply_asks_first_and_no_drops_the_change_and_stays_on_the_page() {
    let mut p = video_page_with_a_change();
    assert_eq!(press_button(&mut p, "APPLY (1)"), PanelOutcome::NONE);
    let question = p.question().expect("the question is open");
    assert_eq!(
        question.lines,
        ["Apply these settings", "(this might take a while)?"]
    );
    assert_eq!(p.question_focus(), Some(false), "No has the focus");
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert!(p.question().is_none());
    assert!(!p.screen().has_changes(), "No drops the change");
    assert_eq!(p.screen().applied("size"), Some("800x600"));
    assert!(!p.on_hub(), "the page stays");
}

#[test]
fn defaults_asks_first_and_no_keeps_what_waits() {
    let mut p = video_page_with_a_change();
    assert_eq!(press_button(&mut p, "DEFAULT SETTINGS"), PanelOutcome::NONE);
    let question = p.question().expect("the question is open");
    assert_eq!(question.lines, ["Restore default settings?"]);
    assert_eq!(p.question_focus(), Some(false), "No has the focus");
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert!(p.question().is_none());
    assert_eq!(p.screen().pending("size"), Some("1280x720"));
    assert_eq!(p.screen().applied("size"), Some("800x600"));
}

/// The audio tab with the first row (the master volume, 0.8) focused.
fn on_master(original: bool) -> OptionsPanel {
    let mut p = panel();
    p.set_original(original);
    press(&mut p, NavInput::Right);
    press(&mut p, NavInput::Down);
    assert_eq!(p.screen().focused(), "master");
    p
}

#[test]
fn a_press_on_a_slider_sets_the_value_there_and_a_drag_follows_the_pointer() {
    for original in [false, true] {
        let mut p = on_master(original);
        let rect = p.row_rect(0);
        let track = p.track_rect(rect);
        let y = rect.y + rect.h / 2.0;
        let at = |share: f32| Vec2 {
            x: track.x + track.w * share,
            y,
        };
        let out = p.handle(UiInput::PointerPressed(at(0.5)));
        assert!(out.applied, "a volume applies as it is set");
        assert_eq!(p.screen().pending("master"), Some("0.5"), "{original}");
        assert_eq!(p.screen().applied("master"), Some("0.5"));
        // The pointer may leave the row sideways or up: the drag still follows its x.
        p.handle(UiInput::PointerMoved(Vec2 {
            x: at(0.9).x,
            y: y - 300.0,
        }));
        assert_eq!(p.screen().pending("master"), Some("0.9"));
        // Past the ends the value stops at them.
        p.handle(UiInput::PointerMoved(at(2.0)));
        assert_eq!(p.screen().pending("master"), Some("1"));
        p.handle(UiInput::PointerMoved(at(-1.0)));
        assert_eq!(p.screen().pending("master"), Some("0"));
        // A move that stays on the same step changes nothing.
        let out = p.handle(UiInput::PointerMoved(Vec2 {
            x: at(0.0).x + 1.0,
            y,
        }));
        assert!(!out.applied);
        p.handle(UiInput::PointerReleased(at(0.0)));
        // After the release a move is only a move.
        p.handle(UiInput::PointerMoved(at(0.7)));
        assert_eq!(p.screen().pending("master"), Some("0"));
    }
}

/// T03-146: for a finger a tap on a slider's caption only selects the row; its track and arrows change it, and a choice still
/// flips at a tap. With a mouse the caption steps the value up as it always did.
#[test]
fn a_tap_on_a_sliders_caption_only_selects_it_for_a_finger() {
    for original in [false, true] {
        let tap = |p: &mut OptionsPanel, share: f32| {
            let rect = p.row_rect(0);
            let at = Vec2 {
                x: rect.x + rect.w * share,
                y: rect.y + rect.h / 2.0,
            };
            p.handle(UiInput::PointerPressed(at));
            p.handle(UiInput::PointerReleased(at));
        };
        // A mouse: the caption steps up.
        let mut p = on_master(original);
        tap(&mut p, 0.1);
        assert_eq!(p.screen().pending("master"), Some("0.9"), "{original}");
        // A finger: it selects, and the arrow and the track still work.
        crate::finger::with_press(Some(110.0), || {
            let mut p = on_master(original);
            tap(&mut p, 0.1);
            assert_eq!(p.screen().pending("master"), Some("0.8"), "{original}");
            assert_eq!(p.screen().focused(), "master");
            tap(&mut p, 0.93);
            assert_eq!(p.screen().pending("master"), Some("0.9"), "{original}");
            // A choice flips at a tap, as it did.
            let mut p = panel();
            p.set_original(original);
            press(&mut p, NavInput::Down);
            let rect = p.row_rect(0);
            let at = Vec2 {
                x: rect.x + rect.w * 0.1,
                y: rect.y + rect.h / 2.0,
            };
            p.handle(UiInput::PointerPressed(at));
            assert_eq!(p.screen().pending("size"), Some("1280x720"), "{original}");
        });
    }
}

#[test]
fn in_the_originals_look_the_arrows_are_where_they_are_drawn() {
    let mut p = on_master(true);
    let rect = p.row_rect(0);
    let y = rect.y + rect.h / 2.0;
    let at = |share: f32| Vec2 {
        x: rect.x + rect.w * share,
        y,
    };
    // The skin draws "<" at 67 % of the row and ">" at 93 %.
    p.handle(UiInput::PointerPressed(at(0.67)));
    assert_eq!(p.screen().pending("master"), Some("0.7"));
    p.handle(UiInput::PointerReleased(at(0.67)));
    p.handle(UiInput::PointerPressed(at(0.93)));
    assert_eq!(p.screen().pending("master"), Some("0.8"));
    p.handle(UiInput::PointerReleased(at(0.93)));
    p.handle(UiInput::PointerPressed(at(0.93)));
    assert_eq!(p.screen().pending("master"), Some("0.9"));
}

/// T03-105.
#[test]
fn the_hosts_button_is_on_the_page_with_the_row_and_says_only_that_it_was_pressed() {
    let mut p = hub_panel().with_host_button("vsync", "MOVE THINGS");
    let pages = p.hub().unwrap().pages.len();
    let entries = p.hub().unwrap().entries.clone();
    let mut found = 0;
    for entry in 0..entries.len() {
        let mut p = p.clone();
        p.open_hub_entry(entry);
        let at = (0..p.footer_count()).find(|&i| p.footer_label(i) == "MOVE THINGS");
        if let Some(i) = at {
            found += 1;
            let before = p.screen().applied("vsync").map(str::to_owned);
            let out = p.press_hub_footer(i);
            assert_eq!(out, PanelOutcome::HOST_BUTTON);
            assert_eq!(p.screen().applied("vsync").map(str::to_owned), before);
        }
    }
    assert!(found <= 1 && pages >= entries.len());
    // The page may be one that opens from another: opened straight it has the button.
    let titles: Vec<String> = p
        .hub()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.title.clone())
        .collect();
    let with: Vec<&String> = titles
        .iter()
        .filter(|title| {
            p.open_direct(title, None)
                && (0..p.footer_count()).any(|i| p.footer_label(i) == "MOVE THINGS")
        })
        .collect();
    assert_eq!(with.len(), 1, "{with:?}");
    let none = hub_panel().with_host_button("no such row", "X");
    assert!((0..none.footer_count()).all(|i| none.footer_label(i) != "X"));
}

#[test]
fn the_auto_detect_button_is_on_the_page_with_the_row_and_applies_the_detected_value() {
    // the page of the video tab has "vsync"; the host's detection says it should be off
    let mut p = hub_panel().with_auto_detect("vsync");
    // the audio page has no such row: no button
    press(&mut p, NavInput::Activate);
    assert_eq!(button_labels(&p), ["DEFAULT SETTINGS"]);
    press(&mut p, NavInput::Back);
    // the video page: its link, then the new button before Defaults and Apply
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert_eq!(
        button_labels(&p),
        ["EXTRA", "AUTO DETECT QUALITY", "DEFAULT SETTINGS", "APPLY"]
    );
    assert_eq!(p.screen().applied("vsync"), Some("on"));
    // the press only asks the host to test; nothing changes until it answers
    let out = press_button(&mut p, "AUTO DETECT QUALITY");
    assert!(out.auto_detect && !out.applied);
    assert_eq!(p.screen().applied("vsync"), Some("on"));
    assert!(p.apply_auto_detect("off").applied);
    assert_eq!(p.screen().applied("vsync"), Some("off"));
    // the same answer again changes nothing
    assert!(!p.apply_auto_detect("off").applied);
}

#[test]
fn a_panel_without_a_detection_has_no_such_button() {
    let mut p = hub_panel();
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert!(!button_labels(&p).iter().any(|l| l.contains("AUTO")));
}

// ------------------------------------------------------------------ T10-012b: text rows and row hints

fn text_panel() -> OptionsPanel {
    let rows = vec![
        RowSpec::new("name", "Player name", RowKind::Text { max: 5 }, "Sam")
            .hint("Your name in a co-op game."),
        RowSpec::new("fire", "Friendly fire", RowKind::Toggle, "off")
            .hint("Players hurt each other."),
    ];
    OptionsPanel::new(SettingsScreen::new(vec![TabSpec::new("Network", rows)], 15.0).unwrap())
}

#[test]
fn a_text_row_is_typed_into_kept_with_enter_and_dropped_with_escape() {
    let mut p = text_panel();
    into_rows(&mut p);
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::NONE);
    assert_eq!(p.editing(), Some(("name", "Sam")));
    assert!(texts(&p).iter().any(|t| t == "Sam_"), "the cursor shows");
    p.edit_backspace();
    p.edit_backspace();
    p.edit_backspace();
    p.edit_backspace(); // nothing left, no panic
    p.edit_text("An\nn");
    assert_eq!(
        p.editing(),
        Some(("name", "Ann")),
        "control characters are dropped"
    );
    // Esc leaves the old name.
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::NONE);
    assert_eq!(p.editing(), None);
    assert_eq!(p.screen().applied("name"), Some("Sam"));
    // Typing again and Enter applies it.
    press(&mut p, NavInput::Activate);
    p.edit_backspace();
    p.edit_text("ara");
    assert!(p.edit_finish(true).applied);
    assert_eq!(p.screen().applied("name"), Some("Saara"));
}

#[test]
fn a_text_row_stops_at_its_limit_and_a_click_ends_the_typing() {
    let mut p = text_panel();
    into_rows(&mut p);
    press(&mut p, NavInput::Activate);
    p.edit_text("abcdefghij");
    assert_eq!(
        p.editing(),
        Some(("name", "Samab")),
        "five characters at most"
    );
    let out = p.handle(UiInput::PointerPressed(Vec2 { x: 5.0, y: 5.0 }));
    assert!(out.applied);
    assert_eq!(p.screen().applied("name"), Some("Samab"));
    // Typed text with nothing being edited does nothing.
    p.edit_text("zzz");
    p.edit_backspace();
    assert_eq!(p.screen().applied("name"), Some("Samab"));
}

#[test]
fn the_focused_rows_hint_is_the_line_under_the_rows() {
    let mut p = text_panel();
    into_rows(&mut p);
    assert_eq!(p.view().hint, "Your name in a co-op game.");
    press(&mut p, NavInput::Down);
    assert_eq!(p.view().hint, "Players hurt each other.");
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Activate);
    assert!(p.view().hint.starts_with("Type the text"));
}

#[test]
fn a_page_opened_straight_has_no_links_behind_it_and_back_leaves_the_screen() {
    let mut p = hub_panel();
    assert!(!p.open_direct("NO SUCH PAGE", None));
    assert!(p.on_hub(), "nothing changed");
    assert!(p.open_direct("AUDIO OPTIONS", Some("music")));
    assert!(!p.on_hub());
    assert_eq!(p.view().caption, "AUDIO OPTIONS");
    assert_eq!(
        p.screen().focused(),
        "music",
        "the focus is on the row asked for"
    );
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::CLOSE);
}

#[test]
fn a_page_opened_straight_returns_to_its_parent_page_first() {
    let mut p = hub_panel();
    assert!(p.open_direct("VIDEO OPTIONS", None));
    // The extra page opens from the video page: Back from it shows the video page, Back from that leaves.
    press(&mut p, NavInput::Up);
    for _ in 0..4 {
        press(&mut p, NavInput::Left);
    }
    press(&mut p, NavInput::Activate);
    assert_eq!(p.view().caption, "EXTRA");
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::NONE);
    assert_eq!(p.view().caption, "VIDEO OPTIONS");
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::CLOSE);
    // A page that another page links to, opened straight, has nothing behind it: Back leaves at once.
    let mut p = hub_panel();
    assert!(p.open_direct("EXTRA", None));
    assert_eq!(press(&mut p, NavInput::Back), PanelOutcome::CLOSE);
}

/// T10-166: a pad takes the bindings of a row away with one button; nothing else on the screen loses anything by it.
#[test]
fn the_focused_key_row_is_cleared_without_waiting_for_a_key() {
    let mut p = keys_panel();
    assert!(!p.clear_focused().applied, "the focus is not on a row");
    into_rows(&mut p);
    assert!(p.clear_focused().applied);
    assert_eq!(p.screen().applied("key_0"), Some(""));
    assert_eq!(p.capturing(), None);
    press(&mut p, NavInput::Down);
    press(&mut p, NavInput::Activate);
    assert!(!p.clear_focused().applied, "the row waits for a key");
    assert!(p.capturing().is_some());
}

/// A video page whose size row does nothing while the mode row says "full": the Resolution row of a borderless window (T10-193).
fn quiet_screen() -> SettingsScreen {
    let video = vec![
        RowSpec::new(
            "mode",
            "Mode",
            RowKind::Choice(vec!["window".into(), "full".into()]),
            "window",
        )
        .risky(),
        RowSpec::new(
            "size",
            "Resolution",
            RowKind::Choice(vec!["800x600".into(), "1280x720".into()]),
            "800x600",
        )
        .risky()
        .quiet_when("mode", "full"),
    ];
    SettingsScreen::new(vec![TabSpec::new("Video", video)], 15.0).unwrap()
}

#[test]
fn a_size_that_does_nothing_in_the_full_mode_asks_nothing() {
    let mut s = quiet_screen();
    assert!(s.is_risky("size") && s.is_risky("mode"));
    s.set_text("mode", "full").unwrap();
    s.apply(0.0).unwrap();
    assert!(s.is_confirming(), "the mode asks");
    s.confirm();
    // under "full" the size is applied at once, as an ordinary row
    s.set_text("size", "1280x720").unwrap();
    assert!(!s.is_risky("size"));
    let outcome = s.apply(1.0).unwrap();
    assert_eq!(outcome.changes.len(), 1);
    assert!(!s.is_confirming(), "no countdown for a size nothing uses");
    // back in a window the size asks again
    s.set_text("mode", "window").unwrap();
    assert!(s.is_risky("size"));
}

#[test]
fn the_panel_applies_a_quiet_size_at_once_and_holds_a_risky_one() {
    let mut p = OptionsPanel::new(quiet_screen());
    press(&mut p, NavInput::Down); // mode
    press(&mut p, NavInput::Right); // pending "full", waits for Apply
    assert_eq!(p.screen().applied("mode"), Some("window"));
    press(&mut p, NavInput::Down); // size
    assert_eq!(press(&mut p, NavInput::Right), PanelOutcome::APPLIED);
    assert_eq!(p.screen().applied("size"), Some("1280x720"));
    assert_eq!(
        p.screen().pending("mode"),
        Some("full"),
        "the mode still waits"
    );
    assert!(!p.is_confirming());
}

#[test]
fn a_panel_built_again_stands_where_the_old_one_stood_with_its_waiting_edits() {
    let mut old = panel();
    press(&mut old, NavInput::Right); // Audio tab
    press(&mut old, NavInput::Down); // its first row
    press(&mut old, NavInput::Down); // music
    press(&mut old, NavInput::Left);
    let mut fresh = panel();
    fresh.take_place_of(&old);
    assert_eq!(fresh.screen().tab(), old.screen().tab());
    assert_eq!(fresh.screen().focused(), "music");
    assert_eq!(fresh.slot, old.slot);
    // a risky edit that waited for Apply waits still
    let mut old = panel();
    press(&mut old, NavInput::Down);
    press(&mut old, NavInput::Right);
    let mut fresh = panel();
    fresh.take_place_of(&old);
    assert_eq!(fresh.screen().pending("size"), Some("1280x720"));
    assert_eq!(fresh.screen().applied("size"), Some("800x600"));
}

/// T10-226: a list dragged by its side while a button has the focus stays where the finger left it at the next touch.
#[test]
fn a_page_scrolled_with_a_button_in_focus_does_not_jump_back() {
    let mut p = keys_panel();
    into_rows(&mut p);
    // From the first row up to the tabs, and up to the buttons at the bottom.
    press(&mut p, NavInput::Up);
    press(&mut p, NavInput::Up);
    assert!(p.scrollable());
    p.pan(-3.5 * (ROW_H + ROW_GAP));
    let scrolled = p.scroll_window().0;
    assert_eq!(scrolled, 3);
    p.handle(UiInput::PointerMoved(Vec2 { x: 1.0, y: 1.0 }));
    assert_eq!(p.scroll_window().0, scrolled);
}
