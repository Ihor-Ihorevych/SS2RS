use ss2_core::input::NavInput;
use ss2_core::settings::Settings;

use super::*;
use crate::draw::TextSpan;
use crate::hud::{GlyphRect, HudCmd};
use crate::menu::{MenuCommand, UiInput};

fn font(image_of: MenuImage) -> BitmapFont {
    font_with(image_of, 10)
}

/// The font of the tests with letters `w` texels wide.
fn font_with(image_of: MenuImage, w: u32) -> BitmapFont {
    let glyph = GlyphRect {
        x: 0,
        y: 0,
        w,
        h: 100,
        x_offset: 0,
        advance: w as i32,
    };
    BitmapFont::new(
        HudImage::Menu(image_of),
        (100, 100),
        vec![glyph],
        vec![],
        100,
    )
    .unwrap()
}

fn skin() -> MenuSkin {
    MenuSkin::new(font(MenuImage::ZurichFont), font(MenuImage::VerdanaFont))
}

fn original() -> Menu {
    let mut menu = Menu::new(Settings::default());
    menu.set_original(true);
    menu
}

fn nav(menu: &mut Menu, input: NavInput) -> Vec<MenuCommand> {
    menu.handle(UiInput::Nav(input))
}

fn draws(frame: &HudFrame, wanted: MenuImage) -> bool {
    frame
        .cmds
        .iter()
        .any(|c| matches!(c, HudCmd::Image { image, .. } if *image == HudImage::Menu(wanted)))
}

#[test]
fn a_new_game_asks_for_the_difficulty_first() {
    let mut menu = original();
    assert_eq!(menu.screen(), ScreenId::Title);
    // "Single Player" asks the host for the profile list; the choice there opens the screen.
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::OpenProfiles]
    );
    assert_eq!(menu.screen(), ScreenId::Title);
    menu.open_single();
    assert_eq!(menu.screen(), ScreenId::SingleNew);
    assert!(nav(&mut menu, NavInput::Activate).is_empty());
    assert_eq!(menu.screen(), ScreenId::Difficulty);
    assert_eq!(menu.focused(), Some(2), "Normal is chosen first");
    nav(&mut menu, NavInput::Down);
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::NewCampaign(3)]
    );
    nav(&mut menu, NavInput::Back);
    nav(&mut menu, NavInput::Back);
    assert_eq!(menu.screen(), ScreenId::Title);
}

#[test]
fn a_saved_game_adds_continue_playing() {
    let mut menu = original();
    menu.set_can_continue(true);
    assert_eq!(menu.screen(), ScreenId::Title);
    nav(&mut menu, NavInput::Activate);
    menu.open_single();
    assert_eq!(menu.screen(), ScreenId::SingleContinue);
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::ContinueGame]
    );
    menu.set_can_continue(false);
    assert_eq!(menu.screen(), ScreenId::SingleNew);
}

#[test]
fn the_pause_menu_resumes_on_escape() {
    let mut menu = original();
    menu.open_pause();
    assert_eq!(menu.screen(), ScreenId::PauseOriginal);
    assert_eq!(nav(&mut menu, NavInput::Back), vec![MenuCommand::Resume]);
}

#[test]
fn the_pointer_hits_the_original_places_and_the_back_entry() {
    let mut menu = original();
    let click = |menu: &mut Menu, at: Vec2| {
        menu.handle(UiInput::PointerPressed(at));
        menu.handle(UiInput::PointerReleased(at))
    };
    let first = menu.item_rects()[0];
    let middle = |r: Rect| Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    };
    assert_eq!(
        click(&mut menu, middle(first)),
        vec![MenuCommand::OpenProfiles]
    );
    menu.open_single();
    assert_eq!(menu.screen(), ScreenId::SingleNew);
    click(&mut menu, middle(back_rect(ScreenId::SingleNew).unwrap()));
    assert_eq!(menu.screen(), ScreenId::Title);
}

#[test]
fn every_original_screen_draws_and_the_others_are_reskinned() {
    let skin = skin();
    let mut menu = original();
    let mut frame = HudFrame::default();
    assert!(skin.draw(&menu, 0.0, &mut frame));
    for wanted in [MenuImage::Background, MenuImage::Logo, MenuImage::Sam] {
        assert!(draws(&frame, wanted), "{wanted:?}");
    }
    assert!(draws(&frame, MenuImage::ZurichFont));
    menu.open_pause();
    frame.clear();
    assert!(skin.draw(&menu, 0.0, &mut frame));
    assert!(draws(&frame, MenuImage::BoxCorner));
    // The game-over menu has no layout of its own in the original: the in-game menu's box and rows.
    menu.open_game_over();
    frame.clear();
    assert!(skin.draw(&menu, 0.0, &mut frame));
    assert!(draws(&frame, MenuImage::BoxCorner));
    menu.perform(crate::menu::Action::Open(ScreenId::Options));
    frame.clear();
    assert!(!skin.draw(&menu, 0.0, &mut frame));
    assert!(frame.is_empty());
    skin.draw_list(&menu.draw(), &mut frame);
    assert!(draws(&frame, MenuImage::ActiveTile), "the focused row");
    assert!(draws(&frame, MenuImage::VerdanaFont));
}

#[test]
fn the_focus_pulses_between_grey_and_white_once_a_second() {
    assert!((focus_color(0.25).0[0] - 1.0).abs() < 1e-5);
    assert!((focus_color(0.75).0[0] - 144.0 / 255.0).abs() < 1e-5);
    assert!((focus_color(1.25).0[0] - focus_color(0.25).0[0]).abs() < 1e-4);
}

// ------------------------------------------------------------------ T10-050: the options screen

fn options_menu() -> Menu {
    use crate::settings_model::{RowKind, RowSpec, SettingsScreen, TabSpec};
    let rows = vec![
        RowSpec::new("vsync", "Vertical sync", RowKind::Toggle, "on"),
        RowSpec::new("key_use", "Use", RowKind::Key, "F"),
    ];
    let screen = SettingsScreen::new(vec![TabSpec::new("Video", rows)], 15.0).unwrap();
    let mut menu = original();
    // Title -> Options: the fourth row of the original's main menu.
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Activate));
    assert_eq!(menu.screen(), ScreenId::Options);
    menu.set_options_panel(crate::options_panel::OptionsPanel::new(screen));
    menu
}

#[test]
fn the_options_screen_has_the_original_s_look_and_its_positions() {
    let menu = options_menu();
    let mut frame = HudFrame::default();
    assert!(skin().draw(&menu, 0.25, &mut frame));
    assert!(draws(&frame, MenuImage::Background) && draws(&frame, MenuImage::Logo));
    assert!(draws(&frame, MenuImage::Enter) && draws(&frame, MenuImage::Esc));
    // The rows the pointer finds are the rows the skin draws: 531 by 20 units of the original's screen.
    let view = menu.options_panel().unwrap().view();
    assert_eq!(view.rows.len(), 2);
    let row = view.rows[0].rect;
    assert_eq!((row.x, row.w), (54.5 * SX, 531.0 * SX));
    assert!((row.h - 20.0 * SY).abs() < 0.01);
    assert!(view.tabs[0].rect.y + view.tabs[0].rect.h <= row.y + 1.0);
    assert!(view.buttons[0].rect.y > view.rows[1].rect.y);
}

