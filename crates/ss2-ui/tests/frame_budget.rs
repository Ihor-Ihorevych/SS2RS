//! The UI frame budget (roadmap T10-023; `docs/UI_BUDGET.md`): how many draw calls a screen may cost, and that a **warm frame
//! does not allocate**.
//!
//! This test is safe code only (the workspace denies `unsafe_code`; see `docs/CODING_STANDARDS.md`, "Unsafe"), so it cannot
//! count allocations. It checks the two things that make this code allocate: **an owned `String` in a text run** (fixed text is
//! `Cow::Borrowed`) and **a draw list that has to grow**. A counting-allocator version was run once to measure the real number (0 allocations
//! in 200 warm frames of each screen) and is not committed, because `unsafe` needs the approval of the crate owner and a second maintainer
//! (T10-023b).

use std::borrow::Cow;

use ss2_core::input::NavInput;
use ss2_core::settings::Settings;
use ss2_ui::coop_menu::CoopMenu;
use ss2_ui::coop_overlays::{ChatKind, CoopOverlays, ScoreEntry};
use ss2_ui::data_wizard::WizardInput;
use ss2_ui::devconsole::{ConsoleView, LineKind};
use ss2_ui::import_screen::ImportScreen;
use ss2_ui::level_select::PickerEntry;
use ss2_ui::lobby::{Lobby, LobbyConfig};
use ss2_ui::options_panel::OptionsPanel;
use ss2_ui::session_screens::{DeathMode, DeathScreen, LevelStats, SummaryScreen};
use ss2_ui::settings_model::{RowKind, RowSpec, SettingsScreen, TabSpec};
use ss2_ui::{DrawList, Menu, UiInput};

/// The budget of one frame of one screen: quads and text runs (each is a draw item in the renderer).
const MAX_QUADS: usize = 24;
const MAX_TEXTS: usize = 32;

/// The budget of the newer screens, which hold more than the menus: long lists, a full scoreboard with the chat, the console's
/// scrollback.
const MAX_SCREEN_QUADS: usize = 48;
const MAX_SCREEN_TEXTS: usize = 128;

fn press(menu: &mut Menu, steps: &[NavInput]) {
    for s in steps {
        menu.handle(UiInput::Nav(*s));
    }
}

/// A menu on each of its screens: the main menu, options (down, activate) and about (down, down, activate).
fn screens() -> Vec<(&'static str, Menu)> {
    let main = Menu::new(Settings::default());
    let mut options = Menu::new(Settings::default());
    press(&mut options, &[NavInput::Down, NavInput::Activate]);
    let mut about = Menu::new(Settings::default());
    press(
        &mut about,
        &[NavInput::Down, NavInput::Down, NavInput::Activate],
    );
    vec![("main", main), ("options", options), ("about", about)]
}

#[test]
fn a_warm_frame_stays_inside_the_draw_call_budget_and_needs_nothing_that_allocates() {
    for (name, mut menu) in screens() {
        let mut list = DrawList::default();
        // Warm up: the first frames may grow the lists.
        for _ in 0..4 {
            menu.draw_into(&mut list);
        }
        let (quads, texts) = (list.quads.len(), list.texts.len());
        assert!(
            quads <= MAX_QUADS && texts <= MAX_TEXTS,
            "{name}: {quads} quads and {texts} text runs exceed {MAX_QUADS} and {MAX_TEXTS}"
        );
        assert!(
            quads + texts > 0,
            "{name}: an empty screen would make the checks below meaningless"
        );

        let capacities = (list.quads.capacity(), list.texts.capacity());
        for frame in 0..200 {
            menu.draw_into(&mut list);
            assert!(
                list.texts
                    .iter()
                    .all(|t| matches!(t.text, Cow::Borrowed(_))),
                "{name} frame {frame}: a text run owns its string, which allocates every frame: {:?}",
                list.texts.iter().find(|t| matches!(t.text, Cow::Owned(_)))
            );
            assert_eq!(
                (list.quads.capacity(), list.texts.capacity()),
                capacities,
                "{name} frame {frame}: the draw list had to grow"
            );
        }

        // Changing what is shown must not make a warm frame need more either: step through every item.
        for _ in 0..8 {
            menu.handle(UiInput::Nav(NavInput::Down));
            menu.draw_into(&mut list);
            assert!(
                list.texts
                    .iter()
                    .all(|t| matches!(t.text, Cow::Borrowed(_))),
                "{name} after moving the focus"
            );
            assert_eq!(
                (list.quads.capacity(), list.texts.capacity()),
                capacities,
                "{name} after moving the focus"
            );
        }
    }
}

