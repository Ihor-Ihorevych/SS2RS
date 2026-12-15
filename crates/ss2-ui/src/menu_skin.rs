//! The original's look for the menus (T10-047), drawn from the player's own game data.
//!
//! The screens of `Menus/*.rsc` are 640 by 480; positions here are those of their gadgets, stretched to the
//! 16:9 canvas (pictures and text keep their shapes). Text is the game's own bitmap fonts at the scales of
//! `Databases/MenuLayout.rsc`. Pictures are named by [`MenuImage`]; the app loads them.
//!
//! [`MenuSkin::draw`] draws the screens that have the original's layout (main, single player, difficulty,
//! pause). [`MenuSkin::draw_list`] puts the same background, fonts and highlight on any other screen's
//! [`DrawList`] (options, level list, statistics, ...), keeping its positions.

use crate::draw::{Color, DrawList, TextAlign};
use crate::geometry::{CANVAS_H, CANVAS_W, Rect, Vec2};
use crate::hud::{BitmapFont, HAlign, HudFrame, HudImage};
use crate::menu::{Item, Menu, ScreenId, items};
use crate::theme;

/// A picture of the menus, by its role.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MenuImage {
    /// The blue picture behind every screen (`Menu/Background_Blue_PC`).
    Background,
    /// The band at the top (`Menu/Upper_background_bar`).
    UpperBar,
    /// The band at the bottom (`Menu/Bottom_background_bar`).
    LowerBar,
    /// The game's logo (`Menu/SeriousSam2Logo`).
    Logo,
    /// Sam, on the main menu (`Menu/Sam_Menu_PC`).
    Sam,
    /// The rounded side of the pause menu's box (`Menu/InGame_Menu_corner`).
    BoxCorner,
    /// The middle of the box (`Menu/InGame_Menu_tile`).
    BoxTile,
    /// The strip behind the focused row of a list (`Menu/active_item_tile`).
    ActiveTile,
    /// The head of difficulty 0 (Tourist) to 4 (Serious) (`Menu/Difficulty*`).
    Difficulty(u8),
    /// The Enter key of the button bar (`Menu/PC_Enter`).
    Enter,
    /// The Escape key of the button bar (`Menu/PC_Esc`).
    Esc,
    /// The atlas of `SeriousZurich_HD`, the menus' item and title font.
    ZurichFont,
    /// The atlas of `SeriousVerdana_MENU`, the menus' small font.
    VerdanaFont,
}

/// Canvas units per unit of the original's screen, across and down.
const SX: f32 = CANVAS_W / 640.0;
const SY: f32 = CANVAS_H / 480.0;

/// Font scales of `MenuLayout.rsc` (640 by 480 units per texel).
const MAIN_MENU_SCALE: f32 = 0.235;
const ZURICH_SCALE: f32 = 0.215;
const DESCRIPTION_SCALE: f32 = 0.275;

/// The tints of the three background layouts (`CMSMainMenuUnderlay`, `CMSUnderlay`, the in-game box).
const MAIN_TINT: Color = rgb(0x6D, 0x6D, 0x6D);
const UNDERLAY_TINT: Color = rgb(0xBE, 0xBE, 0xBE);
const BOX_TINT: Color = rgb(0x71, 0xA3, 0xF1);
/// The button bar's and the difficulty text's colour.
const PALE_BLUE: Color = rgb(0xCA, 0xCD, 0xFF);
/// A menu item without the focus.
const IDLE_TEXT: Color = rgb(0x7F, 0x7F, 0x7F);
const WHITE: Color = rgb(0xFF, 0xFF, 0xFF);

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color([r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0])
}

/// The focused item's brightness at `time` seconds: from grey 0x90 to white and back once a second.
pub fn focus_color(time: f32) -> Color {
    let pulse = ((time * std::f32::consts::TAU).sin() * 0.5 + 0.5).clamp(0.0, 1.0);
    let low = 0x90 as f32 / 255.0;
    let v = low + (1.0 - low) * pulse;
    Color([v, v, v, 1.0])
}

/// What the difficulty screen says of each choice (`ETRSSelectDifficulty.*`).
const DIFFICULTY_TEXT: [&str; 5] = [
    "For FPS beginners.",
    "For casual FPS players.",
    "For experienced FPS players.",
    "For experienced Serious Sam players.",
    "Are you serious?",
];