#[test]
fn the_options_hub_stands_where_the_original_s_links_stand_and_its_pages_carry_their_title() {
    use crate::options_hub::{OptionsHub, OptionsPage};
    let mut menu = options_menu();
    let page = |title: &str| OptionsPage {
        title: title.to_owned(),
        tab: 0,
        links: vec![],
    };
    let hub = OptionsHub::new(
        vec![0, 1],
        vec![page("GAME OPTIONS"), page("VIDEO OPTIONS")],
    )
    .unwrap();
    let panel = menu.options_panel().unwrap().clone().with_hub(hub);
    menu.set_options_panel(panel);
    let mut frame = HudFrame::default();
    assert!(skin().draw(&menu, 0.25, &mut frame));
    let view = menu.options_panel().unwrap().view();
    assert_eq!(view.caption, "OPTIONS");
    assert!(view.rows.is_empty() && view.tabs.is_empty());
    // The links are centred on the screen, 200 and 224 units down (their tops 16 units higher), and the pointer finds what is drawn.
    let (first, second) = (view.entries[0].rect, view.entries[1].rect);
    assert!((first.x + first.w / 2.0 - 320.0 * SX).abs() < 0.01);
    assert!((first.y - (200.0 - 16.0) * SY).abs() < 0.01);
    assert!((second.y - (224.0 - 16.0) * SY).abs() < 0.01);
    // A page shows its own title as the caption.
    menu.handle(UiInput::Nav(NavInput::Activate));
    let view = menu.options_panel().unwrap().view();
    assert_eq!(view.caption, "GAME OPTIONS");
    assert_eq!(view.rows.len(), 2);
    assert!(view.tabs.is_empty() && view.entries.is_empty());
    assert!(skin().draw(&menu, 0.25, &mut frame));
}

#[test]
fn leaving_an_options_page_with_a_change_waiting_draws_the_question_over_it() {
    use crate::options_hub::{OptionsHub, OptionsPage};
    use crate::settings_model::{RowKind, RowSpec, SettingsScreen, TabSpec};
    let rows = vec![
        RowSpec::new(
            "size",
            "Resolution",
            RowKind::Choice(vec!["800x600".into(), "1280x720".into()]),
            "800x600",
        )
        .risky(),
    ];
    let screen = SettingsScreen::new(vec![TabSpec::new("Video", rows)], 15.0).unwrap();
    let hub = OptionsHub::new(
        vec![0],
        vec![OptionsPage {
            title: "VIDEO OPTIONS".to_owned(),
            tab: 0,
            links: vec![],
        }],
    )
    .unwrap();
    let mut menu = original();
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Down));
    menu.handle(UiInput::Nav(NavInput::Activate));
    menu.set_options_panel(crate::options_panel::OptionsPanel::new(screen).with_hub(hub));
    menu.handle(UiInput::Nav(NavInput::Activate));
    menu.handle(UiInput::Nav(NavInput::Right));
    let mut before = HudFrame::default();
    assert!(skin().draw(&menu, 0.25, &mut before));
    assert!(menu.handle(UiInput::Nav(NavInput::Back)).is_empty());
    let mut asked = HudFrame::default();
    assert!(skin().draw(&menu, 0.25, &mut asked));
    assert!(
        asked.cmds.len() > before.cmds.len(),
        "the box, text and buttons"
    );
    assert!(
        menu.options_panel().unwrap().view().question.is_some(),
        "the same view is what the pointer uses"
    );
}

#[test]
fn without_the_original_the_options_keep_the_placeholder_layout() {
    let menu = options_menu();
    let mut panel = menu.options_panel().unwrap().clone();
    let original_row = panel.view().rows[0].rect;
    panel.set_original(false);
    let placeholder_row = panel.view().rows[0].rect;
    // The placeholder's rows are the larger ones, on its own 1920 by 1080 layout.
    assert!(placeholder_row.h > original_row.h);
    assert_ne!(placeholder_row.y, original_row.y);
}

#[test]
fn a_saved_game_adds_load_game_on_the_single_player_screen() {
    let mut menu = original();
    menu.set_can_continue(true);
    menu.open_single();
    nav(&mut menu, NavInput::Down);
    nav(&mut menu, NavInput::Down);
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::LoadGame]
    );
}

/// T10-186: a game with mods has four lines under its picture, and the fourth names them. All are drawn, one under the other,
/// and end over the button bar.
#[test]
fn a_save_with_mods_shows_all_its_lines() {
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    // Where the lines under the date begin, and the lowest end of a letter.
    let rows = |details: &[&str]| {
        let mut entry = SlotEntry::new("a.ss2save", "SAVE 0001", "1_1_jungle", "Jungle");
        entry.details = details.iter().map(|l| (*l).to_owned()).collect();
        let screen = SlotScreen::new(SlotMode::Load, vec![entry]);
        let mut frame = HudFrame::default();
        skin().draw_slots(&screen.view(), 0.25, &mut frame);
        let mut tops: Vec<f32> = Vec::new();
        let mut end = 0.0_f32;
        for cmd in &frame.cmds {
            if let HudCmd::Image { image, rect, .. } = cmd
                && *image == HudImage::Menu(MenuImage::VerdanaFont)
                && rect.x > 380.0 * SX
                && (320.0 * SY..380.0 * SY).contains(&rect.y)
            {
                tops.push(rect.y);
                end = end.max(rect.y + rect.h);
            }
        }
        // Each letter has its shadow a little lower.
        tops.sort_by(f32::total_cmp);
        tops.dedup_by(|b, a| *b - *a < 6.0 * SY);
        (tops, end)
    };
    let lines = [
        "NORMAL   played 0:12:34",
        "score 9",
        "kills 3/40",
        "mods: X",
    ];
    let (three, _) = rows(&lines[..3]);
    let (four, end) = rows(&lines);
    assert_eq!((three.len(), four.len()), (3, 4));
    // The button bar begins there.
    assert!(end < 400.0 * SY, "{end}");
}

#[test]
fn the_save_and_load_screens_draw_the_list_the_picture_and_the_question() {
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    let entry = SlotEntry::new("a.ss2save", "SAVE 0001", "1_1_jungle", "Jungle");
    let mut screen = SlotScreen::new(SlotMode::Save, vec![entry]);
    let mut frame = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut frame);
    assert!(draws(&frame, MenuImage::Background));
    assert!(draws(&frame, MenuImage::ActiveTile), "the focused row");
    assert!(
        !draws(&frame, MenuImage::Level),
        "the new slot has no picture"
    );
    screen.handle(UiInput::Nav(NavInput::Down));
    let mut frame = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut frame);
    assert!(draws(&frame, MenuImage::Level));
    screen.handle(UiInput::Nav(NavInput::Activate));
    assert!(screen.asking());
    let mut asking = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut asking);
    assert!(
        asking.cmds.len() > frame.cmds.len(),
        "the question adds to the frame"
    );
}

#[test]
fn the_name_popup_draws_over_the_save_list_and_shows_the_typed_text() {
    use crate::data_wizard::WizardInput;
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    let entry = SlotEntry::new("a.ss2save", "SAVE 0001", "1_1_jungle", "Jungle");
    let mut screen = SlotScreen::new(SlotMode::Save, vec![entry]);
    screen.set_default_name("Jungle");
    let mut plain = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut plain);
    screen.handle(UiInput::Nav(NavInput::Activate));
    assert!(screen.naming());
    let mut popup = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut popup);
    assert!(
        popup.cmds.len() > plain.cmds.len(),
        "the popup adds to the frame"
    );
    let before = popup.cmds.len();
    screen.handle_typing(WizardInput::Text("x".to_string()));
    let mut typed = HudFrame::default();
    skin().draw_slots(&screen.view(), 0.25, &mut typed);
    assert!(typed.cmds.len() > before, "one more character is drawn");
}

