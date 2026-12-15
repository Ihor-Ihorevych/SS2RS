use ss2_core::input::NavInput;
use ss2_core::settings::Settings;

use super::*;
use crate::hud::{GlyphRect, HudCmd};
use crate::menu::{MenuCommand, UiInput};

fn font(image_of: MenuImage) -> BitmapFont {
    let glyph = GlyphRect {
        x: 0,
        y: 0,
        w: 10,
        h: 100,
        x_offset: 0,
        advance: 10,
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
    assert!(nav(&mut menu, NavInput::Activate).is_empty());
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
    click(&mut menu, middle(first));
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
    menu.open_game_over();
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