/// Where an item's text is anchored: the gadget's centre and width on the original screen.
struct Spot {
    x: f32,
    y: f32,
    w: f32,
    align: HAlign,
}

/// The gadget of item `index` of `screen`, `None` for a screen without the original's layout.
fn spot(screen: ScreenId, index: usize) -> Option<Spot> {
    let i = index as f32;
    let (x, y, w, align) = match screen {
        ScreenId::Title => (425.0, 185.0 + 25.0 * i, 320.0, HAlign::Right),
        // The first row, "Continue Playing", is there only with a saved game.
        ScreenId::SingleContinue => (320.0, 210.0 + 30.0 * i, 256.0, HAlign::Center),
        ScreenId::SingleNew => (320.0, 240.0 + 30.0 * i, 256.0, HAlign::Center),
        ScreenId::Difficulty => (180.0, 200.0 + 25.0 * i, 256.0, HAlign::Right),
        ScreenId::PauseOriginal => (320.0, 180.0 + 30.0 * i, 256.0, HAlign::Center),
        _ => return None,
    };
    Some(Spot { x, y, w, align })
}

/// The height of an item's pointer area, in the original's units.
fn row_height(screen: ScreenId) -> f32 {
    match screen {
        ScreenId::Title | ScreenId::Difficulty => 25.0,
        _ => 30.0,
    }
}

/// The pointer areas of an original screen's items, in canvas units.
pub(crate) fn item_rects(screen: ScreenId) -> Option<Vec<Rect>> {
    spot(screen, 0)?;
    Some(
        (0..items(screen).len())
            .filter_map(|i| spot(screen, i))
            .map(|s| Rect {
                x: (s.x - s.w / 2.0) * SX,
                y: (s.y - 16.0) * SY,
                w: s.w * SX,
                h: row_height(screen) * SY,
            })
            .collect(),
    )
}

/// The "back" entry of the button bar, for the pointer: the screens below the main menu have one.
pub(crate) fn back_rect(screen: ScreenId) -> Option<Rect> {
    matches!(
        screen,
        ScreenId::SingleNew | ScreenId::SingleContinue | ScreenId::Difficulty
    )
    .then_some(Rect {
        x: 48.5 * SX,
        y: 408.5 * SY,
        w: 90.0 * SX,
        h: 32.0 * SY,
    })
}

/// A rectangle of the original screen, stretched to the canvas.
fn stretched(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect {
        x: x * SX,
        y: y * SY,
        w: w * SX,
        h: h * SY,
    }
}

/// A picture of the original screen that keeps its shape: the size by the height, the centre stretched.
fn shaped(x: f32, y: f32, w: f32, h: f32) -> Rect {
    let width = w * SY;
    Rect {
        x: (x + w / 2.0) * SX - width / 2.0,
        y: y * SY,
        w: width,
        h: h * SY,
    }
}

fn image(out: &mut HudFrame, image: MenuImage, rect: Rect, tint: Color) {
    out.image(HudImage::Menu(image), rect, tint);
}

/// The black, the tinted picture and the two bands behind a screen.
fn background(out: &mut HudFrame, tint: Color) {
    out.quad(stretched(0.0, 0.0, 640.0, 480.0), rgb(0, 0, 0));
    let picture = stretched(0.0, 97.0, 640.0, 305.0);
    image(out, MenuImage::Background, picture, tint);
    let upper = stretched(0.0, 0.0, 640.0, 150.0);
    image(out, MenuImage::UpperBar, upper, WHITE);
    let lower = stretched(0.0, 352.0, 640.0, 128.0);
    image(out, MenuImage::LowerBar, lower, WHITE);
}

/// The menus' fonts.
pub struct MenuSkin {
    zurich: BitmapFont,
    verdana: BitmapFont,
}

impl MenuSkin {
    /// A skin with `SeriousZurich_HD` and `SeriousVerdana_MENU`, drawn from [`MenuImage::ZurichFont`] and
    /// [`MenuImage::VerdanaFont`].
    pub fn new(zurich: BitmapFont, verdana: BitmapFont) -> MenuSkin {
        MenuSkin { zurich, verdana }
    }