#[test]
fn the_profile_list_draws_its_rows_and_each_popup_adds_to_the_frame() {
    use crate::data_wizard::WizardInput;
    use crate::profile_screen::ProfileScreen;
    let names = vec!["Serious Sam".to_string(), "Mia".to_string()];
    let mut screen = ProfileScreen::new(names, 0);
    screen.set_kept(Some(0));
    let draw = |screen: &ProfileScreen| {
        let mut frame = HudFrame::default();
        skin().draw_profiles(&screen.view(), 0.25, &mut frame);
        frame
    };
    let plain = draw(&screen);
    assert!(draws(&plain, MenuImage::Background));
    assert!(draws(&plain, MenuImage::ActiveTile), "the focused row");
    screen.begin_new();
    let naming = draw(&screen);
    assert!(naming.cmds.len() > plain.cmds.len(), "the name popup");
    for _ in 0..40 {
        screen.handle_typing(WizardInput::Backspace);
    }
    screen.handle_typing(WizardInput::Ui(UiInput::Nav(NavInput::Activate)));
    assert!(screen.view().notice.is_some());
    let message = draw(&screen);
    assert!(message.cmds.len() > plain.cmds.len(), "the OK message");
    screen.set_profiles(vec!["Serious Sam".to_string(), "Mia".to_string()], 0, 1);
    screen.begin_delete();
    assert!(screen.view().question.is_some());
    let asked = draw(&screen);
    assert!(asked.cmds.len() > plain.cmds.len(), "the question");
}

/// T10-185: the popup that tells a player his mods differ from the host's is far longer than any message of the original's;
/// it stays inside its box and over the OK button, also with bigger letters.
#[test]
fn a_long_message_stays_between_the_top_of_its_box_and_the_button() {
    const SY: f32 = crate::geometry::CANVAS_H / 480.0;
    let mods: Vec<String> = ["Renovation", "Classic Weapons", "Large Crowds", "One more"]
        .map(str::to_owned)
        .to_vec();
    // Letters as wide and as high as those of the install's font, near enough.
    let glyph = GlyphRect {
        x: 0,
        y: 0,
        w: 60,
        h: 90,
        x_offset: 0,
        advance: 65,
    };
    let zurich = MenuImage::ZurichFont;
    let wide = BitmapFont::new(
        HudImage::Menu(zurich),
        (256, 256),
        vec![glyph],
        vec![0; 256],
        100,
    )
    .expect("a font");
    let skin = MenuSkin::new(wide, font(MenuImage::VerdanaFont));
    let extent = |text: &str, text_scale: f32| {
        let mut frame = HudFrame {
            text_scale,
            ..HudFrame::default()
        };
        skin.draw_popup_message(text, &mut frame);
        let rects = frame.cmds.iter().filter_map(|c| match c {
            HudCmd::Image { image, rect, .. } if *image == HudImage::Menu(zurich) => Some(*rect),
            _ => None,
        });
        rects.fold((f32::MAX, f32::MIN, 0.0_f32), |(top, bottom, h), r| {
            (top.min(r.y), bottom.max(r.y + r.h), h.max(r.h))
        })
    };
    let many: Vec<String> = mods.iter().cycle().take(9).cloned().collect();
    for (mods, text_scale) in [(&mods, 0.0), (&mods, 1.25), (&many, 0.0), (&many, 1.25)] {
        let text = crate::coop_addr::mods_differ_text(mods);
        let (top, bottom, _) = extent(&text, text_scale);
        assert!(top >= 112.0 * SY, "{top} at {text_scale}");
        assert!(bottom <= 322.0 * SY, "{bottom} at {text_scale}");
    }
    let (_, _, long) = extent(&crate::coop_addr::mods_differ_text(&many), 0.0);
    let (_, _, short) = extent("Too short.", 0.0);
    assert!(long < short, "only a long message is drawn smaller");
}

/// The extent of the picture of `wanted` in `frame`.
fn image_span(frame: &HudFrame, wanted: MenuImage) -> Option<(f32, f32)> {
    frame.cmds.iter().find_map(|c| match c {
        HudCmd::Image { image, rect, .. } if *image == HudImage::Menu(wanted) => {
            Some((rect.x, rect.x + rect.w))
        }
        _ => None,
    })
}

#[test]
fn on_a_wide_window_the_backgrounds_run_out_to_its_edges_and_the_logo_keeps_its_place() {
    let skin = skin();
    let menu = original();
    let mut narrow = HudFrame::default();
    skin.draw(&menu, 0.0, &mut narrow);
    assert_eq!(
        image_span(&narrow, MenuImage::Background),
        Some((0.0, CANVAS_W))
    );

    skin.set_visible_area(Rect {
        x: -330.0,
        y: 0.0,
        w: 2580.0,
        h: CANVAS_H,
    });
    let mut wide = HudFrame::default();
    skin.draw(&menu, 0.0, &mut wide);
    for band in [
        MenuImage::Background,
        MenuImage::UpperBar,
        MenuImage::LowerBar,
    ] {
        assert_eq!(image_span(&wide, band), Some((-330.0, 2250.0)), "{band:?}");
    }
    let black = wide.cmds.iter().find_map(|c| match c {
        HudCmd::Quad { rect, .. } => Some(*rect),
        _ => None,
    });
    assert_eq!(black.map(|r| (r.x, r.w)), Some((-330.0, 2580.0)));
    assert_eq!(
        image_span(&wide, MenuImage::Logo),
        image_span(&narrow, MenuImage::Logo),
        "what is placed on the screen does not move"
    );

    // A window that shows less than the reference area is read as showing exactly it.
    skin.set_visible_area(Rect {
        x: 10.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
    });
    let mut small = HudFrame::default();
    skin.draw(&menu, 0.0, &mut small);
    assert_eq!(
        image_span(&small, MenuImage::Background),
        Some((0.0, CANVAS_W))
    );
}

#[test]
fn a_4_3_window_is_covered_to_its_top_and_bottom_though_its_width_rounds_a_hair_short() {
    let skin = skin();
    let area = Rect {
        x: 0.0,
        y: -180.0,
        w: CANVAS_W - 0.001,
        h: 1440.0,
    };
    skin.set_visible_area(area);
    let mut out = HudFrame::default();
    skin.draw(&original(), 0.0, &mut out);
    let black = out.cmds.iter().find_map(|c| match c {
        HudCmd::Quad { rect, .. } => Some(*rect),
        _ => None,
    });
    assert_eq!(black, Some(area));
}

/// T10-217: on a phone the session page's mark that more rows follow lay on the line about the internet under them.
#[test]
fn the_mark_under_the_session_s_rows_is_not_on_the_lines_about_the_address() {
    use crate::coop_menu::{CoopView, SettingView};
    let r = |y: f32| Rect {
        x: 54.0 * SX,
        y: y * SY,
        w: 420.0 * SX,
        h: 30.0 * SY,
    };
    crate::finger::with_press(Some(117.0), || {
        let drawn = |more_below: bool| {
            let view = CoopView {
                rows: vec![SettingView {
                    rect: r(320.0),
                    label: "PASSWORD",
                    value: "NONE".into(),
                    can_decrease: false,
                    can_increase: false,
                    focused: false,
                }],
                hints_y: 366.0,
                hints: vec!["near".into(), "far".into()],
                more_below,
                ..CoopView::default()
            };
            let mut frame = HudFrame::default();
            skin().draw_coop(&view, 0.0, &mut frame);
            frame.cmds
        };
        let (without, with) = (drawn(false), drawn(true));
        let marks: Vec<Rect> = (with.iter())
            .filter(|c| !without.contains(c))
            .filter_map(|c| match c {
                HudCmd::Image { rect, .. } => Some(*rect),
                _ => None,
            })
            .collect();
        assert!(!marks.is_empty());
        for m in marks {
            assert!(m.y + m.h <= 366.0 * SY, "{m:?} is on the lines");
            assert!(m.x >= 474.0 * SX && m.x + m.w <= CANVAS_W, "{m:?}");
        }
    });
}

