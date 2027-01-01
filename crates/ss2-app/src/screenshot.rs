//! Encode offscreen menu screenshots and in-window captures as PNG.

use std::fs::File;
use std::io::BufWriter;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use ss2_core::input::NavInput;
use ss2_core::settings::Settings;
use ss2_render::{ImageRgba8, Renderer};
use ss2_ui::level_select::LevelPicker;
use ss2_ui::{DrawList, Menu, ScreenId, UiInput, theme};

use crate::level_session::{GameData, data_dir};
use crate::menu_view::MenuView;
use crate::play::Levels;

/// Render `screen` (`None`: the level list) at `size` into `out` (PNG, RGBA). With the game's data
/// (`SS2_DATA_DIR`, or an install that is found) the menus are the original's, else the placeholder's.
pub fn take(screen: Option<ScreenId>, out: &Path, size: (u32, u32)) -> Result<(), String> {
    let mut renderer = Renderer::new_offscreen(size).map_err(|e| e.to_string())?;
    // A diagnostic: `SS2_SHOT_UI_SCALE=0.7` draws the screen at that menu size (T10-057).
    if let Some(scale) = std::env::var("SS2_SHOT_UI_SCALE")
        .ok()
        .and_then(|v| v.parse::<f32>().ok())
    {
        crate::set_ui_scale(scale);
        renderer.set_ui_scale(scale);
    }
    // A diagnostic: `SS2_SHOT_TOUCH=1` draws the touch controls (T03-094) at rest over bands of colour, `SS2_SHOT_TOUCH=held` with a
    // finger on every one, `SS2_SHOT_TOUCH=edit` the screen they are arranged on, `SS2_SHOT_TOUCH=usual` without
    // combo weapons and with the sniper rifle (T03-105), `SS2_SHOT_TOUCH=edit:compact` and `edit:large` that screen after a ready-made
    // layout was chosen on it (T03-073), `SS2_SHOT_TOUCH=edit:undo` after it and a tap on UNDO; the `SS2_TOUCH_*` settings apply,
    // and `SS2_SHOT_LANGUAGE` the words.
    if let Ok(what) = std::env::var("SS2_SHOT_TOUCH") {
        return touch_shot(&what, &mut renderer, size, out);
    }
    // A diagnostic (T03-106): `SS2_TOUCH=1` lays the menus out for a finger, on a display of `SS2_PPI` pixels to the inch (395,
    // a phone's, unless said), as the app does with the touch controls on.
    let touch = crate::touch_overlay::TouchPrefs::from(
        None,
        &|name| std::env::var(name).ok(),
        cfg!(target_os = "android"),
    );
    if touch.enabled
        && let Some(canvas) = crate::window_canvas(size.0, size.1)
    {
        let ppi = std::env::var("SS2_PPI")
            .ok()
            .and_then(|v| v.trim().parse::<f32>().ok())
            .unwrap_or(395.0);
        ss2_ui::finger::set_press(Some(ss2_ui::finger::units_of_mm(
            ss2_ui::finger::AIM_MM,
            ppi,
            canvas.scale,
        )));
    }
    let game = data_dir(None).and_then(|dir| GameData::open(&dir)).ok();
    let mut view = MenuView::default();
    if let Some(game) = &game {
        view.load(&mut renderer, game.vfs());
    }
    // A diagnostic: `SS2_SHOT_LANGUAGE=deu` writes the menus in that language (T10-085).
    let mut strings = std::env::var("SS2_SHOT_LANGUAGE").map_or_else(
        |_| ss2_ui::l10n::StringTable::new(),
        |locale| crate::strings::load(game.as_ref().map(GameData::vfs), &locale),
    );
    // A diagnostic: `SS2_SHOT_TABLE=file` reads one more translation table over them, as a pack's would be read (T10-169).
    if let Some(bytes) =
        std::env::var_os("SS2_SHOT_TABLE").and_then(|file| std::fs::read(file).ok())
    {
        strings.add_table(&ss2_core::text::decode_text(&bytes));
    }
    view.set_strings(strings.clone());
    ss2_ui::key_words::set_strings(&strings);
    view.set_window(size);
    // A diagnostic: `SS2_SHOT_PAD=1` shows the screen as a player with a pad sees it (T10-166), `ps` with a PlayStation's.
    ss2_ui::pad_words::set_playstation(std::env::var("SS2_SHOT_PAD").as_deref() == Ok("ps"));
    view.set_pad(std::env::var("SS2_SHOT_PAD").is_ok());
    let mut menu = Menu::new(Settings::default());
    menu.set_original(view.ready());
    // A diagnostic: `SS2_SHOT_ASK=update` or `restart` shows the updater's question over the screen (T12-029).
    match std::env::var("SS2_SHOT_ASK").as_deref() {
        Ok("update") => menu.ask(ss2_ui::question::Question::UpdateGame),
        Ok("restart") => menu.ask(ss2_ui::question::Question::RestartProgram),
        _ => {}
    }
    // A diagnostic: `SS2_SHOT_SLOTS=save` or `load` draws the save list over made-up saves, `movies` the Extras page (`SS2_SHOT_SLOTS_ASK=1` with
    // the overwrite question up), the first one's level picture from the install.
    if let Ok(mode) = std::env::var("SS2_SHOT_SLOTS") {
        return slots_shot(&mode, game, &mut renderer, &mut view, &strings, out);
    }
    // A diagnostic: `SS2_SHOT_PROFILES=list` draws the profile list over made-up profiles; `new`, `rename`, `delete`, `short` (an
    // empty name), `taken` (a name in use) and `full` (no room for another) show the popups over it; `settings` the page of the player's settings
    // (T10-095, `SS2_SHOT_PROFILES_LINK=n` focuses the nth link, `settings_name` opens the name popup over it).
    if let Ok(what) = std::env::var("SS2_SHOT_PROFILES") {
        return profiles_shot(&what, &mut renderer, &mut view, size, out);
    }
    // A diagnostic: `SS2_SHOT_COOP=hub`, `hosts`, `empty`, `session`, `levels`, `character`, `address` or `problem` draws that multiplayer
    // screen over made-up games (T10-150); `marks` the places a team marked (T09-012) and
    // the chat (T10-014b).
    if let Ok(what) = std::env::var("SS2_SHOT_COOP") {
        if what == "marks" {
            return marks_shot(&mut renderer, size, out);
        }
        return coop_shot(&what, game, &mut renderer, &mut view, size, out);
    }
    // A diagnostic: `SS2_SHOT_SETUP=1` draws the single player set-up screen (T10-164), `warn` with the multipliers
    // changed and the warning shown.
    if let Ok(what) = std::env::var("SS2_SHOT_SETUP") {
        return setup_shot(&what, &mut renderer, &mut view, &strings, out);
    }
    // A diagnostic (T03-146): `SS2_SHOT_WIZARD=path` draws the first-run wizard on the page where a folder path is typed, which is drawn
    // as a plain list (before there is any game data); with `SS2_SHOT_KEYBOARD` the keyboard is over it, as on a phone.
    if std::env::var("SS2_SHOT_WIZARD").is_ok() {
        use ss2_ui::data_wizard::{DataWizard, WizardInput};
        let mut wizard = DataWizard::new(None);
        wizard.set_candidates(Vec::new());
        wizard.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
        wizard.handle(WizardInput::Text(
            "/storage/emulated/0/Download/SeriousSam2".into(),
        ));
        let image = plain_image(&mut renderer, &wizard.draw(), size);
        return save_png(out, &image.map_err(|e| e.to_string())?);
    }
    // A diagnostic: `SS2_SHOT_STATISTICS=1` draws the level-end statistics, counted through, over made-up numbers.
    if std::env::var("SS2_SHOT_STATISTICS").is_ok() {
        return statistics_shot(&mut renderer, &mut view, out);
    }
    let Some(screen) = screen else {
        let mut list = DrawList::default();
        let picker = LevelPicker::new(Levels::new(game).entries());
        let image = if view.build_levels(&picker.view(), 0.0) {
            renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
        } else {
            picker.draw(&mut list);
            renderer.render_to_image(&list, theme::BACKGROUND)
        };
        return save_png(out, &image.map_err(|e| e.to_string())?);
    };
    match screen {
        ScreenId::Main | ScreenId::Title => {}
        ScreenId::MainContinue => menu.set_can_continue(true),
        ScreenId::SingleNew | ScreenId::SingleContinue | ScreenId::Difficulty => {
            menu.set_original(true);
            menu.set_can_continue(screen == ScreenId::SingleContinue);
            menu.open_single();
            if screen == ScreenId::Difficulty {
                // New Game is the first row without a saved game.
                menu.handle(UiInput::Nav(NavInput::Activate));
            }
        }
        ScreenId::Options => {
            // The original's main menu has "MULTIPLAYER" and "PLAY DEMOS" above it (T10-150, T10-165).
            for _ in 0..1 + 2 * usize::from(menu.is_original()) {
                menu.handle(UiInput::Nav(NavInput::Down));
            }
            menu.handle(UiInput::Nav(NavInput::Activate));
            // The screen the player gets (T04-052): the tabbed one, built from the defaults.
            let keys = crate::controls::KeyMap::standard();
            if let Some(panel) = crate::options::panel(
                &ss2_game::settings::GameSettings::default(),
                &crate::options::resolutions(&[], None),
                &keys,
                &keys,
                // `SS2_TOUCH=1` shows the touch controls' rows (T03-052).
                crate::touch_overlay::TouchPrefs::from(
                    None,
                    &|name| std::env::var(name).ok(),
                    cfg!(target_os = "android"),
                )
                .enabled
                .then(ss2_platform::touch_controls::TouchSettings::default),
                // The button is shown as on a machine that can be tested.
                true,
                &strings,
                &crate::options::NetShown {
                    languages: &crate::strings::folders(None),
                    prefs: &crate::coop_lan::CoopPrefs::default(),
                    net_graph: false,
                    // `SS2_SHOT_OPTIONS_HOSTING=1` shows the rows of a host.
                    hosting: std::env::var("SS2_SHOT_OPTIONS_HOSTING").is_ok_and(|v| v == "1"),
                },
            ) {
                menu.set_options_panel(panel);
                // A diagnostic: the hub of pages is drawn, unless `SS2_SHOT_OPTIONS_PAGE` says how many links down to open (0 is the
                // first: Game, Video, Audio, Network in the original's order); `SS2_SHOT_OPTIONS_BUTTON` then presses the nth button
                // under the rows (the page that opens from it), and `SS2_SHOT_OPTIONS_DOWN` is how many rows the focus goes down after that.
                let count = |name: &str| {
                    std::env::var(name)
                        .ok()
                        .and_then(|v| v.parse::<usize>().ok())
                };
                if let Some(links) = count("SS2_SHOT_OPTIONS_PAGE") {
                    for _ in 0..links {
                        menu.handle(UiInput::Nav(NavInput::Down));
                    }
                    menu.handle(UiInput::Nav(NavInput::Activate));
                    if let Some(button) = count("SS2_SHOT_OPTIONS_BUTTON") {
                        // Up goes to the last button, Left to the first, then right to the one asked for.
                        menu.handle(UiInput::Nav(NavInput::Up));
                        for _ in 0..8 {
                            menu.handle(UiInput::Nav(NavInput::Left));
                        }
                        for _ in 0..button {
                            menu.handle(UiInput::Nav(NavInput::Right));
                        }
                        menu.handle(UiInput::Nav(NavInput::Activate));
                    }
                    for _ in 0..count("SS2_SHOT_OPTIONS_DOWN").unwrap_or(0) {
                        menu.handle(UiInput::Nav(NavInput::Down));
                    }
                    // `SS2_SHOT_OPTIONS_LEAVE=1` edits the page's first row (the video page's display mode waits for Apply) and presses Back, so
                    // the shot shows the question over the page.
                    if std::env::var("SS2_SHOT_OPTIONS_LEAVE").is_ok() {
                        menu.handle(UiInput::Nav(NavInput::Right));
                        menu.handle(UiInput::Nav(NavInput::Back));
                    }
                }
            }
        }
        ScreenId::Pause | ScreenId::PauseOriginal => menu.open_pause(),
        ScreenId::PauseHost => {
            menu.set_coop_role(ss2_ui::CoopRole::Host);
            menu.open_pause();
        }
        ScreenId::PauseServer | ScreenId::PauseServerLevels => {
            menu.set_votes(true);
            menu.set_level_votes(screen == ScreenId::PauseServerLevels);
            menu.open_pause();
        }
        ScreenId::Cheats => {
            menu.open_pause();
            menu.open_cheats();
        }
        ScreenId::About => {
            // About is the fourth row of the placeholder's main menu, the ninth of the original's (after Play Demos, Profile Settings, Extras, Mods
            // and the game folder).
            for _ in 0..if menu.is_original() { 8 } else { 3 } {
                menu.handle(UiInput::Nav(NavInput::Down));
            }
            menu.handle(UiInput::Nav(NavInput::Activate));
        }
        ScreenId::GameOver => menu.open_game_over(),
    }
    // A diagnostic: `SS2_SHOT_QUESTION=1` presses Quit on the main or pause menu (Title and Pause of the original) so the shot
    // shows the question over it.
    if std::env::var("SS2_SHOT_QUESTION").is_ok() && menu.is_original() {
        menu.handle(UiInput::Nav(NavInput::Up));
        menu.handle(UiInput::Nav(NavInput::Activate));
    }
    let list = menu.draw();
    // A diagnostic: `SS2_SHOT_CONSOLE=1` opens the developer console over the screen, with the frame-rate overlay on and
    // `help` run (T10-007b).
    let overlay = keyboard_overlay(size).or(std::env::var("SS2_SHOT_CONSOLE")
        .is_ok()
        .then(crate::dev_console::sample_overlay));
    // A quarter of a second: the focused item at its brightest.
    let image = if view.build_menu(&menu, &list, 0.25) {
        let frame = crate::dev_console::with_overlay(view.frame(), overlay.as_ref());
        renderer.render_frame_to_image(&frame, theme::BACKGROUND)
    } else {
        // The overlay lies over the list's words too (a list draws all its quads, then all its text): a frame keeps the order.
        match &overlay {
            Some(overlay) => {
                let frame = crate::dev_console::over(&crate::dev_console::frame_of(&list), overlay);
                renderer.render_frame_to_image(&frame, theme::BACKGROUND)
            }
            None => renderer.render_to_image(&list, theme::BACKGROUND),
        }
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// A diagnostic: `SS2_SHOT_KEYBOARD=1` draws the keyboard of a phone (T10-153) over the screen, `ru` on the Russian letters, `de` with German words and
/// `sym` on the marks (T03-146), `hold` with a finger on the `e` (T10-200); with `SS2_TOUCH=1` and `SS2_PPI` it is the keyboard of that display, made for a finger.
fn keyboard_overlay(size: (u32, u32)) -> Option<DrawList> {
    use ss2_ui::touch_keyboard::{Page, TouchKeyboard};
    let which = std::env::var("SS2_SHOT_KEYBOARD").ok()?;
    let screen = crate::window_metrics(size.0, size.1)?.visible_area();
    let mut keyboard = TouchKeyboard::default();
    match which.as_str() {
        "ru" => {
            keyboard.set_home(true);
            keyboard.set_strings(ss2_ui::l10n::own_table("rus"));
        }
        "de" => keyboard.set_strings(ss2_ui::l10n::own_table("deu")),
        "sym" => keyboard.set_page(Page::Symbols),
        "hold" => {
            let area = TouchKeyboard::area(screen);
            let at = ss2_ui::Vec2 {
                x: area.x + area.w * 0.25,
                y: area.y + area.h * 0.3,
            };
            keyboard.press(1, at, screen);
            (0..2).for_each(|_| {
                keyboard.tick(0.25);
            });
        }
        _ => {}
    }
    let mut list = DrawList::default();
    keyboard.draw(screen, &mut list);
    Some(list)
}

/// The touch controls of a co-op game with combo weapons over a sky, a jungle and a cave: `held` with a finger on every one of
/// them, `edit` on the screen they are arranged on.
fn touch_shot(
    what: &str,
    renderer: &mut Renderer,
    size: (u32, u32),
    out: &Path,
) -> Result<(), String> {
    use ss2_platform::touch::Point;
    use ss2_platform::touch_controls::{ShapeKind, TouchControls};
    use ss2_platform_api::TouchPhase;
    use ss2_ui::hud::{HudCmd, HudFrame};
    let env = |name: &str| std::env::var(name).ok();
    let settings = crate::touch_overlay::TouchPrefs::from(None, &env, true).settings;
    let mut controls = TouchControls::new(settings, size.0, size.1);
    controls.set_team(true);
    controls.set_scores(true);
    controls.set_combo((what != "usual").then_some(true));
    if what == "usual" {
        // As in a game with sprinting allowed and the sniper rifle in hand.
        controls.set_second_fire(Some(ss2_platform::touch_controls::SecondFire::Scope));
    }
    if what == "held" {
        for (finger, shape) in (0..).zip(controls.overlay()) {
            let at = shape.center;
            match shape.kind {
                ShapeKind::StickBase { .. } => {
                    controls.event(finger, TouchPhase::Started, at, 0.0);
                    let pushed = Point::new(at.x + shape.radius * 0.5, at.y - shape.radius * 0.6);
                    controls.event(finger, TouchPhase::Moved, pushed, 0.1);
                }
                ShapeKind::StickThumb { .. } => {}
                ShapeKind::Button { .. } | ShapeKind::Scope { .. } => {
                    controls.event(finger, TouchPhase::Started, at, 0.0);
                }
            }
        }
    }
    let mut shapes = controls.overlay();
    let mut panel = None;
    if what == "edit" || what.starts_with("edit:") {
        use ss2_platform::touch_edit::EditButton;
        let mut editor = ss2_platform::touch_edit::TouchEditor::new(
            settings,
            &ss2_platform::touch_controls::TouchLayout::default(),
            size.0,
            size.1,
        );
        let tap = |editor: &mut ss2_platform::touch_edit::TouchEditor, wanted: EditButton| {
            let found = editor.panel().into_iter().find(|b| b.button == wanted);
            if let Some(b) = found {
                let at = Point::new(b.at.x + b.size.0 / 2.0, b.at.y + b.size.1 / 2.0);
                editor.event(2, TouchPhase::Started, at);
                editor.event(2, TouchPhase::Ended, at);
            }
        };
        match what {
            "edit:compact" => tap(&mut editor, EditButton::Compact),
            "edit:large" => tap(&mut editor, EditButton::Large),
            "edit:undo" => {
                tap(&mut editor, EditButton::Large);
                tap(&mut editor, EditButton::Undo);
            }
            _ => {}
        }
        // For plain `edit`: the grenade button moved to another place, selected and made bigger.
        let grenade = editor.overlay().into_iter().find(|s| {
            matches!(s.kind, ShapeKind::Button { button, .. }
                if button == ss2_platform::touch_controls::TouchButton::Grenade)
        });
        if what == "edit"
            && let Some(at) = grenade.map(|s| s.center)
        {
            editor.event(0, TouchPhase::Started, at);
            let to = Point::new(at.x - at.y * 0.3, at.y);
            editor.event(0, TouchPhase::Moved, to);
            editor.event(0, TouchPhase::Ended, to);
            // Selected, and two steps bigger.
            let plus = editor
                .panel()
                .into_iter()
                .find(|b| b.button == ss2_platform::touch_edit::EditButton::Bigger);
            if let Some(b) = plus {
                let at = Point::new(b.at.x + b.size.0 / 2.0, b.at.y + b.size.1 / 2.0);
                for _ in 0..3 {
                    editor.event(1, TouchPhase::Started, at);
                    editor.event(1, TouchPhase::Ended, at);
                }
            }
        }
        shapes = editor.overlay();
        panel = Some(editor.panel());
    }
    let mut art = crate::touch_art::TouchArt::default();
    art.prepare(renderer, &shapes);
    let (w, h) = (size.0 as f32, size.1 as f32);
    let mut backdrop = HudFrame::default();
    for (i, color) in [
        [0.55, 0.80, 0.98, 1.0],
        [0.93, 0.89, 0.55, 1.0],
        [0.33, 0.58, 0.16, 1.0],
        [0.07, 0.06, 0.09, 1.0],
    ]
    .into_iter()
    .enumerate()
    {
        backdrop.cmds.push(HudCmd::Quad {
            rect: ss2_ui::Rect {
                x: 0.0,
                y: h * i as f32 / 4.0,
                w,
                h: h / 4.0,
            },
            color: ss2_ui::Color(color),
        });
    }
    let mut hud = crate::hud_view::HudView::new();
    hud.add_overlay(&backdrop, size, &|_| None);
    let image_of = |image| art.handle(image);
    let mut frame = HudFrame::default();
    crate::touch_overlay::fill(&shapes, &image_of, &mut frame);
    if let Some(panel) = &panel {
        let strings = std::env::var("SS2_SHOT_LANGUAGE").map_or_else(
            |_| ss2_ui::l10n::StringTable::new(),
            |locale| crate::strings::load(None, &locale),
        );
        let hint = ss2_ui::own_text::say(&strings, crate::touch_overlay::EDIT_HINT);
        let word = |button| crate::touch_overlay::edit_word(&strings, button);
        crate::touch_overlay::edit_panel(panel, &hint, &word, &mut frame);
    }
    hud.add_overlay(&frame, size, &image_of);
    let image = renderer.render_frame_to_image(hud.frame(), theme::BACKGROUND);
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// Marked places as a level shows them: one ahead, an enemy, and one off each side of the screen.
fn marks_shot(renderer: &mut Renderer, size: (u32, u32), out: &Path) -> Result<(), String> {
    use ss2_core::math::Vec3;
    let mut marks = crate::ping_marks::PingMarks::default();
    let places = [
        ("Sam", Vec3::new(-2.0, 0.5, -18.0), false),
        ("Ann", Vec3::new(8.0, -1.0, -25.0), true),
        ("Bo", Vec3::new(60.0, 0.0, -5.0), false),
        ("Mia", Vec3::new(-20.0, 0.0, 15.0), false),
        ("Cy", Vec3::new(-30.0, 40.0, -20.0), false),
    ];
    for (slot, (name, at, enemy)) in (0..).zip(places) {
        marks.add(ss2_game::coop::PlayerSlot(slot), name, at, enemy);
    }
    let aspect = size.0 as f32 / size.1 as f32;
    marks.update(0.0, &ss2_render_api::Camera::default(), aspect);
    let mut list = DrawList::default();
    let area = ss2_ui::Rect {
        x: 0.0,
        y: 0.0,
        w: ss2_ui::CANVAS_W,
        h: ss2_ui::CANVAS_H,
    };
    marks.draw(&mut list, area);
    let mates = [
        ("Ann".to_owned(), Vec3::new(4.0, -2.0, -9.0), false, 100.0),
        ("Bo".to_owned(), Vec3::new(1.0, -2.0, -12.0), false, 45.0),
        ("Mia".to_owned(), Vec3::new(-5.0, -2.0, -14.0), true, 12.0),
    ];
    let tags = crate::name_tags::name_tags(&ss2_render_api::Camera::default(), aspect, &mates);
    crate::name_tags::draw(&tags, &mut list, area);
    let mut chat = crate::chat::Chat::default();
    chat.heard("Ann", "There is a secret behind the waterfall, come here!");
    chat.heard("Bo", "On my way");
    chat.open();
    chat.input(&ss2_platform_api::InputEvent::Text("Wait for me".into()));
    chat.draw(&mut list);
    let image = renderer.render_to_image(&list, theme::BACKGROUND);
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// The multiplayer screen `what` over made-up games and addresses.
fn coop_shot(
    what: &str,
    game: Option<GameData>,
    renderer: &mut Renderer,
    view: &mut MenuView,
    size: (u32, u32),
    out: &Path,
) -> Result<(), String> {
    use ss2_ui::coop_menu::{Build, CoopMenu, FoundGame};
    use ss2_ui::data_wizard::WizardInput;
    let levels = Levels::new(game);
    let mut screen = CoopMenu::new(levels.entries(), "1_1_jungle", "Sam");
    let looks = levels.vfs().map(ss2_game::player_look::all);
    let looks = looks.unwrap_or_default();
    screen.set_characters(looks.iter().map(|l| l.name.clone()).collect(), 2);
    screen.set_max_players(4, crate::coop_lan::PLAYER_LIMITS);
    screen.set_rules(crate::coop_setup::offered(&Default::default()));
    screen.set_own_addresses(vec![std::net::Ipv4Addr::new(192, 168, 1, 20)]);
    let mut press = |downs: usize| {
        for _ in 0..downs {
            screen.handle(WizardInput::Ui(UiInput::Nav(NavInput::Down)));
        }
        screen.handle(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
    };
    match what {
        "hosts" | "empty" => press(0),
        "session" => press(1),
        "levels" => {
            press(1);
            press(7);
        }
        "rules" | "items" => {
            press(1);
            press(if what == "rules" { 5 } else { 6 });
        }
        "address" => press(2),
        "character" => press(4),
        _ => {}
    }
    if what == "address" {
        screen.handle(WizardInput::Text("192.168.1.20:25600".to_string()));
    }
    if what == "hosts" {
        let host = |n: u8, name: &str, level: &str, build| FoundGame {
            address: format!("192.168.1.{n}:25600"),
            name: name.to_string(),
            level: level.to_string(),
            players: n,
            max_players: 4,
            locked: n == 2,
            build,
        };
        screen.set_found_games(vec![
            host(1, "Serious Sam", "1_1_jungle", Build::Same),
            host(2, "Groovy Gregory", "3_1_ChiFang_Suburbs", Build::Same),
            host(3, "Mia", "5_7_DragonCave", Build::Older),
        ]);
    }
    if what == "problem" {
        screen.show_join_problem(&ss2_ui::coop_addr::refused_text(
            "no answer from the host",
            "192.168.1.7:25600",
        ));
    }
    let mut list = DrawList::default();
    screen.draw(&mut list);
    let image = if view.build_coop(&screen.view(), 0.25) {
        let mut page = crate::character_page::CharacterPage::default();
        if let Some(look) = screen.shown_character().and_then(|i| looks.get(i)) {
            // The figure is drawn on a thread of its own.
            for _ in 0..200 {
                page.set(renderer, &levels, Some(&look.id));
                if page.ready() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
        view.draw_over(|fonts, frame| page.draw(fonts, frame));
        let overlay = keyboard_overlay(size);
        let frame = crate::dev_console::with_overlay(view.frame(), overlay.as_ref());
        renderer.render_frame_to_image(&frame, theme::BACKGROUND)
    } else {
        plain_image(renderer, &list, size)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// A plain list as a picture, with the keyboard of `SS2_SHOT_KEYBOARD` over it when that is set: the keyboard comes after the
/// list's words (a list draws all its quads, then all its text), as in the window (T03-146).
fn plain_image(
    renderer: &mut Renderer,
    list: &DrawList,
    size: (u32, u32),
) -> Result<ImageRgba8, ss2_render::RenderError> {
    match keyboard_overlay(size) {
        Some(overlay) => {
            let frame = crate::dev_console::over(&crate::dev_console::frame_of(list), &overlay);
            renderer.render_frame_to_image(&frame, theme::BACKGROUND)
        }
        None => renderer.render_to_image(list, theme::BACKGROUND),
    }
}

/// The profile list over made-up profiles, with the popup `what` names over it.
fn profiles_shot(
    what: &str,
    renderer: &mut Renderer,
    view: &mut MenuView,
    size: (u32, u32),
    out: &Path,
) -> Result<(), String> {
    use ss2_ui::data_wizard::WizardInput;
    use ss2_ui::profile_screen::{MAX_PROFILES, ProfileScreen};
    let mut names: Vec<String> = ["Serious Sam", "Groovy Gregory", "Mia"]
        .iter()
        .map(|n| (*n).to_string())
        .collect();
    if what == "full" {
        names = (0..MAX_PROFILES)
            .map(|i| format!("Player {}", i + 1))
            .collect();
    }
    let mut screen = ProfileScreen::new(names, 0);
    screen.set_kept(Some(0));
    let enter = UiInput::Nav(NavInput::Activate);
    match what {
        "new" => screen.begin_new(),
        // T10-095: the page of the player's settings, with the focus `SS2_SHOT_PROFILES_LINK` links down; `settings_name` has the name popup up.
        "settings" | "settings_name" => {
            screen.open_settings();
            let down = std::env::var("SS2_SHOT_PROFILES_LINK")
                .ok()
                .and_then(|v| v.parse::<usize>().ok());
            for _ in 0..down.unwrap_or(0) {
                screen.handle(UiInput::Nav(NavInput::Down));
            }
            if what == "settings_name" {
                screen.handle(enter);
            }
        }
        "rename" => {
            screen.handle(UiInput::Nav(NavInput::Down));
            screen.begin_rename();
        }
        "delete" => {
            screen.handle(UiInput::Nav(NavInput::Down));
            screen.begin_delete();
        }
        "short" => {
            screen.begin_new();
            for _ in 0..40 {
                screen.handle_typing(WizardInput::Backspace);
            }
            screen.handle(enter);
        }
        "taken" => {
            screen.begin_new();
            for _ in 0..40 {
                screen.handle_typing(WizardInput::Backspace);
            }
            screen.handle_typing(WizardInput::Text("mia".to_string()));
            screen.handle(enter);
        }
        "full" => screen.begin_new(),
        _ => {}
    }
    let mut list = DrawList::default();
    screen.draw(&mut list);
    let image = if view.build_profiles(&screen.view(), 0.25) {
        renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
    } else {
        plain_image(renderer, &list, size)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// The statistics screen after its counters have run, over made-up numbers.
fn statistics_shot(renderer: &mut Renderer, view: &mut MenuView, out: &Path) -> Result<(), String> {
    use ss2_ui::statistics_screen::{Medal, Statistics, StatisticsPlayer, StatisticsScreen};
    let mut screen = StatisticsScreen::new(Statistics {
        score: 12_300,
        difficulty: "NORMAL",
        kills: 61,
        kills_total: 63,
        secrets: 4,
        secrets_total: 5,
        lives: Some(2),
        playing_seconds: 700,
        par_seconds: 900,
        bonuses: [5_000, 610, 800, 2_000, 200],
        // `SS2_SHOT_MEDAL=gold` and `SS2_SHOT_CHEATED=1` show the two things the game does not give yet.
        medal: match std::env::var("SS2_SHOT_MEDAL").as_deref() {
            Ok("serious") => Some(Medal::Serious),
            Ok("gold") => Some(Medal::Gold),
            Ok("silver") => Some(Medal::Silver),
            Ok("bronze") => Some(Medal::Bronze),
            _ => None,
        },
        cheated: std::env::var("SS2_SHOT_CHEATED").is_ok(),
    });
    // A diagnostic (T08-120): `SS2_SHOT_TEAM=8:long:` fills the block with that team, with five-digit scores.
    if let Some(team) = crate::coop_shot::TeamShot::from_env() {
        let players = (0..team.players)
            .map(|i| StatisticsPlayer {
                name: team.names[i].clone(),
                score: 98_765 - 11_111 * i as i64,
                kills: 1_234 - 100 * i as u32,
                deaths: 10_000 + i as u32,
                local: i == 1.min(team.players - 1),
            })
            .collect();
        screen = screen.with_players(players);
        screen.wait_for_host();
    } else if let Ok(count) = std::env::var("SS2_SHOT_PLAYERS") {
        let player = |i: u32| StatisticsPlayer {
            name: ["Serious Sam", "Netricsa", "Hugo"][i as usize % 3].to_owned(),
            score: 4_100 - i64::from(i) * 350,
            kills: 21 - i,
            deaths: i,
            local: i == 1,
        };
        screen = screen.with_players((0..count.parse().unwrap_or(2).min(8)).map(player).collect());
        screen.wait_for_host();
    }
    for _ in 0..600 {
        screen.update(1.0 / 60.0);
    }
    let mut list = DrawList::default();
    screen.draw(&mut list);
    let image = if view.build_statistics(&screen) {
        renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
    } else {
        renderer.render_to_image(&list, theme::BACKGROUND)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

fn setup_shot(
    what: &str,
    renderer: &mut Renderer,
    view: &mut MenuView,
    strings: &ss2_ui::l10n::StringTable,
    out: &Path,
) -> Result<(), String> {
    use ss2_ui::single_setup::{SetupOptions, SetupScreen};
    let warn = what == "warn";
    let options = SetupOptions {
        difficulty: 2,
        enemy_multiplier: if warn { 4 } else { -1 },
        enemy_max_multiplier: 1000,
        rocket_jumping: true,
        combo_weapons: true,
        sprinting: true,
        use_lives: true,
    };
    let mut list = DrawList::default();
    let screen = SetupScreen::new(options, "Approaching the Village");
    let image = if view.build_setup(&screen.view(), 0.0) {
        renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
    } else {
        screen.draw(&mut list);
        ss2_ui::own_text::say_list(strings, &mut list);
        renderer.render_to_image(&list, theme::BACKGROUND)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

fn slots_shot(
    mode: &str,
    game: Option<GameData>,
    renderer: &mut Renderer,
    view: &mut MenuView,
    strings: &ss2_ui::l10n::StringTable,
    out: &Path,
) -> Result<(), String> {
    use ss2_ui::data_wizard::WizardInput;
    use ss2_ui::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    let movies = mode == "movies";
    let mods = mode == "mods";
    let players = mode == "players";
    let demos = mode == "demos";
    let vote = mode == "levels";
    let mode = if mode == "save" {
        SlotMode::Save
    } else {
        SlotMode::Load
    };
    let sample = |file: &str, name: &str, id: &str, level: &str, age: &str| {
        let mut entry = SlotEntry::new(file, name, id, level);
        entry.age = age.to_string();
        entry.date = "2026-12-15 14:03 UTC".to_string();
        // What a game played with mods says (T10-186).
        entry.details = [
            "NORMAL   played 1:12:34",
            "score 12500",
            "kills 37/120   secrets 1/4",
            "mods: Renovation, Extra",
        ]
        .map(str::to_string)
        .to_vec();
        entry
    };
    let mut entries = vec![
        sample(
            "quicksave.ss2save",
            "QUICK SAVE",
            "1_1_jungle",
            "Jungle",
            "just now",
        ),
        sample(
            "save_0002.ss2save",
            "SAVE 0002",
            "1_2_ApproachingVillage",
            "Approaching the Village",
            "5 min ago",
        ),
        sample(
            "autosave.ss2save",
            "AUTOSAVE",
            "1_1_jungle",
            "Jungle",
            "3 h ago",
        ),
    ];
    for i in 1..8 {
        entries.push(sample(
            &format!("save_{i:04}.ss2save"),
            &format!("SAVE {i:04}"),
            "1_1_jungle",
            "Jungle",
            "2 days ago",
        ));
    }
    let mut screen = SlotScreen::new(mode, entries);
    screen.set_default_name("Approaching the Village");
    if std::env::var("SS2_SHOT_SLOTS_NAME").is_ok() {
        // The "Enter name" popup of a new save, with a few characters typed over the offered name.
        screen.handle(UiInput::Nav(NavInput::Activate));
        screen.handle_typing(WizardInput::Text(" - before the bridge".to_string()));
    } else if std::env::var("SS2_SHOT_SLOTS_ASK").is_ok() {
        screen.handle(UiInput::Nav(NavInput::Down));
        screen.handle(UiInput::Nav(NavInput::Activate));
    } else if std::env::var("SS2_SHOT_SLOTS_DOWN").is_ok() {
        screen.handle(UiInput::Nav(NavInput::Down));
        screen.handle(UiInput::Nav(NavInput::Down));
    }
    let levels = Levels::new(game);
    if mods {
        // T13-007: the MODS page of this install, as the player sees it (`SS2_SHOT_SLOTS_DOWN=1` moves down one row).
        let dir = levels.mods().map(|m| m.dir.clone()).unwrap_or_default();
        let installed = ss2_vfs::scan_installed_mods(&dir).map_err(|e| e.to_string())?;
        let mut page = SlotScreen::new(
            SlotMode::Mods,
            crate::app::mods_flow::entries(&installed, &[], &[], strings),
        );
        if std::env::var("SS2_SHOT_SLOTS_DOWN").is_ok() {
            page.handle(UiInput::Nav(NavInput::Down));
        }
        screen = page;
    }
    if movies {
        // T10-091: the Extras page of this install, a few rows down.
        let entries = crate::app::movies::extras::movie_list(&levels);
        screen = SlotScreen::new(SlotMode::Movies, entries);
        for _ in 0..3 {
            screen.handle(UiInput::Nav(NavInput::Down));
        }
    }
    if players {
        // T10-018b: a host's list of players, asked about the second one with `SS2_SHOT_SLOTS_ASK`.
        let row = |slot: u8, name: &str, ping: &str| {
            let mut entry = SlotEntry::new(&format!("{slot}:{name}"), name, "", "");
            entry.age = ping.to_string();
            entry
        };
        let mut rows = vec![row(1, "Ann", "34 ms"), row(2, "Bo", "81 ms")];
        // A diagnostic (T08-120): `SS2_SHOT_TEAM=8:long:` fills the page with that many names.
        if let Some(team) = crate::coop_shot::TeamShot::from_env() {
            rows = team
                .rows()
                .iter()
                .filter(|r| !r.local)
                .map(|r| row(r.slot, &r.name, &crate::scoreboard::cells(r)[3]))
                .collect();
        }
        screen = SlotScreen::new(SlotMode::Players, rows);
        // The longest line there is: both addresses (made-up ones).
        let near = std::net::Ipv4Addr::new(192, 168, 100, 120);
        let far = std::net::Ipv4Addr::new(203, 0, 113, 200);
        let line = ss2_ui::coop_addr::invite_line(&[near], 25600, Some((far, 25600)));
        screen.set_note(Some(line));
        if std::env::var("SS2_SHOT_SLOTS_ASK").is_ok() {
            screen.handle(UiInput::Nav(NavInput::Down));
            screen.handle(UiInput::Nav(NavInput::Activate));
        }
    }
    if demos {
        // T10-165: the PLAY DEMOS list of this install.
        let entries = levels.data_folder().map(crate::app::demos::demo_list);
        screen = SlotScreen::new(SlotMode::Demos, entries.unwrap_or_default());
    }
    if vote {
        // T10-151: the levels a server's players may vote for.
        screen = crate::app::coop_flow::level_vote(&levels);
        if std::env::var("SS2_SHOT_SLOTS_ASK").is_ok() {
            screen.handle(UiInput::Nav(NavInput::Down));
            screen.handle(UiInput::Nav(NavInput::Activate));
        }
    }
    let picture = screen
        .focused()
        .filter(|_| !players && !demos)
        .and_then(|e| crate::loading_screen::level_picture(renderer, &levels, &e.level_id));
    view.set_level_picture(renderer, picture);
    let mut list = DrawList::default();
    screen.draw(&mut list);
    let image = if view.build_slots(&screen.view(), 0.25) {
        renderer.render_frame_to_image(view.frame(), theme::BACKGROUND)
    } else {
        renderer.render_to_image(&list, theme::BACKGROUND)
    };
    save_png(out, &image.map_err(|e| e.to_string())?)
}

/// Write `image` to `out` as a PNG, creating the folder; an existing file is replaced.
pub fn save_png(out: &Path, image: &ImageRgba8) -> Result<(), String> {
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    let file = File::create(out).map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    write_png(file, image, out)
}

/// Write a capture to a new file without overwriting an existing screenshot.
pub fn save_interactive(dir: &Path, image: &ImageRgba8) -> Result<PathBuf, String> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    save_interactive_at(dir, image, timestamp)
}

/// [`save_interactive`] on a thread of its own, which says in the log what became of it (T03-098): encoding and writing
/// a picture of the window held the frame of the key for a few hundred milliseconds. `None` when the thread cannot start
/// (the picture is lost, with a line in the log).
pub fn save_interactive_later(
    dir: PathBuf,
    image: ImageRgba8,
) -> Option<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("ss2-screenshot".into())
        .spawn(move || match save_interactive(&dir, &image) {
            Ok(path) => tracing::info!(path = %path.display(), "saved screenshot"),
            Err(error) => tracing::warn!(%error, "cannot save screenshot"),
        })
        .inspect_err(
            |error| tracing::warn!(%error, "cannot start the thread that saves a screenshot"),
        )
        .ok()
}

fn save_interactive_at(dir: &Path, image: &ImageRgba8, timestamp: u128) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    for sequence in 1..=u32::MAX {
        let out = dir.join(format!("ss2rs-{timestamp}-{sequence}.png"));
        match File::options().write(true).create_new(true).open(&out) {
            Ok(file) => {
                let result = write_png(file, image, &out);
                if result.is_err() {
                    let _ = std::fs::remove_file(&out);
                }
                return result.map(|()| out);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("cannot create {}: {e}", out.display())),
        }
    }
    Err(format!("no screenshot name available in {}", dir.display()))
}

fn write_png(file: File, image: &ImageRgba8, out: &Path) -> Result<(), String> {
    let mut encoder = png::Encoder::new(BufWriter::new(file), image.width, image.height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut writer| {
            writer.write_image_data(&image.pixels)?;
            writer.finish()
        })
        .map_err(|e| format!("cannot write {}: {e}", out.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T03-098: the picture is written by a thread, whole.
    #[test]
    fn a_screenshot_is_written_by_a_thread() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("screenshots");
        let image = ImageRgba8 {
            width: 2,
            height: 1,
            pixels: vec![1, 2, 3, 255, 4, 5, 6, 255],
        };
        save_interactive_later(folder.clone(), image)
            .expect("a thread")
            .join()
            .unwrap();
        let files: Vec<_> = std::fs::read_dir(&folder).unwrap().collect();
        assert_eq!(files.len(), 1);
        let png = std::fs::read(files[0].as_ref().unwrap().path()).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }

    #[test]
    fn same_time_captures_get_distinct_pngs_without_overwriting() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("screenshots");
        let mut image = ImageRgba8 {
            width: 1,
            height: 1,
            pixels: vec![12, 34, 56, 255],
        };
        let first = save_interactive_at(&folder, &image, 123).unwrap();
        image.pixels[0] = 78;
        let second = save_interactive_at(&folder, &image, 123).unwrap();
        assert_ne!(first, second);

        for (path, first_channel) in [(first, 12), (second, 78)] {
            assert_eq!(path.parent(), Some(folder.as_path()));
            assert_eq!(path.extension().unwrap(), "png");
            let file = std::io::BufReader::new(File::open(path).unwrap());
            let mut decoder = png::Decoder::new(file).read_info().unwrap();
            let mut pixels = [0; 4];
            decoder.next_frame(&mut pixels).unwrap();
            assert_eq!(pixels, [first_channel, 34, 56, 255]);
        }
    }
}