#[test]
fn a_reused_list_equals_a_fresh_one_and_keeps_nothing_of_the_previous_frame() {
    for (name, menu) in screens() {
        let mut reused = DrawList::default();
        menu.draw_into(&mut reused);
        assert_eq!(reused, menu.draw(), "{name}");
        // A list that held another screen is cleared first.
        let mut other = Menu::new(Settings::default()).draw();
        let leftover = other.quads.len();
        menu.draw_into(&mut other);
        assert_eq!(
            other,
            menu.draw(),
            "{name}: a reused list must not keep the previous frame (it had {leftover} quads)"
        );
    }
}

/// Draws one screen into the list, as a game's frame would.
type Draw = Box<dyn Fn(&mut DrawList)>;

fn settings_rows() -> OptionsPanel {
    // More rows than fit, so that the screen draws as many as it ever does.
    let rows = (0..30)
        .map(|i| {
            let id: &'static str = Box::leak(format!("row{i}").into_boxed_str());
            RowSpec::new(id, "A setting", RowKind::Toggle, "on")
        })
        .collect();
    OptionsPanel::new(SettingsScreen::new(vec![TabSpec::new("Video", rows)], 15.0).unwrap())
}

fn session_menu() -> CoopMenu {
    let levels = vec![PickerEntry {
        id: "a".into(),
        group: "A".into(),
        label: "A level".into(),
    }];
    let mut menu = CoopMenu::new(levels, "a", "Ann");
    for key in [NavInput::Down, NavInput::Activate] {
        menu.handle(WizardInput::Ui(UiInput::Nav(key)));
    }
    menu
}

fn busy_overlays() -> CoopOverlays {
    let mut all = CoopOverlays::default();
    let players: Vec<ScoreEntry> = (0..16)
        .map(|id| ScoreEntry {
            id,
            name: "Player".into(),
            kills: id,
            deaths: 1,
            score: 100,
            ping_ms: Some(20),
            local: false,
            talking: false,
        })
        .collect();
    all.scoreboard.set_held(true);
    all.scoreboard.set_entries(&players);
    for _ in 0..20 {
        all.chat.push(ChatKind::Player, "Ann", "on my way");
    }
    all
}

/// Every screen added since the menus. The HUD has its budget in `ss2_ui::hud`'s own tests (it needs fonts and pictures).
fn newer_screens() -> Vec<(&'static str, Draw)> {
    let settings = settings_rows();
    let session = session_menu();
    let lobby = Lobby::new(LobbyConfig::default());
    let death = DeathScreen::new(DeathMode::Solo);
    let summary = SummaryScreen::new(LevelStats {
        level: "A level".into(),
        kills: 1,
        kills_total: 2,
        secrets: 0,
        secrets_total: 1,
        elapsed_secs: 60,
        par_secs: Some(90),
        score: Some(100),
    });
    let import = ImportScreen::new(Some("No game data yet.".into()), true);
    let overlays = busy_overlays();
    let mut console = ConsoleView::new(200);
    console.toggle();
    for _ in 0..200 {
        console.print("a line of the console".into(), LineKind::Output);
    }
    vec![
        ("settings", Box::new(move |l| settings.draw_into(l))),
        (
            "session settings",
            Box::new(move |l| {
                l.clear();
                session.draw(l);
            }),
        ),
        ("lobby", Box::new(move |l| lobby.draw_into(l))),
        ("death", Box::new(move |l| death.draw_into(l))),
        ("summary", Box::new(move |l| summary.draw_into(l))),
        ("import", Box::new(move |l| import.draw_into(l))),
        (
            "co-op overlays",
            Box::new(move |l| {
                l.clear();
                overlays.draw_into(&[], &[], l);
            }),
        ),
        ("console", Box::new(move |l| *l = console.draw())),
    ]
}

/// The newer screens format their text as they draw, so they are held to the draw calls, to a list that stops growing and to one
/// that keeps nothing of the previous frame, not to the menus' "no owned text".
#[test]
fn the_newer_screens_stay_inside_their_draw_call_budget() {
    for (name, draw) in newer_screens() {
        let mut list = DrawList::default();
        draw(&mut list);
        let (quads, texts) = (list.quads.len(), list.texts.len());
        assert!(
            quads <= MAX_SCREEN_QUADS && texts <= MAX_SCREEN_TEXTS,
            "{name}: {quads} quads and {texts} text runs exceed {MAX_SCREEN_QUADS} and {MAX_SCREEN_TEXTS}"
        );
        assert!(texts > 0, "{name}: an empty screen");
        let first = list.clone();
        let capacities = (list.quads.capacity(), list.texts.capacity());
        for frame in 0..50 {
            draw(&mut list);
            assert_eq!(list, first, "{name} frame {frame}: the frame changed");
            assert_eq!(
                (list.quads.capacity(), list.texts.capacity()),
                capacities,
                "{name} frame {frame}: the draw list had to grow"
            );
        }
        println!("{name}: {quads} quads, {texts} text runs");
    }
}