/// T10-217: the numbers of a team ran over the captions beside them, and the notice about cheats off the page.
#[test]
fn the_end_screen_of_a_team_keeps_its_columns_apart_in_every_language() {
    use crate::statistics_screen::{Statistics, StatisticsPlayer, StatisticsScreen};
    let stats = Statistics {
        score: 98_765,
        difficulty: "SERIOUS",
        kills: 999,
        kills_total: 1000,
        secrets: 10,
        secrets_total: 12,
        lives: Some(3),
        playing_seconds: 4000,
        par_seconds: 3000,
        bonuses: [5000; 5],
        medal: None,
        cheated: true,
    };
    let player = StatisticsPlayer {
        name: "W".repeat(24),
        score: 98_765,
        kills: 1234,
        deaths: 100,
        local: true,
    };
    for folder in ["eng", "deu", "rus"] {
        let (zurich, verdana) = (
            font_with(MenuImage::ZurichFont, 72),
            font_with(MenuImage::VerdanaFont, 50),
        );
        let mut skin = MenuSkin::new(zurich, verdana);
        skin.set_strings(crate::l10n::own_table(folder));
        let screen = StatisticsScreen::new(stats.clone()).with_players(vec![player.clone()]);
        let mut frame = HudFrame::default();
        skin.draw_statistics(&screen, &mut frame);
        let captions = 200.0 * SX;
        for c in &frame.cmds {
            let HudCmd::Image { image, rect, .. } = c else {
                continue;
            };
            let letter = [MenuImage::ZurichFont, MenuImage::VerdanaFont]
                .iter()
                .any(|font| *image == HudImage::Menu(*font));
            // The caption row and the button bar have the whole width.
            if !letter || !(130.0 * SY..400.0 * SY).contains(&rect.y) {
                continue;
            }
            assert!(rect.x + rect.w <= CANVAS_W, "{folder}: {rect:?}");
            assert!(
                rect.x + rect.w <= captions || rect.x >= captions,
                "{folder}: {rect:?} runs into the captions"
            );
        }
    }
}

#[test]
fn the_statistics_have_their_logo_medal_and_button_bar() {
    use crate::statistics_screen::{Medal, Statistics, StatisticsScreen};
    let stats = |medal| Statistics {
        score: 1,
        difficulty: "NORMAL",
        kills: 1,
        kills_total: 2,
        secrets: 0,
        secrets_total: 0,
        lives: None,
        playing_seconds: 1,
        par_seconds: 1,
        bonuses: [0; 5],
        medal,
        cheated: false,
    };
    let drawn = |medal| {
        let mut frame = HudFrame::default();
        skin().draw_statistics(&StatisticsScreen::new(stats(medal)), &mut frame);
        frame
    };
    let plain = drawn(None);
    assert!(draws(&plain, MenuImage::Logo));
    assert!(draws(&plain, MenuImage::Enter) && draws(&plain, MenuImage::Esc));
    assert!(!draws(&plain, MenuImage::Medal(Medal::Silver)));
    assert!(draws(
        &drawn(Some(Medal::Silver)),
        MenuImage::Medal(Medal::Silver)
    ));
}

/// T03-112: with a finger the bar has no pictures of keys: "back" stands on a plate that lies inside what is pressed, and
/// what a tap does by itself is not written at all. A pad in the hands comes before the finger.
#[test]
fn a_finger_sees_a_plate_in_the_bar_and_no_keys() {
    let mut menu = original();
    menu.open_single();
    let drawn = |finger: bool, pad: bool| {
        crate::finger::with_press(finger.then_some(117.0), || {
            let (skin, mut frame) = (skin(), HudFrame::default());
            skin.set_pad(pad);
            assert!(skin.draw(&menu, 0.0, &mut frame));
            let back = back_rect(menu.screen()).unwrap();
            let inside = |r: &Rect| {
                r.x >= back.x
                    && r.x + r.w <= back.x + back.w
                    && r.y >= back.y
                    && r.y + r.h <= back.y + back.h
            };
            let plates = (frame.cmds.iter())
                .filter(|c| matches!(c, HudCmd::Quad { rect, .. } if inside(rect)))
                .count();
            (frame, plates)
        })
    };
    let (keys, plates) = drawn(false, false);
    assert!(draws(&keys, MenuImage::Enter) && draws(&keys, MenuImage::Esc));
    assert_eq!(plates, 0);
    let (finger, plates) = drawn(true, false);
    assert!(!draws(&finger, MenuImage::Enter) && !draws(&finger, MenuImage::Esc));
    assert_eq!(plates, 2, "the plate and the light line on it");
    let (pad, plates) = drawn(true, true);
    assert!(draws(&pad, MenuImage::Pad(PadPicture::B)));
    assert_eq!(plates, 0);
}

/// T10-215: for a finger the in-game menu's lines stand in two columns; the long ones of German and Russian kept their size
/// and ran into each other and out of the box.
#[test]
fn the_lines_of_two_columns_stay_apart_in_every_language() {
    let mut menu = original();
    menu.set_coop_role(crate::menu::CoopRole::Host);
    menu.open_pause();
    let screen = menu.screen();
    // About as wide as the letters of the original's font are on average, and wider.
    for (folder, pixels) in [("eng", 72), ("deu", 72), ("rus", 72), ("deu", 100)] {
        crate::finger::with_press(Some(117.0), || {
            assert!(finger_stack(screen).is_some_and(|s| s.columns == 2));
            let wide = font_with(MenuImage::ZurichFont, pixels);
            let mut skin = MenuSkin::new(wide, font(MenuImage::VerdanaFont));
            skin.set_strings(crate::l10n::own_table(folder));
            let mut frame = HudFrame::default();
            assert!(skin.draw(&menu, 0.0, &mut frame));
            let letters: Vec<Rect> = (frame.cmds.iter())
                .filter_map(|c| match c {
                    HudCmd::Image { image, rect, .. }
                        if *image == HudImage::Menu(MenuImage::ZurichFont) =>
                    {
                        Some(*rect)
                    }
                    _ => None,
                })
                .collect();
            assert!(!letters.is_empty());
            let half = CANVAS_W / 2.0;
            for r in &letters {
                assert!(
                    r.x >= half - COLUMN_W && r.x + r.w <= half + COLUMN_W,
                    "{folder}: {r:?} is out of the box"
                );
                assert!(
                    r.x + r.w <= half || r.x >= half,
                    "{folder}: {r:?} runs into the other column"
                );
            }
        });
    }
}

/// T10-216: a line too long for its room is smaller and keeps its middle; it stood too high.
#[test]
fn a_shrunk_line_keeps_its_middle() {
    let middle_of = |text: &str| {
        let mut out = HudFrame::default();
        let (at, font) = (Vec2 { x: 500.0, y: 300.0 }, font(MenuImage::ZurichFont));
        MenuSkin::line(
            &mut out,
            &font,
            text,
            at,
            40.0,
            HAlign::Center,
            WHITE,
            100.0,
        );
        // The letters of the line itself come after those of its shadow.
        match out.cmds.last() {
            Some(HudCmd::Image { rect, .. }) => (rect.y + rect.h / 2.0, rect.h),
            other => panic!("{other:?}"),
        }
    };
    let (short, long) = (middle_of("one"), middle_of(&"long".repeat(20)));
    assert!(
        long.1 < short.1 * 0.5,
        "{long:?} is not smaller than {short:?}"
    );
    assert!((short.0 - long.0).abs() < 0.01, "{short:?} {long:?}");
}