    /// One line with the originals' black drop shadow. `at` is the top, `height` the line's height, both in
    /// canvas units; a line wider than `room` is shrunk to it.
    #[allow(clippy::too_many_arguments)]
    fn line(
        out: &mut HudFrame,
        font: &BitmapFont,
        text: &str,
        at: Vec2,
        height: f32,
        align: HAlign,
        color: Color,
        room: f32,
    ) {
        let mut k = height / font.line_height().max(1) as f32;
        let width = font.width(text) as f32 * k;
        if width > room && room > 0.0 {
            k *= room / width;
        }
        let shadow = Vec2 {
            x: at.x + height * 0.06,
            y: at.y + height * 0.06,
        };
        let black = Color([0.0, 0.0, 0.0, color.0[3]]);
        font.draw_line(out, text, shadow, k, align, black);
        font.draw_line(out, text, at, k, align, color);
    }

    /// Text at a place of the original screen (`y` its top) in a font at `scale`.
    #[allow(clippy::too_many_arguments)]
    fn text(
        out: &mut HudFrame,
        font: &BitmapFont,
        scale: f32,
        text: &str,
        x: f32,
        y: f32,
        align: HAlign,
        color: Color,
    ) {
        let at = Vec2 {
            x: x * SX,
            y: y * SY,
        };
        let height = font.line_height() as f32 * scale * SY;
        Self::line(out, font, text, at, height, align, color, CANVAS_W);
    }

    /// The focused row's strip: white at half strength, fading out over the quarter at each end.
    fn highlight(out: &mut HudFrame, rect: Rect) {
        const STEPS: u8 = 32;
        let fade = rect.w * 0.25;
        let strip = |x: f32, w: f32| Rect {
            x,
            y: rect.y,
            w,
            h: rect.h,
        };
        let tint = |a: f32| Color([1.0, 1.0, 1.0, a]);
        let step = fade / f32::from(STEPS);
        for i in 0..STEPS {
            let alpha = 0.5 * (f32::from(i) + 0.5) / f32::from(STEPS);
            let from_end = f32::from(i) * step;
            let left = strip(rect.x + from_end, step);
            image(out, MenuImage::ActiveTile, left, tint(alpha));
            let right = strip(rect.x + rect.w - from_end - step, step);
            image(out, MenuImage::ActiveTile, right, tint(alpha));
        }
        let middle = strip(rect.x + fade, rect.w - 2.0 * fade);
        image(out, MenuImage::ActiveTile, middle, tint(0.5));
    }

