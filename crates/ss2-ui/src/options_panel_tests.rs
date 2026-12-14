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
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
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
    assert_eq!(press(&mut p, NavInput::Activate), PanelOutcome::APPLIED);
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
    let back = footer_rect(2);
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
    assert!(m.options.as_ref().unwrap().is_confirming());
    assert!(m.tick(19.0).is_empty());
    assert_eq!(m.tick(20.0), vec![MenuCommand::OptionsApplied]);
    assert_eq!(m.options_screen().unwrap().applied("size"), Some("800x600"));
    m.handle(nav(NavInput::Back));
    assert_eq!(m.screen(), ScreenId::Pause);
}