/// Focus the last row of the main menu (Quit) and press it.
fn press_quit(menu: &mut Menu) {
    nav(menu, NavInput::Up);
    assert!(nav(menu, NavInput::Activate).is_empty(), "asks first");
}

#[test]
fn the_main_menu_asks_before_it_quits() {
    let mut menu = original();
    press_quit(&mut menu);
    let question = menu.question().expect("a question");
    assert_eq!(question.lines, ["Are you serious?"]);
    assert!(!question.yes_focused, "No has the focus");
    // Back is swallowed; Enter on No closes the question without quitting.
    assert!(nav(&mut menu, NavInput::Back).is_empty());
    assert!(menu.question().is_some());
    assert!(nav(&mut menu, NavInput::Activate).is_empty());
    assert!(menu.question().is_none());
    assert_eq!(menu.screen(), ScreenId::Title);
    // Yes quits (the focus is still on Quit).
    assert!(nav(&mut menu, NavInput::Activate).is_empty());
    nav(&mut menu, NavInput::Left);
    assert_eq!(nav(&mut menu, NavInput::Activate), vec![MenuCommand::Quit]);
    assert!(menu.question().is_none());
}

#[test]
fn the_pause_menu_asks_before_it_leaves_the_game() {
    let mut menu = original();
    menu.open_pause();
    nav(&mut menu, NavInput::Up);
    assert!(nav(&mut menu, NavInput::Activate).is_empty());
    let question = menu.question().expect("a question");
    assert_eq!(question.lines[0], "Do you want to leave the game?");
    // No stays in the pause menu.
    nav(&mut menu, NavInput::Activate);
    assert_eq!(menu.screen(), ScreenId::PauseOriginal);
    // Yes leaves for the main menu.
    nav(&mut menu, NavInput::Activate);
    nav(&mut menu, NavInput::Right);
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::QuitToMenu]
    );
    assert_eq!(menu.screen(), ScreenId::Title);
}

#[test]
fn the_question_is_drawn_over_the_screen_and_the_pointer_answers_it() {
    let skin = skin();
    let mut menu = original();
    let mut plain = HudFrame::default();
    skin.draw(&menu, 0.0, &mut plain);
    press_quit(&mut menu);
    let mut asked = HudFrame::default();
    assert!(skin.draw(&menu, 0.0, &mut asked));
    assert!(draws(&asked, MenuImage::Logo), "the screen stays under it");
    assert!(draws(&asked, MenuImage::ActiveTile), "the focused button");
    assert!(!draws(&plain, MenuImage::ActiveTile));
    assert!(asked.cmds.len() > plain.cmds.len());
    let view = menu.question().unwrap();
    let at = Vec2 {
        x: view.yes.x + 2.0,
        y: view.yes.y + 2.0,
    };
    menu.handle(UiInput::PointerPressed(at));
    assert_eq!(
        menu.handle(UiInput::PointerReleased(at)),
        vec![MenuCommand::Quit]
    );
}

#[test]
fn the_main_menu_leads_to_the_telegram_group_and_the_website_and_stays_open() {
    for (label, command) in [
        ("TELEGRAM GROUP", MenuCommand::OpenGroup),
        ("WEBSITE", MenuCommand::OpenWebsite),
    ] {
        let mut menu = original();
        let row = items(ScreenId::Title)
            .iter()
            .position(|i| i.label() == label)
            .expect("the row");
        for _ in 0..row {
            nav(&mut menu, NavInput::Down);
        }
        assert_eq!(nav(&mut menu, NavInput::Activate), vec![command]);
        assert_eq!(menu.screen(), ScreenId::Title);
        assert!(menu.question().is_none());
    }
}

#[test]
fn the_original_main_menu_has_profile_settings_below_options() {
    let mut menu = original();
    let labels: Vec<_> = items(ScreenId::Title)
        .iter()
        .filter_map(|i| match i {
            Item::Button { label, .. } => Some(*label),
            _ => None,
        })
        .collect();
    assert_eq!(
        &labels[..7],
        [
            "SINGLE PLAYER",
            "MULTIPLAYER",
            "PLAY DEMOS",
            "OPTIONS",
            "PROFILE SETTINGS",
            "SELECT MOD",
            "EXTRAS"
        ]
    );
    for _ in 0..4 {
        nav(&mut menu, NavInput::Down);
    }
    assert_eq!(
        nav(&mut menu, NavInput::Activate),
        vec![MenuCommand::OpenProfileSettings]
    );
    assert_eq!(menu.screen(), ScreenId::Title, "the host shows the list");
    // The rows stand 25 units apart from 120 (the original's from 185): our own rows must stay above the button bar.
    let rects = menu.item_rects();
    let quit = rects.last().expect("rows");
    assert!((quit.y / SY - (395.0 - 16.0)).abs() < 1e-3);
}

#[test]
fn the_profile_settings_open_an_options_page_that_gives_the_title_back() {
    let mut menu = original();
    assert_eq!(
        menu.open_options_screen(),
        vec![MenuCommand::OpenOptions],
        "the host builds the panel"
    );
    assert_eq!(menu.screen(), ScreenId::Options);
    assert!(nav(&mut menu, NavInput::Back).is_empty());
    assert_eq!(menu.screen(), ScreenId::Title);
}

#[test]
fn the_about_page_has_the_frame_of_the_other_pages_and_its_back_entry() {
    let skin = skin();
    let mut menu = original();
    menu.perform(crate::menu::Action::Open(ScreenId::About));
    let mut frame = HudFrame::default();
    assert!(skin.draw(&menu, 0.0, &mut frame));
    for wanted in [MenuImage::Logo, MenuImage::Esc, MenuImage::VerdanaFont] {
        assert!(draws(&frame, wanted), "{wanted:?}");
    }
    assert!(back_rect(ScreenId::About).is_some());
    let at = back_rect(ScreenId::About).unwrap();
    let middle = Vec2 {
        x: at.x + at.w / 2.0,
        y: at.y + at.h / 2.0,
    };
    menu.handle(UiInput::PointerPressed(middle));
    menu.handle(UiInput::PointerReleased(middle));
    assert_eq!(menu.screen(), ScreenId::Title);
}

#[test]
fn a_slider_and_a_key_row_stand_in_boxes_and_a_press_at_the_fill_s_end_keeps_the_value() {
    use crate::settings_model::{RowKind, RowSpec, SettingsScreen, TabSpec};
    let range = RowKind::Range {
        min: 0.0,
        max: 1.0,
        step: 0.1,
    };
    let rows = vec![
        RowSpec::new("volume", "Volume", range, "0.7"),
        RowSpec::new("key_use", "Use", RowKind::Key, "F"),
    ];
    let screen = SettingsScreen::new(vec![TabSpec::new("Audio", rows)], 15.0).unwrap();
    let mut menu = options_menu();
    menu.set_options_panel(crate::options_panel::OptionsPanel::new(screen));
    let mut frame = HudFrame::default();
    assert!(skin().draw(&menu, 0.25, &mut frame));
    let rects = |wanted: MenuImage| -> Vec<Rect> {
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Image { image, rect, .. } if *image == HudImage::Menu(wanted) => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect()
    };
    // The slider's box, its filled part and the key's box.
    assert_eq!(rects(MenuImage::TextBoxTile).len(), 2);
    assert_eq!(rects(MenuImage::TextBoxTileFill).len(), 1);
    // Nine ticks, and the filled part ends where the value is.
    assert_eq!(rects(MenuImage::BarMarker).len(), 9);
    let fill = rects(MenuImage::TextBoxTileFill)[0];
    let ends = rects(MenuImage::TextBoxCornerFill);
    let right = ends
        .iter()
        .map(|r| r.x + r.w)
        .fold(fill.x + fill.w, f32::max);
    let at = Vec2 {
        x: right,
        y: fill.y + fill.h / 2.0,
    };
    let mut panel = menu.options_panel().unwrap().clone();
    panel.handle(UiInput::PointerPressed(at));
    panel.handle(UiInput::PointerReleased(at));
    assert_eq!(panel.view().rows[0].value, "0.7");
}