    /// Draw `menu`'s screen into `out` (canvas units, appended) with the original's layout. `false`, and
    /// nothing drawn, for a screen without one: give its [`DrawList`] to [`MenuSkin::draw_list`].
    pub fn draw(&self, menu: &Menu, time: f32, out: &mut HudFrame) -> bool {
        let screen = menu.screen();
        if spot(screen, 0).is_none() {
            return false;
        }
        let zurich = &self.zurich;
        let verdana = &self.verdana;
        match screen {
            ScreenId::Title => {
                background(out, MAIN_TINT);
                let logo = shaped(40.0, 20.0, 300.0, 100.0);
                image(out, MenuImage::Logo, logo, WHITE);
                let sam = shaped(50.0, 70.0, 250.0, 332.0);
                image(out, MenuImage::Sam, sam, WHITE);
            }
            ScreenId::PauseOriginal => {
                background(out, UNDERLAY_TINT);
                // The box, 338 by 256 around the middle: two rounded sides (a quarter as wide as high) and
                // the tile between.
                let (top, height) = (112.0 * SY, 256.0 * SY);
                let (left, width) = (151.0 * SX, 338.0 * SX);
                let side = height / 4.0;
                let part = |x: f32, w: f32| Rect {
                    x,
                    y: top,
                    w,
                    h: height,
                };
                image(out, MenuImage::BoxCorner, part(left, side), BOX_TINT);
                let middle = part(left + side, width - 2.0 * side);
                image(out, MenuImage::BoxTile, middle, BOX_TINT);
                out.image_uv(
                    HudImage::Menu(MenuImage::BoxCorner),
                    part(left + width - side, side),
                    [1.0, 0.0, 0.0, 1.0],
                    BOX_TINT,
                );
            }
            _ => {
                background(out, UNDERLAY_TINT);
                let logo = shaped(370.0, 15.0, 225.0, 75.0);
                image(out, MenuImage::Logo, logo, WHITE);
                let caption = if screen == ScreenId::Difficulty {
                    "SELECT DIFFICULTY"
                } else {
                    "SINGLEPLAY"
                };
                let left = HAlign::Left;
                Self::text(out, zurich, ZURICH_SCALE, caption, 54.5, 70.5, left, WHITE);
            }
        }

        let scale = if screen == ScreenId::Title {
            MAIN_MENU_SCALE
        } else {
            ZURICH_SCALE
        };
        for (i, item) in items(screen).iter().enumerate() {
            let (Item::Button { label, .. }, Some(s)) = (item, spot(screen, i)) else {
                continue;
            };
            let x = match s.align {
                HAlign::Left => s.x - s.w / 2.0,
                HAlign::Center => s.x,
                HAlign::Right => s.x + s.w / 2.0,
            };
            let color = if menu.focused() == Some(i) {
                focus_color(time)
            } else {
                IDLE_TEXT
            };
            Self::text(out, zurich, scale, label, x, s.y - 16.0, s.align, color);
        }

        if screen == ScreenId::Difficulty
            && let Some(focus) = menu.focused().filter(|&f| f < DIFFICULTY_TEXT.len())
        {
            let head = shaped(343.0, 164.1, 130.0, 180.0);
            image(out, MenuImage::Difficulty(focus as u8), head, WHITE);
            let text = DIFFICULTY_TEXT[focus];
            let (middle, desc) = (HAlign::Center, DESCRIPTION_SCALE);
            Self::text(out, verdana, desc, text, 320.0, 368.0, middle, PALE_BLUE);
        }

        // The button bar: what Enter and Escape do.
        let (bar_y, key) = (414.0, 20.0);
        let small = DESCRIPTION_SCALE * 0.8;
        let right = if screen == ScreenId::PauseOriginal {
            465.0
        } else {
            591.5
        };
        let enter = shaped(right - key, bar_y, key, key);
        image(out, MenuImage::Enter, enter, WHITE);
        let at = right - key - 4.0;
        let (end, start) = (HAlign::Right, HAlign::Left);
        Self::text(
            out,
            verdana,
            small,
            "select",
            at,
            bar_y + 2.0,
            end,
            PALE_BLUE,
        );
        if screen != ScreenId::Title {
            let left = if screen == ScreenId::PauseOriginal {
                175.0
            } else {
                54.5
            };
            image(out, MenuImage::Esc, shaped(left, bar_y, key, key), WHITE);
            let at = left + key + 4.0;
            Self::text(
                out,
                verdana,
                small,
                "back",
                at,
                bar_y + 2.0,
                start,
                PALE_BLUE,
            );
        }
        true
    }

    /// Draw any other screen's `list` in the menus' look (canvas units, appended): the background, the list's
    /// rows with the focus strip, and its text in the game's fonts where the list has it.
    pub fn draw_list(&self, list: &DrawList, out: &mut HudFrame) {
        background(out, UNDERLAY_TINT);
        for quad in &list.quads {
            if quad.color == theme::FOCUSED {
                Self::highlight(out, quad.rect);
            } else if quad.color == theme::IDLE {
                out.quad(quad.rect, Color([0.0, 0.0, 0.0, 0.35]));
            } else {
                out.quad(quad.rect, quad.color);
            }
        }
        for run in &list.texts {
            const MARGIN: f32 = 24.0;
            // The list's size is that of the fallback font, whose line is a quarter higher.
            let height = run.size * 1.25;
            let font = if run.size >= 48.0 {
                &self.zurich
            } else {
                &self.verdana
            };
            let (align, room) = match run.align {
                TextAlign::Left => (HAlign::Left, CANVAS_W - MARGIN - run.pos.x),
                TextAlign::Center => (
                    HAlign::Center,
                    2.0 * run.pos.x.min(CANVAS_W - run.pos.x) - 2.0 * MARGIN,
                ),
                TextAlign::Right => (HAlign::Right, run.pos.x - MARGIN),
            };
            let (at, color) = (run.pos, run.color);
            Self::line(out, font, &run.text, at, height, align, color, room);
        }
    }

    /// One line of the menus' large font, for a screen that places its own text (the loading screen): `at` is
    /// the top middle and `height` the line's height, in canvas units; appended to `out`.
    pub fn centered_line(
        &self,
        text: &str,
        at: Vec2,
        height: f32,
        color: Color,
        out: &mut HudFrame,
    ) {
        let (font, align) = (&self.zurich, HAlign::Center);
        Self::line(out, font, text, at, height, align, color, CANVAS_W);
    }
}

#[cfg(test)]
#[path = "menu_skin_tests.rs"]
mod tests;