#[test]
fn a_wrapped_run_of_two_colours_is_drawn_line_by_line_in_both() {
    let red = Color([1.0, 0.0, 0.0, 1.0]);
    let white = Color([1.0; 4]);
    let list = DrawList {
        texts: vec![TextRun {
            pos: Vec2 { x: 100.0, y: 50.0 },
            // Every glyph of the test font is 10 texels of 100 wide: at 25 canvas units a line, 2.5 units.
            text: "aa bb cc".into(),
            size: 20.0,
            color: white,
            align: TextAlign::Left,
            wrap: Some(8.0),
            spans: vec![TextSpan {
                range: 3..5,
                color: red,
            }],
        }],
        ..DrawList::default()
    };
    let mut frame = HudFrame::default();
    skin().draw_list(&list, &mut frame);
    // The background comes first; the letters are the narrow images after it.
    let letters: Vec<_> = frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image {
                image, rect, tint, ..
            } if *image == HudImage::Menu(MenuImage::VerdanaFont) => Some((rect.x, rect.y, *tint)),
            _ => None,
        })
        .filter(|(_, _, tint)| *tint == white || *tint == red)
        .collect();
    assert_eq!(
        letters,
        [
            (100.0, 50.0, white),
            (102.5, 50.0, white),
            (100.0, 75.0, red),
            (102.5, 75.0, red),
            (100.0, 100.0, white),
            (102.5, 100.0, white),
        ]
    );
}

#[test]
fn the_panel_s_own_sentences_are_said_in_the_language_in_force() {
    let mut skin = skin();
    let mut table = crate::l10n::StringTable::new();
    table.add_table(
        "SS2RSPanel.Keep=Behalten? Zurueck in {n} s\nSS2RSPanel.PressKey=Taste druecken...\n",
    );
    skin.set_strings(table);
    assert_eq!(
        skin.kept_prompt("Keep these settings? Reverting in 7 s"),
        "Behalten? Zurueck in 7 s"
    );
    assert_eq!(skin.say("Panel", "Press a key..."), "Taste druecken...");
    assert_eq!(skin.button_word("Apply (2)"), "Apply (2)");
}

#[test]
fn the_questions_of_the_slot_list_and_the_countdown_dim_a_wide_window_to_its_edges() {
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    let wide = Rect {
        x: -320.0,
        y: 0.0,
        w: CANVAS_W + 640.0,
        h: CANVAS_H,
    };
    let skin = skin();
    skin.set_visible_area(wide);
    let dimmed = |frame: &HudFrame| {
        frame.cmds.iter().any(|c| {
            matches!(c, HudCmd::Quad { rect, color } if *rect == wide && color.0 == [0.0, 0.0, 0.0, 0.6])
        })
    };

    let entry = SlotEntry::new("a.ss2save", "SAVE 0001", "1_1_jungle", "Jungle");
    let mut slots = SlotScreen::new(SlotMode::Save, vec![entry]);
    slots.handle(UiInput::Nav(NavInput::Down));
    slots.handle(UiInput::Nav(NavInput::Activate));
    assert!(slots.asking());
    let mut frame = HudFrame::default();
    skin.draw_slots(&slots.view(), 0.25, &mut frame);
    assert!(dimmed(&frame), "OVERWRITE?");

    let menu = options_menu();
    let mut view = menu.options_panel().unwrap().view();
    view.confirm = Some("Keep these settings?".to_owned());
    let mut frame = HudFrame::default();
    skin.draw_options(&view, 0.25, &mut frame);
    assert!(dimmed(&frame), "Keep these settings?");
}

#[test]
fn a_long_caption_of_a_slider_row_ends_before_the_slider() {
    let mut view = options_menu().options_panel().unwrap().view();
    view.rows.truncate(1);
    view.tabs.clear();
    view.buttons.clear();
    view.rows[0].label = "x".repeat(400);
    view.rows[0].fraction = Some(0.5);
    view.rows[0].focused = false;
    // Nothing else of the row writes letters.
    view.rows[0].value.clear();
    view.rows[0].can_decrease = false;
    view.rows[0].can_increase = false;
    let row = view.rows[0].rect;
    let mut frame = HudFrame::default();
    skin().draw_options(&view, 0.25, &mut frame);
    // The caption's letters are the Zurich glyphs in the row.
    let end = frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image { image, rect, .. }
                if *image == HudImage::Menu(MenuImage::ZurichFont)
                    && rect.y >= row.y - row.h / 2.0
                    && rect.y < row.y + row.h =>
            {
                Some(rect.x + rect.w)
            }
            _ => None,
        })
        .fold(0.0, f32::max);
    assert!(end > row.x, "the caption is drawn");
    assert!(end <= row.x + row.w * 0.42, "{end} runs into the slider");
}

#[test]
fn a_long_save_name_stays_beside_the_list_and_inside_the_question() {
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen, picture_rect};
    let long = "W".repeat(400);
    let entry = SlotEntry::new("a.ss2save", &long, "1_1_jungle", "Jungle");
    let mut slots = SlotScreen::new(SlotMode::Save, vec![entry]);
    slots.handle(UiInput::Nav(NavInput::Down));
    // The letters in the small font whose top is within `rows` (in 640 by 480 units): their left and right ends.
    let span = |slots: &SlotScreen, rows: (f32, f32)| {
        let mut frame = HudFrame::default();
        skin().draw_slots(&slots.view(), 0.25, &mut frame);
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Image { image, rect, .. }
                    if *image == HudImage::Menu(MenuImage::VerdanaFont)
                        && rect.y >= rows.0 * SY
                        && rect.y < rows.1 * SY =>
                {
                    Some((rect.x, rect.x + rect.w))
                }
                _ => None,
            })
            .fold((f32::MAX, f32::MIN), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    };
    // Under the picture: clear of the list left of it, which ends at 364.5 units.
    assert!(picture_rect().x > 364.5 * SX);
    let (left, right) = span(&slots, (290.0, 310.0));
    assert!(left >= 364.5 * SX && right <= 640.0 * SX, "{left} {right}");
    slots.handle(UiInput::Nav(NavInput::Activate));
    assert!(slots.asking());
    // In the question's box, 150 to 490 units across.
    let (left, right) = span(&slots, (220.0, 240.0));
    assert!(left >= 150.0 * SX && right <= 490.0 * SX, "{left} {right}");
}

/// T10-226: what the mod page says of a mod stays right of the list, which ends at 364.5 units, and left of the edge at 640.
#[test]
fn what_a_mod_page_says_stays_beside_the_list() {
    use crate::slot_screen::{SlotEntry, SlotMode, SlotScreen};
    let mut entry = SlotEntry::new("m", &"W".repeat(80), "", &"W".repeat(80));
    entry.details = vec!["W".repeat(mods::DETAIL_COLUMNS), "short".to_owned()];
    let slots = SlotScreen::new(SlotMode::Mods, vec![entry]);
    // Letters half as wide as their line is high, about what wide ones of the real fonts are.
    let skin = MenuSkin::new(
        font_with(MenuImage::ZurichFont, 50),
        font_with(MenuImage::VerdanaFont, 50),
    );
    // The last one is a phone, where no line of text is drawn lower than can be read (T03-173).
    for (text_scale, min_text) in [(1.0, 0.0), (1.25, 0.0), (1.0, 50.0)] {
        // The letters in `font` whose middle is within `rows` (in 640 by 480 units): their left and right ends, and a height.
        let span = |font: MenuImage, rows: (f32, f32)| {
            let mut frame = HudFrame {
                text_scale,
                min_text,
                ..HudFrame::default()
            };
            skin.draw_slots(&slots.view(), 0.25, &mut frame);
            frame
                .cmds
                .iter()
                .filter_map(|c| match c {
                    HudCmd::Image { image, rect, .. }
                        if *image == HudImage::Menu(font)
                            && rect.x > 300.0 * SX
                            && (rows.0 * SY..rows.1 * SY).contains(&(rect.y + rect.h / 2.0)) =>
                    {
                        Some((rect.x, rect.x + rect.w, rect.h))
                    }
                    _ => None,
                })
                .fold((f32::MAX, f32::MIN, 0.0_f32), |a, b| {
                    (a.0.min(b.0), a.1.max(b.1), a.2.max(b.2))
                })
        };
        let small = MenuImage::VerdanaFont;
        let status = span(small, (138.0, 154.0));
        let (first, second) = (span(small, (164.0, 177.0)), span(small, (178.0, 191.0)));
        for (what, (left, right, _)) in [("status", status), ("line", first), ("line", second)] {
            let inside = left >= 364.5 * SX && left < right && right <= 640.0 * SX;
            assert!(inside, "{what} at {text_scale}: {left} {right}");
        }
        // The lines of one text are of one size.
        assert!((first.2 - second.2).abs() < 0.01, "{first:?} {second:?}");
        // The name has the large font to itself on this side, but for the list's own row.
        let name = span(MenuImage::ZurichFont, (112.0, 140.0));
        assert!(name.1 <= 640.0 * SX, "name at {text_scale}: {name:?}");
    }
}

#[test]
fn a_long_page_caption_ends_before_the_logo() {
    let mut view = options_menu().options_panel().unwrap().view();
    view.caption = "W".repeat(400);
    view.rows.clear();
    view.tabs.clear();
    view.buttons.clear();
    let mut frame = HudFrame::default();
    skin().draw_options(&view, 0.25, &mut frame);
    let logo = shaped(370.0, 15.0, 225.0, 75.0);
    // The caption's letters are the Zurich glyphs that start on its line.
    let end = frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image { image, rect, .. }
                if *image == HudImage::Menu(MenuImage::ZurichFont)
                    && (60.0 * SY..80.0 * SY).contains(&rect.y) =>
            {
                Some(rect.x + rect.w)
            }
            _ => None,
        })
        .fold(0.0, f32::max);
    assert!(end > 54.5 * SX, "the caption is drawn");
    assert!(end <= logo.x, "{end} runs into the logo at {}", logo.x);
}

/// T10-166: with a pad in hand the button bar shows its buttons and the hints name them; with the keyboard the keys.
#[test]
fn the_button_bar_shows_the_device_in_hand() {
    let skin = skin();
    let mut menu = original();
    menu.open_single();
    nav(&mut menu, NavInput::Activate);
    assert_eq!(menu.screen(), ScreenId::Difficulty);
    let bar = |skin: &MenuSkin, menu: &Menu| {
        let mut frame = HudFrame::default();
        assert!(skin.draw(menu, 0.0, &mut frame));
        [
            MenuImage::Enter,
            MenuImage::Esc,
            MenuImage::Pad(PadPicture::A),
            MenuImage::Pad(PadPicture::B),
            MenuImage::Pad(PadPicture::X),
        ]
        .map(|image| draws(&frame, image))
    };
    assert_eq!(bar(&skin, &menu), [true, true, false, false, false]);
    skin.set_pad(true);
    assert_eq!(bar(&skin, &menu), [false, false, true, true, true]);
    assert_eq!(
        skin.say("Panel", "Enter keeps them, Esc goes back to the old ones."),
        "A keeps them, B goes back to the old ones."
    );
    // T10-207: a PlayStation pad's are its own.
    crate::pad_words::with_playstation(true, || {
        assert_eq!(bar(&skin, &menu), [false; 5]);
        let mut frame = HudFrame::default();
        assert!(skin.draw(&menu, 0.0, &mut frame));
        for button in [PadPicture::Cross, PadPicture::Circle, PadPicture::Square] {
            assert!(draws(&frame, MenuImage::Pad(button)), "{button:?}");
        }
        assert_eq!(
            skin.say("Panel", "Enter keeps them, Esc goes back to the old ones."),
            "Cross keeps them, Circle goes back to the old ones."
        );
    });
    skin.set_pad(false);
    assert_eq!(bar(&skin, &menu), [true, true, false, false, false]);
}

/// T10-166: the mouse reaches the set-up from the bar, and the boxes of the in-game menu have a Back to click; a fire
/// button let go over it as the menu opens is not a click.
#[test]
fn the_mouse_presses_the_side_action_and_the_pause_menus_back() {
    let middle = |r: Rect| Vec2 {
        x: r.x + r.w / 2.0,
        y: r.y + r.h / 2.0,
    };
    let mut menu = original();
    menu.open_single();
    nav(&mut menu, NavInput::Activate);
    let at = middle(Side::First.rect());
    menu.handle(UiInput::PointerPressed(at));
    assert!(menu.press_activates(at));
    assert_eq!(
        menu.handle(UiInput::PointerReleased(at)),
        vec![MenuCommand::OpenSetup]
    );
    assert_eq!(menu.side(Side::First), vec![MenuCommand::OpenSetup]);
    menu.open_pause();
    let at = middle(back_rect(ScreenId::PauseOriginal).unwrap());
    assert!(menu.handle(UiInput::PointerReleased(at)).is_empty());
    menu.handle(UiInput::PointerPressed(at));
    assert_eq!(
        menu.handle(UiInput::PointerReleased(at)),
        vec![MenuCommand::Resume]
    );
    assert!(menu.side(Side::First).is_empty());
}

/// T10-190: the level list and the single player settings have the other list pages' frame: the logo, the caption, and the bar's
/// "back" (the key for a keyboard, the plate a finger presses, which is what `finger_back` hears).
#[test]
fn the_level_list_and_the_settings_have_the_list_pages_frame() {
    use crate::level_select::{LevelPicker, PickerEntry};
    use crate::single_setup::SetupScreen;
    let picker = LevelPicker::new(vec![PickerEntry::new("a", "01_mdigbo", "Jungle")]);
    let setup = SetupScreen::new(Default::default(), "Jungle");
    for press in [None, Some(117.0)] {
        crate::finger::with_press(press, || {
            let skin = skin();
            let (mut levels, mut settings) = (HudFrame::default(), HudFrame::default());
            skin.draw_levels(&picker.view(), 0.0, &mut levels);
            skin.draw_setup(&setup.view(), 0.0, &mut settings);
            for frame in [&levels, &settings] {
                assert!(draws(frame, MenuImage::Logo), "{press:?}");
                assert!(
                    draws(frame, MenuImage::ZurichFont),
                    "{press:?}: the caption"
                );
                assert_eq!(draws(frame, MenuImage::Esc), press.is_none(), "{press:?}");
                // The plate lies inside the area `finger_back` hears.
                let area = crate::side_actions::finger_back();
                let plates = frame
                    .cmds
                    .iter()
                    .filter(|c| {
                        matches!(c, HudCmd::Quad { rect, .. } if area.is_some_and(|a| {
                            rect.x >= a.x && rect.x + rect.w <= a.x + a.w
                                && rect.y >= a.y && rect.y + rect.h <= a.y + a.h
                        }))
                    })
                    .count();
                assert_eq!(plates, if press.is_some() { 2 } else { 0 }, "{press:?}");
            }
        });
    }
}

/// T10-191: a warning that wraps to three lines or more (a long translation) is drawn whole, smaller, between the buttons and
/// the line under it, with and without a finger.
#[test]
fn a_long_warning_of_the_settings_is_drawn_whole_between_the_buttons_and_the_hint() {
    use crate::single_setup::SetupScreen;
    const ONCE: &str = "Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk. \
        Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk. \
        Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk. \
        Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk. \
        Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk.";
    // Long enough for four lines or more at the size of the English text.
    let long: &'static str = Box::leak(ONCE.repeat(3).into_boxed_str());
    let letters = |frame: &HudFrame| -> Vec<Rect> {
        frame
            .cmds
            .iter()
            .filter_map(|c| match c {
                HudCmd::Image {
                    image, rect, tint, ..
                } if *image == HudImage::Menu(MenuImage::VerdanaFont) && *tint == PENDING_TEXT => {
                    Some(*rect)
                }
                _ => None,
            })
            .collect()
    };
    for press in [None, Some(117.0)] {
        crate::finger::with_press(press, || {
            let skin = skin();
            let setup = SetupScreen::new(Default::default(), "Jungle");
            let mut view = setup.view();
            view.warning = Some("Not much.");
            let mut short = HudFrame::default();
            skin.draw_setup(&view, 0.0, &mut short);
            let one = letters(&short);
            assert_eq!(one.len(), "Not much.".chars().count());
            view.warning = Some(long);
            let mut frame = HudFrame::default();
            skin.draw_setup(&view, 0.0, &mut frame);
            let drawn = letters(&frame);
            // The spaces at which a line breaks are not drawn; every letter is.
            let letters = long.chars().filter(|c| *c != ' ').count();
            let all = long.chars().count();
            assert!(
                (letters..=all).contains(&drawn.len()),
                "{press:?}: none is left out: {} of {letters}",
                drawn.len()
            );
            let mut ys: Vec<i32> = drawn.iter().map(|r| r.y.round() as i32).collect();
            ys.dedup();
            // Smaller type takes more letters to a line, so how many lines it comes to depends on the room.
            let at_least = if press.is_none() { 3 } else { 2 };
            assert!(ys.len() >= at_least, "{press:?}: a long text: {ys:?}");
            for r in &drawn {
                assert!(r.y >= view.warning_y - 0.5, "{press:?}: {r:?}");
                assert!(
                    r.y + r.h <= view.hint_y + 0.5,
                    "{press:?}: {r:?} runs into the hint at {}",
                    view.hint_y
                );
            }
        });
    }
}

/// A font about the size of the game's small one: a line 54 texels high, 24 across a letter, the full stop and (when `ellipsis`) the
/// ellipsis each a glyph of their own, so that they can be told apart in the drawn quads.
fn small_font(ellipsis: bool) -> BitmapFont {
    let glyph = |x: u32| GlyphRect {
        x,
        y: 0,
        w: 20,
        h: 54,
        x_offset: 0,
        advance: 24,
    };
    let blank = GlyphRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
        x_offset: 0,
        advance: 24,
    };
    // 0 blank, 1 any letter, 2 the full stop, 3 the ellipsis.
    let mut table = vec![1u32; 128];
    table[b'.' as usize] = 2;
    if ellipsis {
        table.resize(0x2027, 0);
        table[0x2026] = 3;
    }
    let glyphs = vec![blank, glyph(0), glyph(25), glyph(50)];
    BitmapFont::new(
        HudImage::Menu(MenuImage::VerdanaFont),
        (100, 100),
        glyphs,
        table,
        54,
    )
    .unwrap()
}

/// The quads of the warning's letters, in the order drawn.
fn warning_letters(frame: &HudFrame) -> Vec<(Rect, f32)> {
    frame
        .cmds
        .iter()
        .filter_map(|c| match c {
            HudCmd::Image {
                image,
                rect,
                tint,
                uv,
                ..
            } if *image == HudImage::Menu(MenuImage::VerdanaFont) && *tint == PENDING_TEXT => {
                Some((*rect, uv[0]))
            }
            _ => None,
        })
        .collect()
}

/// T10-192: the warning keeps to the room between the buttons and the hint line, whatever the lowest text the menus draw is
/// (a phone, a screen of many pixels to the inch): when the type cannot get smaller, a line that does not fit is cut off.
#[test]
fn a_warning_stays_clear_of_the_hint_at_the_lowest_text_size() {
    use crate::single_setup::SetupScreen;
    const ENGLISH: &str = "Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk.";
    let long: &'static str = Box::leak(ENGLISH.repeat(6).into_boxed_str());
    for press in [None, Some(117.0)] {
        crate::finger::with_press(press, || {
            let skin = MenuSkin::new(small_font(false), small_font(false));
            let setup = SetupScreen::new(Default::default(), "Jungle");
            let mut view = setup.view();
            for text in [ENGLISH, long] {
                view.warning = Some(text);
                for min_text in [0.0, 36.0, 60.0] {
                    let mut frame = HudFrame {
                        min_text,
                        ..HudFrame::default()
                    };
                    skin.draw_setup(&view, 0.0, &mut frame);
                    let drawn = warning_letters(&frame);
                    if min_text <= 36.0 {
                        assert!(!drawn.is_empty(), "{press:?} {min_text}: something is said");
                    }
                    for (r, _) in &drawn {
                        let at = format!("{press:?} min {min_text} {} chars: {r:?}", text.len());
                        assert!(r.y >= view.warning_y - 0.5, "{at}: above its room");
                        assert!(
                            r.y + r.h <= view.hint_y + 0.5,
                            "{at}: runs into the hint at {}",
                            view.hint_y
                        );
                        assert!(
                            r.x >= CANVAS_W * 0.0 && r.x + r.w <= CANVAS_W,
                            "{at}: off the screen"
                        );
                    }
                }
            }
        });
    }
}

/// T10-192: what is cut off ends in an ellipsis when the font has one, in three full stops when it has not; a text that fits
/// has neither.
#[test]
fn a_cut_warning_ends_in_an_ellipsis() {
    use crate::single_setup::SetupScreen;
    let long: &'static str = Box::leak(
        "Warning: These options may have detrimental effects on performance and gameplay. Use at your own risk. "
            .repeat(6)
            .into_boxed_str(),
    );
    crate::finger::with_press(Some(117.0), || {
        let setup = SetupScreen::new(Default::default(), "Jungle");
        let mut view = setup.view();
        for ellipsis in [true, false] {
            let skin = MenuSkin::new(small_font(ellipsis), small_font(ellipsis));
            let mut draw = |text: &'static str| {
                view.warning = Some(text);
                let mut frame = HudFrame {
                    min_text: 36.0,
                    ..HudFrame::default()
                };
                skin.draw_setup(&view, 0.0, &mut frame);
                warning_letters(&frame)
            };
            let cut = draw(long);
            let tail: Vec<f32> = cut.iter().rev().take(3).map(|(_, u)| *u).collect();
            if ellipsis {
                assert_eq!(tail[0], 0.5, "the ellipsis ends it: {tail:?}");
                assert_ne!(tail[1], 0.5, "just the one");
            } else {
                assert_eq!(tail, [0.25; 3], "three full stops end it");
            }
            // A line that fits is as it was.
            let whole = draw("Use at your own risk.");
            let dots = whole.iter().filter(|(_, u)| *u == 0.5).count();
            assert_eq!(dots, 0, "no ellipsis: nothing was cut");
            // The test font draws the spaces too.
            assert_eq!(whole.len(), "Use at your own risk.".len());
        }
    });
}
